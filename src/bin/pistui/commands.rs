//! `pistui get` and `pistui ls`, and the connection both share with `web`.

use std::process::ExitCode;

use anyhow::{Context, Result, bail};
use pistui::model::Error as ModelError;
use pistui::model::Trace;
use pistui::runview::{self, RenderOpts, RunView};
use pistui::source::{self, Api, ApiChoice, Source};
use serde_json::json;

use crate::cli::{self, Conn, Get, Ls};

/// Build the source the connection options describe. The second value is the
/// host, when there is one. `announce` prints what was chosen to stderr.
pub async fn connect(conn: &Conn, announce: bool) -> Result<(Source, Option<String>)> {
    if let Some(path) = &conn.file {
        let file = source::FileSource::load(path)
            .with_context(|| format!("cannot use {}", path.display()))?;
        if announce {
            eprintln!("reading {}", path.display());
        }
        return Ok((Source::File(Box::new(file)), None));
    }
    let (Some(host), Some(public_key), Some(secret_key)) = (
        &conn.host.clone().or(conn.base_url.clone()),
        &conn.public_key,
        &conn.secret_key,
    ) else {
        bail!(
            "set LANGFUSE_HOST (or LANGFUSE_BASE_URL), LANGFUSE_PUBLIC_KEY and LANGFUSE_SECRET_KEY \
             (or the matching flags), or pass --file <trace.json>"
        );
    };
    if announce {
        eprintln!(
            "connecting to {host} (key: {}…)",
            public_key.chars().take(8).collect::<String>()
        );
    }
    let client = pistui::langfuse::Client::new(host, public_key, secret_key)
        .context("failed to build Langfuse client")?;
    let choice = match conn.api {
        cli::Api::Auto => ApiChoice::Auto,
        cli::Api::Legacy => ApiChoice::Fixed(Api::Legacy),
        cli::Api::V2 => ApiChoice::Fixed(Api::V2),
    };
    let (source, note) = source::detect(client, choice).await;
    if announce || note.contains("check failed") {
        eprintln!("using the {note}; if this is a Langfuse 3.x server, pass --api legacy");
    }
    Ok((source, Some(host.clone())))
}

/// Write to stdout. A reader that went away (`| head`) ends the run quietly.
fn emit(s: &str) {
    use std::io::Write;
    // nothing a trace holds reaches the terminal as a control sequence
    let safe = runview::clean(s);
    if std::io::stdout().write_all(safe.as_bytes()).is_err() {
        std::process::exit(0);
    }
}

/// Exit codes agents can branch on: 3 credentials, 4 network, 5 the server
/// answered with an error, 6 not found, 2 anything about the request itself.
pub fn exit_code(e: &anyhow::Error) -> ExitCode {
    let code = match e.downcast_ref::<ModelError>() {
        Some(ModelError::Auth) => 3,
        Some(ModelError::Http(_)) => 4,
        Some(ModelError::NotFound(_)) => 6,
        Some(ModelError::RateLimit | ModelError::Upstream(_) | ModelError::Parse(_)) => 5,
        Some(ModelError::Explain(_)) => 1,
        Some(ModelError::File(_)) => 2,
        None if e.to_string().starts_with("set LANGFUSE_") => 3,
        None => 2,
    };
    ExitCode::from(code)
}

fn build(
    obs: &[pistui::model::Observation],
    scores: &[pistui::model::Score],
) -> (pistui::model::TraceStats, RunView) {
    let (tree, stats) = pistui::parser::build_tree(obs, scores);
    (stats, runview::build(&tree))
}

pub async fn get(conn: &Conn, a: &Get) -> Result<()> {
    let (source, _) = connect(conn, false).await?;
    let id = match (&a.trace_id, &conn.file) {
        (Some(id), _) => id.clone(),
        (None, Some(_)) => source
            .list_traces()
            .await?
            .into_iter()
            .next()
            .map(|t| t.id)
            .context("the file holds no trace")?,
        (None, None) => bail!("pass a trace id (find one with `pistui ls`)"),
    };
    let (trace, mut obs, scores) = source.trace_detail(&id).await?;
    // `get` keeps this many rows; more than that and it says so
    let omitted = pistui::parser::window(&mut obs, pistui::v2::MAX_TRACE_ROWS);
    let (mut stats, rv) = build(&obs, &scores);
    stats.truncated = omitted > 0;
    stats.omitted = omitted;
    stats.tail_unread = trace.rows_unread;

    if let Some(n) = a.step {
        let Some(step) = rv.by_number(n) else {
            bail!(
                "this trace has {} steps in the run; there is no step {n} (see --tree for hidden ones)",
                rv.shown_count()
            );
        };
        emit(&runview::render_step(step));
        return Ok(());
    }

    let opts = RenderOpts {
        tree: a.tree,
        errors_only: a.errors,
        full: a.full,
        budget: a.budget,
        max_steps: if a.all {
            usize::MAX
        } else {
            runview::MAX_STEPS
        },
    };
    if a.json {
        emit(&format!(
            "{}\n",
            serde_json::to_string(&json_run(&trace, &stats, &rv, &opts))?
        ));
    } else {
        emit(&runview::render_text(&trace, &stats, &rv, &opts));
    }
    Ok(())
}

