//! Langfuse's current read API: `/v2/observations` and `/v3/scores`.
//!
//! The old `/traces` endpoints were removed from Langfuse Cloud on 2026-11-16.
//! The replacement has no trace object: a trace is its observation rows grouped
//! by `traceId`. Payloads arrive as JSON strings, and fields outside the
//! requested field groups are absent. This module turns that into the same
//! [`Trace`], [`Observation`] and [`Score`] values the old API produced, so
//! nothing downstream needs to know which API was used.

use std::collections::HashMap;

use chrono::SecondsFormat;
use serde::Deserialize;
use serde_json::Value;

use crate::langfuse::Client;
use crate::model::{Error, Observation, Result, Score, SpanKind, Trace, Usage};

const PAGE_LIMIT: u32 = 1000;
const MAX_PAGES: usize = 20;
/// Most rows read for one trace. The cache truncates further.
pub const MAX_TRACE_ROWS: usize = 5000;
/// Most traces listed.
const MAX_LIST_ROWS: usize = 1000;
/// How far back the trace list reaches. The API wants queries bounded in time.
pub const LIST_WINDOW_DAYS: i64 = 7;

const TRACE_FIELDS: &str = "core,basic,time,io,metadata,model,usage,prompt,metrics,trace_context";
// no io or usage: a listed trace shows neither its payloads nor its cost
const LIST_FIELDS: &str = "core,basic,time,metrics,trace_context";
const SCORE_FIELDS: &str = "core,details,subject";
const ROOT_FILTER: &str =
    r#"[{"type":"boolean","column":"isRootObservation","operator":"=","value":true}]"#;

#[derive(Deserialize)]
struct Page<T> {
    data: Vec<T>,
    #[serde(default)]
    meta: Option<Meta>,
}

#[derive(Deserialize)]
struct Meta {
    #[serde(default)]
    cursor: Option<String>,
}

/// One row of `/v2/observations`.
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Row {
    pub id: String,
    pub trace_id: String,
    #[serde(rename = "type")]
    pub kind: SpanKind,
    #[serde(default)]
    pub name: Option<String>,
    pub start_time: String,
    #[serde(default)]
    pub end_time: Option<String>,
    #[serde(default)]
    pub completion_start_time: Option<String>,
    #[serde(default)]
    pub model: Option<String>,
    #[serde(default)]
    pub input: Option<Value>,
    #[serde(default)]
    pub output: Option<Value>,
    #[serde(default)]
    pub metadata: Option<Value>,
    #[serde(default)]
    pub level: Option<String>,
    #[serde(default)]
    pub status_message: Option<String>,
    #[serde(default)]
    pub parent_observation_id: Option<String>,
    #[serde(default)]
    pub usage_details: Option<HashMap<String, Value>>,
    #[serde(default)]
    pub total_cost: Option<f64>,
    #[serde(default)]
    pub latency: Option<f64>,
    #[serde(default)]
    pub trace_name: Option<String>,
    #[serde(default)]
    pub tags: Option<Vec<String>>,
    #[serde(default)]
    pub user_id: Option<String>,
    #[serde(default)]
    pub session_id: Option<String>,
    #[serde(default)]
    pub release: Option<String>,
}