fn json_run(
    trace: &Trace,
    stats: &pistui::model::TraceStats,
    rv: &RunView,
    opts: &RenderOpts,
) -> serde_json::Value {
    let rows = runview::selection(rv, opts);
    let omitted: usize = rows
        .iter()
        .map(|r| if let runview::Row::Gap(n) = r { *n } else { 0 })
        .sum();
    let retried_folded: usize = rows
        .iter()
        .map(|r| {
            if let runview::Row::Folded(n, _) = r {
                *n
            } else {
                0
            }
        })
        .sum();
    let steps: Vec<_> = rows
        .into_iter()
        .filter_map(|r| match r {
            runview::Row::Step(i) => Some(i),
            runview::Row::Gap(_) | runview::Row::Folded(..) => None,
        })
        .map(|i| {
            let s = &rv.steps[i];
            let mut step = json!({
                "n": s.n,
                "kind": s.kind,
                "name": s.name,
                "model": s.model,
                "depth": s.depth,
                "lane": s.lane,
                "scores": s.scores,
                "durationMs": s.duration_ms,
                "tokensIn": s.tokens_in,
                "tokensOut": s.tokens_out,
                "health": s.health,
                "message": s.message,
                "summary": if opts.full {
                    runview::summary(s)
                } else {
                    runview::clip(&runview::summary(s), opts.budget)
                },
            });
            if opts.full {
                step["input"] = json!(s.input);
                step["output"] = json!(s.output);
            }
            step
        })
        .collect();
    json!({
        "trace": {
            "id": trace.id,
            "name": trace.name,
            "timestamp": trace.timestamp,
            "sessionId": trace.session_id,
            "userId": trace.user_id,
            "tags": trace.tags,
            "durationMs": stats.total_duration_ms,
            "tokensIn": stats.total_tokens_in,
            "tokensOut": stats.total_tokens_out,
            "cost": stats.total_cost,
            "errors": rv.origins,
            "scores": stats.scores,
        },
        "steps": steps,
        "hiddenSteps": if opts.tree { 0 } else { rv.hidden },
        "truncated": stats.truncated,
        "omitted": stats.omitted,
        "stepsLeftOut": omitted,
        "retriedFolded": retried_folded,
    })
}

/// "30m", "2h", "7d" as a duration.
fn parse_age(s: &str) -> Result<chrono::Duration> {
    let s = s.trim();
    let split = s.char_indices().last().map_or(0, |(i, _)| i);
    let (num, unit) = s.split_at(split);
    let n: i64 = num
        .parse()
        .with_context(|| format!("cannot read {s:?} as an age; use 30m, 2h or 7d"))?;
    match unit {
        "s" => Ok(chrono::Duration::seconds(n)),
        "m" => Ok(chrono::Duration::minutes(n)),
        "h" => Ok(chrono::Duration::hours(n)),
        "d" => Ok(chrono::Duration::days(n)),
        _ => bail!("cannot read {s:?} as an age; use 30m, 2h or 7d"),
    }
}

pub async fn ls(conn: &Conn, a: &Ls) -> Result<()> {
    let (source, _) = connect(conn, false).await?;
    let mut traces = source.list_traces().await?;
    if let Some(age) = &a.since {
        let cutoff = chrono::Utc::now() - parse_age(age)?;
        traces.retain(|t| {
            chrono::DateTime::parse_from_rfc3339(&t.timestamp)
                .map(|d| d >= cutoff)
                .unwrap_or(true)
        });
    }
    if let Some(n) = &a.name {
        let n = n.to_lowercase();
        traces.retain(|t| t.name.as_deref().unwrap_or("").to_lowercase().contains(&n));
    }
    if let Some(s) = &a.session {
        traces.retain(|t| t.session_id.as_deref() == Some(s));
        traces.sort_by(|x, y| x.timestamp.cmp(&y.timestamp));
    }
    if let Some(u) = &a.user {
        traces.retain(|t| t.user_id.as_deref() == Some(u));
    }
    if let Some(tag) = &a.tag {
        traces.retain(|t| t.tags.contains(tag));
    }
    if a.errors {
        if matches!(source, Source::Legacy(_)) {
            bail!(
                "--errors needs the current API: the legacy API does not say which traces failed (use `pistui get` on a trace)"
            );
        }
        traces.retain(|t| pistui::model::level_is_error(t.level.as_deref()));
    }
    let total = traces.len();
    traces.truncate(a.limit);

    if a.json {
        let rows: Vec<_> = traces
            .iter()
            .map(|t| {
                json!({
                    "id": t.id,
                    "name": t.name,
                    "timestamp": t.timestamp,
                    "durationMs": t.latency.map(|s| s * 1000.0),
                    "sessionId": t.session_id,
                    "userId": t.user_id,
                    "tags": t.tags,
                    "failed": pistui::model::level_is_error(t.level.as_deref()),
                })
            })
            .collect();
        emit(&format!("{}\n", serde_json::to_string(&rows)?));
        return Ok(());
    }
    if traces.is_empty() {
        emit("no traces match\n");
        return Ok(());
    }
    for t in &traces {
        let mut parts = vec![
            t.id.clone(),
            t.timestamp
                .chars()
                .take(19)
                .collect::<String>()
                .replace('T', " "),
            t.latency
                .map(|s| runview::fmt_duration(s * 1000.0))
                .unwrap_or_else(|| "-".into()),
            runview::clean_line(t.name.as_deref().unwrap_or("(unnamed)")),
        ];
        if let Some(s) = &t.session_id {
            parts.push(format!("session {}", runview::clean_line(s)));
        }
        if !t.tags.is_empty() {
            parts.push(format!("tags {}", runview::clean_line(&t.tags.join(","))));
        }
        if pistui::model::level_is_error(t.level.as_deref()) {
            parts.push("FAILED".into());
        }
        emit(&format!("{}\n", parts.join("  ")));
    }
    if total > traces.len() {
        emit(&format!("… {} more (--limit)\n", total - traces.len()));
    }
    Ok(())
}