/// A score as `/v3/scores` returns it. `value` is a number, a boolean or a string
/// depending on the data type, and the target sits in `subject`.
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ScoreRow {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub source: Option<String>,
    #[serde(default)]
    pub data_type: Option<String>,
    #[serde(default)]
    pub value: Option<Value>,
    #[serde(default)]
    pub comment: Option<String>,
    #[serde(default)]
    pub subject: Option<Subject>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct Subject {
    pub kind: String,
    pub id: String,
}

/// Payloads come as JSON text. Parse objects, arrays and quoted strings;
/// leave plain text, which a model reply usually is, alone.
fn payload(v: Option<Value>) -> Option<Value> {
    match v? {
        Value::Null => None,
        Value::String(s) => {
            let t = s.trim_start();
            if t.starts_with(['{', '[', '"'])
                && let Ok(parsed) = serde_json::from_str::<Value>(&s)
            {
                return Some(parsed);
            }
            Some(Value::String(s))
        }
        other => Some(other),
    }
}

fn token_count(map: &HashMap<String, Value>, key: &str) -> Option<u64> {
    let v = map.get(key)?;
    v.as_u64().or_else(|| v.as_f64().map(|f| f as u64))
}

impl Row {
    /// The page's "download JSON" writes an empty string for a root row's parent.
    fn parent(&self) -> Option<&str> {
        self.parent_observation_id
            .as_deref()
            .filter(|p| !p.is_empty())
    }

    pub fn into_observation(self) -> Observation {
        let parent_observation_id = self.parent().map(str::to_string);
        let usage = self.usage_details.as_ref().and_then(|u| {
            let (input, output, total) = (
                token_count(u, "input"),
                token_count(u, "output"),
                token_count(u, "total"),
            );
            (input.is_some() || output.is_some() || total.is_some()).then_some(Usage {
                input,
                output,
                total,
                unit: None,
            })
        });
        Observation {
            id: self.id,
            trace_id: self.trace_id,
            kind: self.kind,
            name: self.name,
            start_time: self.start_time,
            end_time: self.end_time,
            completion_start_time: self.completion_start_time,
            model: self.model.filter(|m| !m.is_empty()),
            input: payload(self.input),
            output: payload(self.output),
            metadata: self.metadata,
            level: self.level,
            status_message: self.status_message.filter(|m| !m.is_empty()),
            parent_observation_id,
            usage,
            calculated_total_cost: self.total_cost,
        }
    }
}

/// Build the trace a set of rows describes. With `sum_cost` the trace's cost is
/// the sum of its rows' costs, which is only right when every row of the trace
/// is present.
pub fn trace_from_rows(rows: &[Row], sum_cost: bool) -> Option<Trace> {
    let first = rows
        .iter()
        .min_by_key(|r| crate::model::time_key(&r.start_time))?;
    let root = rows
        .iter()
        .filter(|r| r.parent().is_none())
        .min_by_key(|r| crate::model::time_key(&r.start_time))
        .unwrap_or(first);
    let cost = sum_cost
        .then(|| rows.iter().filter_map(|r| r.total_cost).sum::<f64>())
        .filter(|c| rows.iter().any(|r| r.total_cost.is_some()) && c.is_finite());
    Some(Trace {
        id: root.trace_id.clone(),
        name: root.trace_name.clone().or_else(|| root.name.clone()),
        timestamp: first.start_time.clone(),
        input: payload(root.input.clone()),
        output: payload(root.output.clone()),
        tags: root.tags.clone().unwrap_or_default(),
        user_id: root.user_id.clone().filter(|s| !s.is_empty()),
        session_id: root.session_id.clone().filter(|s| !s.is_empty()),
        release: root.release.clone().filter(|s| !s.is_empty()),
        latency: root.latency,
        total_cost: cost,
        level: root.level.clone(),
        rows_unread: false,
    })
}

impl ScoreRow {
    /// `None` when the score is attached to something other than a trace or
    /// one of its observations (a session or dataset run, say).
    pub fn into_score(self, trace_id: &str) -> Option<Score> {
        let observation_id = match &self.subject {
            Some(s) if s.kind == "observation" => Some(s.id.clone()),
            Some(s) if s.kind == "trace" => None,
            Some(_) => return None,
            None => None,
        };
        let (value, string_value) = match self.value {
            Some(Value::Number(n)) => (n.as_f64(), None),
            Some(Value::Bool(b)) => (Some(if b { 1.0 } else { 0.0 }), None),
            Some(Value::String(s)) => (None, Some(s)),
            _ => (None, None),
        };
        Some(Score {
            id: self.id,
            trace_id: trace_id.to_string(),
            name: self.name,
            value,
            string_value,
            comment: self.comment,
            observation_id,
            source: self.source,
            data_type: self.data_type,
        })
    }
}

fn parse_err(e: impl std::fmt::Display) -> Error {
    Error::Parse(e.to_string())
}

impl Client {
    /// Version the server reports on `/api/public/health`, if it reports one.
    pub async fn server_version(&self) -> Result<Option<String>> {
        let url = format!("{}/api/public/health", self.base_url);
        let resp = self.send_retrying(|| self.http.get(&url)).await?;
        let body: Value = resp.json().await.map_err(parse_err)?;
        Ok(body
            .get("version")
            .and_then(Value::as_str)
            .map(str::to_string))
    }

    async fn v2_rows(&self, params: &[(&str, String)], max: usize) -> Result<(Vec<Row>, bool)> {
        let url = format!("{}/api/public/v2/observations", self.base_url);
        let mut rows: Vec<Row> = Vec::new();
        let mut cursor: Option<String> = None;
        for _ in 0..MAX_PAGES {
            let resp = self
                .send_retrying(|| {
                    let mut q: Vec<(&str, String)> = params.to_vec();
                    q.push(("limit", PAGE_LIMIT.to_string()));
                    if let Some(c) = &cursor {
                        q.push(("cursor", c.clone()));
                    }
                    self.http.get(&url).query(&q)
                })
                .await?;
            let page: Page<Row> = resp.json().await.map_err(parse_err)?;
            rows.extend(page.data);
            // An empty page can still carry a cursor; the last page has none.
            cursor = page.meta.and_then(|m| m.cursor);
            if cursor.is_none() || rows.len() >= max {
                break;
            }
        }
        let more = cursor.is_some() || rows.len() > max;
        rows.truncate(max);
        Ok((rows, more))
    }

    /// Recent traces, newest first, one per root observation. Cost is left
    /// empty: a root row alone does not carry its trace's cost.
    pub async fn v2_list_traces(&self) -> Result<Vec<Trace>> {
        let from = (chrono::Utc::now() - chrono::Duration::days(LIST_WINDOW_DAYS))
            .to_rfc3339_opts(SecondsFormat::Millis, true);
        let (rows, _) = self
            .v2_rows(
                &[
                    ("filter", ROOT_FILTER.to_string()),
                    ("fromStartTime", from),
                    ("fields", LIST_FIELDS.to_string()),
                ],
                MAX_LIST_ROWS,
            )
            .await?;
        let mut traces: Vec<Trace> = rows
            .iter()
            .filter_map(|r| trace_from_rows(std::slice::from_ref(r), false))
            .collect();
        // a trace with several root spans lists once, at its earliest
        traces.sort_by(|a, b| a.timestamp.cmp(&b.timestamp));
        let mut seen = std::collections::HashSet::new();
        traces.retain(|t| seen.insert(t.id.clone()));
        traces.sort_by(|a, b| b.timestamp.cmp(&a.timestamp));
        Ok(traces)
    }

    /// A trace and its observations. Needs no time range when the id is known.
    pub async fn v2_trace(&self, trace_id: &str) -> Result<(Trace, Vec<Observation>)> {
        let (rows, more) = self
            .v2_rows(
                &[
                    ("traceId", trace_id.to_string()),
                    ("fields", TRACE_FIELDS.to_string()),
                ],
                // every page we are willing to read; the caller keeps the start and the end
                MAX_PAGES * PAGE_LIMIT as usize,
            )
            .await?;
        let mut trace =
            trace_from_rows(&rows, true).ok_or_else(|| Error::NotFound(trace_id.into()))?;
        trace.rows_unread = more;
        Ok((trace, rows.into_iter().map(Row::into_observation).collect()))
    }

    pub async fn v3_scores(&self, trace_id: &str) -> Result<Vec<Score>> {
        let url = format!("{}/api/public/v3/scores", self.base_url);
        let mut out = Vec::new();
        let mut cursor: Option<String> = None;
        for _ in 0..MAX_PAGES {
            let resp = self
                .send_retrying(|| {
                    let mut q = vec![
                        ("traceId", trace_id.to_string()),
                        ("limit", "100".to_string()),
                        ("fields", SCORE_FIELDS.to_string()),
                    ];
                    if let Some(c) = &cursor {
                        q.push(("cursor", c.clone()));
                    }
                    self.http.get(&url).query(&q)
                })
                .await?;
            let page: Page<ScoreRow> = resp.json().await.map_err(parse_err)?;
            out.extend(page.data.into_iter().filter_map(|s| s.into_score(trace_id)));
            cursor = page.meta.and_then(|m| m.cursor);
            if cursor.is_none() {
                break;
            }
        }
        Ok(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use wiremock::matchers::{method, path, query_param, query_param_is_missing};
    use wiremock::{Mock, MockServer, ResponseTemplate};

    fn fixture(name: &str) -> Value {
        let p = format!("{}/tests/fixtures/{name}.json", env!("CARGO_MANIFEST_DIR"));
        serde_json::from_str(&std::fs::read_to_string(p).unwrap()).unwrap()
    }

    fn rows_of(name: &str) -> Vec<Row> {
        serde_json::from_value(fixture(name)["observations"].clone()).unwrap()
    }

    #[test]
    fn payload_parses_json_text_and_leaves_plain_text() {
        let obj = payload(Some(Value::String(r#"{"a":1}"#.into()))).unwrap();
        assert_eq!(obj["a"], 1);
        let arr = payload(Some(Value::String("[1,2]".into()))).unwrap();
        assert_eq!(arr.as_array().unwrap().len(), 2);
        // a model reply that happens to be a number stays text
        assert_eq!(
            payload(Some(Value::String("42".into()))),
            Some(Value::String("42".into()))
        );
        assert_eq!(
            payload(Some(Value::String("not { json".into()))),
            Some(Value::String("not { json".into()))
        );
        assert_eq!(payload(Some(Value::Null)), None);
        assert_eq!(payload(None), None);
    }

    #[test]
    fn tool_error_fixture_keeps_its_shape() {
        let rows = rows_of("tool_error");
        assert_eq!(rows.len(), 14);
        let trace = trace_from_rows(&rows, true).unwrap();
        assert_eq!(trace.id, "db9902e7bdee67af4dd47931c0601f67");
        assert_eq!(trace.name.as_deref(), Some("support-agent"));
        assert_eq!(trace.session_id.as_deref(), Some("tool_error-16567d"));
        assert_eq!(trace.tags, vec!["synthetic", "error"]);

        let obs: Vec<Observation> = rows.into_iter().map(Row::into_observation).collect();
        let tool = obs
            .iter()
            .find(|o| o.name.as_deref() == Some("issue_refund"))
            .unwrap();
        assert_eq!(tool.kind, SpanKind::Tool);
        assert_eq!(tool.level.as_deref(), Some("ERROR"));
        assert!(
            tool.status_message
                .as_deref()
                .unwrap()
                .contains("403 Forbidden")
        );
        // the tool's arguments were a JSON string; they are an object now
        assert_eq!(tool.input.as_ref().unwrap()["amount"], 129.0);

        let model = obs
            .iter()
            .filter(|o| o.kind == SpanKind::Generation)
            .min_by(|a, b| a.start_time.cmp(&b.start_time))
            .unwrap();
        assert_eq!(model.model.as_deref(), Some("scripted-gpt-4.1"));
        let u = model.usage.as_ref().unwrap();
        assert_eq!((u.input, u.output, u.total), (Some(51), Some(35), Some(86)));
    }

    #[test]
    fn every_fixture_row_parses_and_builds_a_tree() {
        for name in [
            "ok",
            "tool_error",
            "run_fails",
            "session_1",
            "big",
            "adk_status",
            "adk_tool_error",
            "adk_status_nocontent",
            "adk_tool_error_nocontent",
            "seed_rag",
            "seed_travel",
            "page-download",
        ] {
            let rows = rows_of(name);
            assert!(!rows.is_empty(), "{name}");
            let obs: Vec<Observation> = rows.into_iter().map(Row::into_observation).collect();
            let (tree, stats) = crate::parser::build_tree(&obs, &[]);
            assert_eq!(tree.len(), 1, "{name} has one root");
            assert_eq!(stats.orphan_count, 0, "{name}");
        }
    }

    #[test]
    fn score_value_shapes() {
        let page: Page<ScoreRow> = serde_json::from_value(fixture("scores_v3")).unwrap();
        let scores: Vec<Score> = page
            .data
            .into_iter()
            .filter_map(|s| s.into_score("t-1"))
            .collect();
        assert_eq!(scores.len(), 2);
        let resolved = scores.iter().find(|s| s.name == "resolved").unwrap();
        assert_eq!(resolved.value, Some(0.0));
        assert_eq!(resolved.data_type.as_deref(), Some("BOOLEAN"));
        let helpful = scores.iter().find(|s| s.name == "helpfulness").unwrap();
        assert_eq!(helpful.value, Some(0.4));
        assert!(helpful.observation_id.is_none());

        let cat: ScoreRow = serde_json::from_value(serde_json::json!({
            "id": "s", "name": "tone", "dataType": "CATEGORICAL", "value": "polite",
            "subject": {"kind": "observation", "id": "o-9"}
        }))
        .unwrap();
        let s = cat.into_score("t-1").unwrap();
        assert_eq!(s.string_value.as_deref(), Some("polite"));
        assert_eq!(s.observation_id.as_deref(), Some("o-9"));

        let session: ScoreRow = serde_json::from_value(serde_json::json!({
            "id": "s", "name": "x", "subject": {"kind": "session", "id": "sess"}
        }))
        .unwrap();
        assert!(session.into_score("t-1").is_none());
    }

    #[tokio::test]
    async fn v2_trace_follows_the_cursor_and_sums_cost() {
        let server = MockServer::start().await;
        let all = fixture("tool_error")["observations"]
            .as_array()
            .unwrap()
            .clone();
        let (a, b) = all.split_at(10);
        Mock::given(method("GET"))
            .and(path("/api/public/v2/observations"))
            .and(query_param("traceId", "t-1"))
            .and(query_param_is_missing("cursor"))
            .respond_with(
                ResponseTemplate::new(200)
                    .set_body_json(serde_json::json!({"data": a, "meta": {"cursor": "next-1"}})),
            )
            .expect(1)
            .mount(&server)
            .await;
        Mock::given(method("GET"))
            .and(path("/api/public/v2/observations"))
            .and(query_param("cursor", "next-1"))
            .respond_with(
                ResponseTemplate::new(200)
                    .set_body_json(serde_json::json!({"data": b, "meta": {}})),
            )
            .expect(1)
            .mount(&server)
            .await;

        let client = Client::with_base_url(server.uri());
        let (trace, obs) = client.v2_trace("t-1").await.unwrap();
        assert_eq!(obs.len(), 14);
        assert_eq!(trace.name.as_deref(), Some("support-agent"));
        assert!(!trace.rows_unread);
    }

    #[tokio::test]
    async fn v2_trace_says_when_pages_remain_past_the_ceiling() {
        let server = MockServer::start().await;
        Mock::given(method("GET"))
            .and(path("/api/public/v2/observations"))
            .respond_with(ResponseTemplate::new(200).set_body_json(
                serde_json::json!({"data": fixture("ok")["observations"], "meta": {"cursor": "more"}}),
            ))
            .mount(&server)
            .await;
        let client = Client::with_base_url(server.uri());
        let (trace, _) = client.v2_trace("t-1").await.unwrap();
        assert!(trace.rows_unread);
    }

    #[tokio::test]
    async fn v2_trace_asks_for_the_field_groups_it_needs() {
        let server = MockServer::start().await;
        Mock::given(method("GET"))
            .and(path("/api/public/v2/observations"))
            .and(query_param("fields", TRACE_FIELDS))
            .respond_with(ResponseTemplate::new(200).set_body_json(
                serde_json::json!({"data": fixture("ok")["observations"], "meta": {}}),
            ))
            .expect(1)
            .mount(&server)
            .await;
        let client = Client::with_base_url(server.uri());
        client.v2_trace("t-1").await.unwrap();
    }

    #[tokio::test]
    async fn v2_trace_with_no_rows_is_not_found() {
        let server = MockServer::start().await;
        Mock::given(method("GET"))
            .and(path("/api/public/v2/observations"))
            .respond_with(
                ResponseTemplate::new(200)
                    .set_body_json(serde_json::json!({"data": [], "meta": {}})),
            )
            .mount(&server)
            .await;
        let client = Client::with_base_url(server.uri());
        let err = client.v2_trace("nope").await.unwrap_err();
        assert!(matches!(err, Error::NotFound(id) if id == "nope"));
    }

    #[tokio::test]
    async fn v2_list_sends_root_filter_and_time_bound() {
        let server = MockServer::start().await;
        let roots: Vec<Value> = ["ok", "tool_error"]
            .iter()
            .map(|n| fixture(n)["observations"][0].clone())
            .collect();
        Mock::given(method("GET"))
            .and(path("/api/public/v2/observations"))
            .and(query_param("filter", ROOT_FILTER))
            .and(wiremock::matchers::query_param_contains(
                "fromStartTime",
                "T",
            ))
            .respond_with(
                ResponseTemplate::new(200)
                    .set_body_json(serde_json::json!({"data": roots, "meta": {}})),
            )
            .expect(1)
            .mount(&server)
            .await;
        let client = Client::with_base_url(server.uri());
        let traces = client.v2_list_traces().await.unwrap();
        assert_eq!(traces.len(), 2);
        assert!(traces.iter().all(|t| t.total_cost.is_none()));
    }

    #[tokio::test]
    async fn v2_list_has_one_entry_per_trace_newest_first() {
        let server = MockServer::start().await;
        let first = fixture("tool_error")["observations"][0].clone();
        let mut second_root = first.clone(); // a second parentless span, same trace
        second_root["id"] = "another-root".into();
        let mut older = fixture("ok")["observations"][0].clone();
        older["startTime"] = "2020-01-01T00:00:00.000Z".into();
        Mock::given(method("GET"))
            .and(path("/api/public/v2/observations"))
            .respond_with(ResponseTemplate::new(200).set_body_json(
                serde_json::json!({"data": [older, first, second_root], "meta": {}}),
            ))
            .mount(&server)
            .await;
        let traces = Client::with_base_url(server.uri())
            .v2_list_traces()
            .await
            .unwrap();
        assert_eq!(traces.len(), 2, "two roots of one trace list once");
        assert!(traces[0].timestamp > traces[1].timestamp, "newest first");
    }

    #[tokio::test]
    async fn v3_scores_maps_subject_and_value() {
        let server = MockServer::start().await;
        Mock::given(method("GET"))
            .and(path("/api/public/v3/scores"))
            .and(query_param("traceId", "t-1"))
            .and(query_param("fields", SCORE_FIELDS))
            .respond_with(ResponseTemplate::new(200).set_body_json(fixture("scores_v3")))
            .expect(1)
            .mount(&server)
            .await;
        let client = Client::with_base_url(server.uri());
        let scores = client.v3_scores("t-1").await.unwrap();
        assert_eq!(scores.len(), 2);
        assert!(scores.iter().all(|s| s.trace_id == "t-1"));
    }

    #[tokio::test]
    async fn health_reports_the_server_version() {
        let server = MockServer::start().await;
        Mock::given(method("GET"))
            .and(path("/api/public/health"))
            .respond_with(
                ResponseTemplate::new(200)
                    .set_body_json(serde_json::json!({"status": "OK", "version": "4.94.0"})),
            )
            .mount(&server)
            .await;
        let client = Client::with_base_url(server.uri());
        assert_eq!(
            client.server_version().await.unwrap().as_deref(),
            Some("4.94.0")
        );
    }
}
