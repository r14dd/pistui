//! The run view: a trace as the short, ordered account of what the agent did.
//!
//! A trace is a deep tree, and most of it is framework wrapping: agent steps,
//! graph nodes, routers. [`build`] walks the tree once and decides, with one
//! generic rule and no framework-specific code, which steps are worth showing:
//!
//! - every model call and tool call, and retrievals, embeddings, checks, events;
//! - a leaf step of any other kind (a plain function the app traced);
//! - the deepest failed step, wherever it sits, as the origin of an error;
//! - never a step that only contains other steps (agents, chains, spans with
//!   children), and never an empty marker next to tool calls that carry data.
//!
//! It is a pure function of the tree, so the commands, the terminal UI and the
//! tests share it.

use serde::Serialize;
use serde_json::Value;

use crate::model::{Score, SpanKind, SpanNode, SpanStatus, Trace, TraceStats};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum StepKind {
    Model,
    Tool,
    Fetch,
    Embed,
    Check,
    Event,
    Step,
    Wrapper,
}

impl StepKind {
    pub fn label(self) -> &'static str {
        match self {
            Self::Model => "MODEL",
            Self::Tool => "TOOL",
            Self::Fetch => "FETCH",
            Self::Embed => "EMBED",
            Self::Check => "CHECK",
            Self::Event => "EVENT",
            Self::Step => "STEP",
            Self::Wrapper => "WRAP",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Health {
    Ok,
    /// The step finished but its output says it did not succeed.
    Warn,
    /// The deepest failed step: where the error started.
    Failed,
    /// A step marked failed only because a step inside it failed.
    Propagated,
    /// Failed, but the same call ran again later and succeeded.
    Retried,
}

#[derive(Debug, Clone)]
pub struct Step {
    /// Position in the run view. `None` for hidden steps.
    pub n: Option<usize>,
    pub depth: usize,
    pub id: String,
    pub kind: StepKind,
    pub raw_kind: SpanKind,
    pub name: String,
    pub model: Option<String>,
    pub start_time: String,
    pub duration_ms: Option<f64>,
    pub tokens_in: Option<u64>,
    pub tokens_out: Option<u64>,
    pub cost: Option<f64>,
    pub health: Health,
    /// The sub-agent this step ran under, when the run has more than one.
    pub lane: Option<String>,
    /// Tools this model call asked for that no later step ran.
    pub unrun: Vec<String>,
    /// Scores recorded on this step, as text.
    pub scores: Vec<String>,
    pub message: Option<String>,
    pub input: Option<Value>,
    pub output: Option<Value>,
    pub metadata: Option<Value>,
}

impl Step {
    pub fn shown(&self) -> bool {
        self.n.is_some()
    }
}

#[derive(Debug, Clone, Default)]
pub struct RunView {
    /// Every step in tree order, shown or not.
    pub steps: Vec<Step>,
    pub hidden: usize,
    /// Steps where an error started and no later retry succeeded.
    pub origins: usize,
    /// Failed steps that a later identical call recovered.
    pub retried: usize,
    /// Indexes into `steps` of the shown ones, in run order (by start time).
    pub order: Vec<usize>,
}

impl RunView {
    pub fn visible(&self) -> impl Iterator<Item = &Step> {
        self.order.iter().map(|&i| &self.steps[i])
    }

    pub fn shown_count(&self) -> usize {
        self.order.len()
    }

    pub fn by_number(&self, n: usize) -> Option<&Step> {
        let i = *self.order.get(n.checked_sub(1)?)?;
        Some(&self.steps[i])
    }
}

fn step_kind(kind: SpanKind, has_children: bool) -> StepKind {
    match kind {
        SpanKind::Generation => StepKind::Model,
        SpanKind::Tool => StepKind::Tool,
        SpanKind::Retriever => StepKind::Fetch,
        SpanKind::Embedding => StepKind::Embed,
        SpanKind::Evaluator | SpanKind::Guardrail => StepKind::Check,
        SpanKind::Event => StepKind::Event,
        SpanKind::Agent | SpanKind::Chain => StepKind::Wrapper,
        SpanKind::Span | SpanKind::Other(_) if has_children => StepKind::Wrapper,
        SpanKind::Span | SpanKind::Other(_) => StepKind::Step,
    }
}

fn subtree_failed(node: &SpanNode) -> bool {
    node.status == SpanStatus::Error || node.children.iter().any(subtree_failed)
}

/// An output that reports its own failure: `{"error": ...}`.
fn output_error(output: &Option<Value>) -> Option<String> {
    let v = unwrap_tool_result(output.as_ref()?);
    let err = v.as_object()?.get("error")?;
    Some(match err {
        Value::String(s) => s.clone(),
        other => other.to_string(),
    })
}

/// A bare status code such as `TOOL_ERROR`, which says that something failed
/// but not what.
fn is_code(s: &str) -> bool {
    !s.is_empty()
        && s.chars()
            .all(|c| c.is_ascii_uppercase() || c.is_ascii_digit() || c == '_')
}

/// Why a step failed. Prefer the status message; when that is only a code,
/// take the cause from an output that reports its own error.
fn failure_message(node: &SpanNode, health: Health, warn: Option<String>) -> Option<String> {
    let status = node.status_message.clone().filter(|m| !m.is_empty());
    match health {
        Health::Failed => match status {
            Some(m) if !is_code(&m) => Some(m),
            code => output_error(&node.output).or(code),
        },
        _ => status.or(warn),
    }
}

fn has_payload(n: &SpanNode) -> bool {
    n.input.is_some() || n.output.is_some()
}

pub fn build(tree: &[SpanNode]) -> RunView {
    let mut steps = Vec::new();
    walk(tree, 0, None, &mut steps);
    clear_lone_lane(&mut steps);
    // Numbered in the order things started, not in tree order: a step whose
    // parent is missing, or a branch that ran in parallel, still lands where
    // it happened. Equal start times keep tree order.
    let mut order: Vec<usize> = (0..steps.len()).filter(|&i| steps[i].n.is_some()).collect();
    order.sort_by_cached_key(|&i| {
        let (bad, nanos, text) = crate::model::time_key(&steps[i].start_time);
        (bad, nanos, text.to_string())
    });
    for (rank, &i) in order.iter().enumerate() {
        steps[i].n = Some(rank + 1);
    }
    let hidden = steps.len() - order.len();
    let retried = mark_retried(&mut steps, &order);
    mark_unrun(&mut steps, &order);
    let origins = steps.iter().filter(|s| s.health == Health::Failed).count();
    RunView {
        steps,
        hidden,
        origins,
        retried,
        order,
    }
}

/// A failed step is `Retried` when a later step with the same kind, name and
/// input succeeded in the same lane (another sub-agent's success is not a
/// retry). Only that exact repeat counts as recovery: a different step
/// succeeding afterwards does not undo a failure.
fn mark_retried(steps: &mut [Step], order: &[usize]) -> usize {
    let failed: std::collections::HashSet<(StepKind, String)> = order
        .iter()
        .map(|&i| &steps[i])
        .filter(|s| s.health == Health::Failed && s.kind != StepKind::Wrapper)
        .map(|s| (s.kind, s.name.clone()))
        .collect();
    if failed.is_empty() {
        return 0;
    }
    // no recorded input (an agent that sends no payloads) proves nothing: two
    // such steps of one name are not the same call
    let key = |s: &Step| -> Option<(StepKind, String, String, Option<String>)> {
        let input = s.input.as_ref().filter(|v| match v {
            Value::Null => false,
            Value::String(t) => !t.is_empty(),
            _ => true,
        })?;
        Some((s.kind, s.name.clone(), input.to_string(), s.lane.clone()))
    };
    let mut ok_later = std::collections::HashSet::new();
    let mut recovered = Vec::new();
    for &i in order.iter().rev() {
        let s = &steps[i];
        if !failed.contains(&(s.kind, s.name.clone())) {
            continue;
        }
        match s.health {
            Health::Ok => {
                ok_later.extend(key(s));
            }
            Health::Failed if key(s).is_some_and(|k| ok_later.contains(&k)) => recovered.push(i),
            _ => {}
        }
    }
    for &i in &recovered {
        steps[i].health = Health::Retried;
    }
    clear_recovered_carriers(steps);
    recovered.len()
}

/// A model call that asked for a tool no later step ran: the run stopped, or
/// the call was dropped. Only judged when tool steps in this run carry the
/// names the model uses; otherwise the names do not line up and a miss means
/// nothing.
fn mark_unrun(steps: &mut [Step], order: &[usize]) {
    let lower = |t: &str| t.to_lowercase();
    let asked: Vec<Vec<String>> = order
        .iter()
        .map(|&i| match (&steps[i].kind, &steps[i].output) {
            (StepKind::Model, Some(o)) => requested_tools(o),
            _ => Vec::new(),
        })
        .collect();
    let lines_up = asked.iter().flatten().any(|name| {
        order
            .iter()
            .any(|&j| steps[j].kind == StepKind::Tool && lower(&steps[j].name) == lower(name))
    });
    if !lines_up {
        return;
    }
    for (k, &i) in order.iter().enumerate() {
        let mut missing: Vec<String> = Vec::new();
        for name in &asked[k] {
            let ran = order[k + 1..]
                .iter()
                .any(|&j| steps[j].kind != StepKind::Model && lower(&steps[j].name) == lower(name));
            if !ran && !missing.contains(name) {
                missing.push(name.clone());
            }
        }
        steps[i].unrun = missing;
    }
}

/// A step marked failed only because a step inside it failed is no longer in
/// error once every failure inside it was retried away.
fn clear_recovered_carriers(steps: &mut [Step]) {
    for i in 0..steps.len() {
        if steps[i].health != Health::Propagated {
            continue;
        }
        let depth = steps[i].depth;
        let still_failing = steps[i + 1..]
            .iter()
            .take_while(|s| s.depth > depth)
            .any(|s| s.health == Health::Failed);
        if !still_failing {
            steps[i].health = Health::Retried;
        }
    }
}

/// The agents directly under the root are the lanes of a run. A run with one
/// (a LangGraph run is one agent and its nodes) gains nothing from a label.
fn clear_lone_lane(steps: &mut [Step]) {
    let lanes: std::collections::HashSet<&str> =
        steps.iter().filter_map(|s| s.lane.as_deref()).collect();
    if lanes.len() < 2 {
        steps.iter_mut().for_each(|s| s.lane = None);
    }
}

fn walk(nodes: &[SpanNode], depth: usize, lane: Option<&str>, out: &mut Vec<Step>) {
    // Tool calls that carry data make an empty tool step beside them noise
    // (an executor marker, for instance).
    let tools_carry_data = nodes
        .iter()
        .any(|n| n.kind == SpanKind::Tool && has_payload(n));
    for node in nodes {
        let kind = step_kind(node.kind, !node.children.is_empty());
        let own_lane = if depth == 1 && node.kind == SpanKind::Agent {
            Some(node.name.as_str())
        } else {
            lane
        };
        let failed = node.status == SpanStatus::Error;
        let child_failed = node.children.iter().any(subtree_failed);
        let warn = if failed {
            None
        } else {
            output_error(&node.output)
        };
        let health = match (failed, child_failed, &warn) {
            (true, false, _) => Health::Failed,
            (true, true, _) => Health::Propagated,
            (false, _, _) if node.status == SpanStatus::Warning => Health::Warn,
            (false, _, Some(_)) if kind == StepKind::Tool => Health::Warn,
            _ => Health::Ok,
        };
        let empty_marker = node.kind == SpanKind::Tool
            && !has_payload(node)
            && health == Health::Ok
            && tools_carry_data;
        let show = match kind {
            StepKind::Wrapper => health == Health::Failed,
            _ => !empty_marker,
        };
        out.push(Step {
            n: show.then_some(0), // numbered once the whole tree is walked
            depth,
            id: node.id.clone(),
            kind,
            raw_kind: node.kind,
            // an unknown kind is named, so it does not read as a plain step
            name: match node.kind.other_name() {
                Some(kind) => clean_line(&format!("{} ({kind})", node.name)),
                None => clean_line(&node.name),
            },
            model: node.model.as_deref().map(clean_line),
            start_time: node.start_time.clone(),
            duration_ms: node.duration_ms,
            tokens_in: node.tokens_in,
            tokens_out: node.tokens_out,
            cost: node.cost,
            health,
            lane: own_lane.map(clean_line),
            unrun: Vec::new(),
            scores: node.scores.iter().map(score_text).collect(),
            message: failure_message(node, health, warn).map(|m| clean_line(&m)),
            input: node.input.clone(),
            // a tool's result, not the framework's message object around it
            output: node.output.as_ref().map(|o| {
                if kind == StepKind::Tool {
                    unwrap_tool_result(o)
                } else {
                    o.clone()
                }
            }),
            metadata: node.metadata.clone(),
        });
        walk(&node.children, depth + 1, own_lane, out);
    }
}

// --- reading payloads ---------------------------------------------------------

/// A tool result from LangChain is a message object whose `content` is the
/// result as text. Unwrap it; leave anything else alone.
pub fn unwrap_tool_result(v: &Value) -> Value {
    if let Value::Object(o) = v
        && let Some(Value::String(content)) = o.get("content")
    {
        let looks_like_message = o.contains_key("tool_call_id")
            || o.get("type").and_then(Value::as_str) == Some("tool")
            || o.get("role").and_then(Value::as_str) == Some("tool");
        if looks_like_message {
            return match serde_json::from_str::<Value>(content) {
                Ok(parsed @ (Value::Object(_) | Value::Array(_))) => parsed,
                _ => v_string(content),
            };
        }
    }
    v.clone()
}

fn v_string(s: &str) -> Value {
    Value::String(s.to_string())
}

/// The words a model said, from the shapes models are traced in: a plain
/// string, a message `{"role", "content"}`, a list of messages, or parts.
pub fn message_text(v: &Value) -> Option<String> {
    let text = match v {
        Value::String(s) => s.clone(),
        Value::Array(items) => items
            .iter()
            .filter_map(message_text)
            .collect::<Vec<_>>()
            .join(" "),
        Value::Object(o) => {
            if let Some(Value::String(s)) = o.get("content").or_else(|| o.get("text")) {
                s.clone()
            } else if let Some(parts) = o.get("parts").or_else(|| o.get("content")) {
                message_text(parts).unwrap_or_default()
            } else {
                String::new()
            }
        }
        _ => String::new(),
    };
    let text = text.trim().to_string();
    (!text.is_empty()).then_some(text)
}

/// Names of the tools a model asked for.
pub fn requested_tools(v: &Value) -> Vec<String> {
    let mut names = Vec::new();
    collect_tool_names(v, &mut names);
    names
}

fn collect_tool_names(v: &Value, out: &mut Vec<String>) {
    match v {
        Value::Array(items) => items.iter().for_each(|i| collect_tool_names(i, out)),
        Value::Object(o) => {
            if let Some(Value::Array(calls)) = o.get("tool_calls") {
                for c in calls {
                    let name = c
                        .get("name")
                        .or_else(|| c.pointer("/function/name"))
                        .and_then(Value::as_str);
                    if let Some(n) = name {
                        out.push(n.to_string());
                    }
                }
            }
            // message content blocks (Anthropic `tool_use`, others `function_call`)
            // and parts (Gemini `functionCall`, or a part with arguments)
            for key in ["content", "parts"] {
                let Some(Value::Array(parts)) = o.get(key) else {
                    continue;
                };
                for p in parts {
                    let ty = p.get("type").and_then(Value::as_str);
                    let name = if matches!(ty, Some("tool_use" | "function_call" | "tool_call")) {
                        p.get("name").and_then(Value::as_str)
                    } else if let Some(fc) =
                        p.get("functionCall").or_else(|| p.get("function_call"))
                    {
                        fc.get("name").and_then(Value::as_str)
                    } else if p.get("arguments").is_some() || p.get("args").is_some() {
                        p.get("name").and_then(Value::as_str)
                    } else {
                        None
                    };
                    if let Some(n) = name {
                        out.push(n.to_string());
                    }
                }
            }
        }
        _ => {}
    }
}

fn compact(v: &Value) -> String {
    match v {
        Value::String(s) => s.clone(),
        other => serde_json::to_string(other).unwrap_or_default(),
    }
}

// --- text rendering -----------------------------------------------------------

#[derive(Debug, Clone)]
pub struct RenderOpts {
    /// Show every step, nested, instead of the run view.
    pub tree: bool,
    /// Only failed steps and the steps inside or around them.
    pub errors_only: bool,
    /// Do not cut payloads.
    pub full: bool,
    /// Characters a payload may take before it is cut.
    pub budget: usize,
    /// Steps printed before the middle of a long run is left out.
    pub max_steps: usize,
}

/// Steps a default `get` prints before it leaves out the middle of the run.
pub const MAX_STEPS: usize = 300;

/// One line of a printed run: a step, or a stretch left out.
pub enum Row {
    Step(usize),
    Gap(usize),
    /// Recovered retries `--errors` folded into one line: how many, and the names.
    Folded(usize, String),
}

/// `--errors` lists this many retried steps; the rest are folded into one line.
pub const RETRIED_SHOWN: usize = 5;

/// The steps to print, as indexes into `rv.steps`, in order. A run longer than
/// `max_steps` keeps its first and last third and the first failures between; the rest
/// becomes gaps that say how many steps they hide. `--tree` and `--errors`
/// print everything they select.
pub fn selection(rv: &RunView, opts: &RenderOpts) -> Vec<Row> {
    let base: Vec<usize> = if opts.tree {
        (0..rv.steps.len()).collect()
    } else {
        rv.order.clone()
    };
    // a retry storm would bury the failures that matter; `--all` lists every one
    let folded: std::collections::HashSet<usize> =
        if opts.errors_only && opts.max_steps != usize::MAX {
            base.iter()
                .copied()
                .filter(|&i| rv.steps[i].health == Health::Retried)
                .skip(RETRIED_SHOWN)
                .collect()
        } else {
            Default::default()
        };
    let keep = opts.errors_only.then(|| context(rv, &folded));
    let index: Vec<usize> = base
        .iter()
        .copied()
        .filter(|&i| keep.as_ref().is_none_or(|k| k[i]))
        .collect();
    // --tree and --errors are asked for by name: they are never cut short
    if index.len() <= opts.max_steps || opts.tree || opts.errors_only {
        let mut rows = Vec::new();
        let mut said = false;
        for &i in &base {
            if folded.contains(&i) {
                if !said {
                    said = true;
                    let mut names: Vec<&str> = Vec::new();
                    for &j in base.iter().filter(|j| folded.contains(j)) {
                        if !names.contains(&rv.steps[j].name.as_str()) {
                            names.push(&rv.steps[j].name);
                        }
                    }
                    let more = if names.len() > 3 { ", …" } else { "" };
                    names.truncate(3);
                    rows.push(Row::Folded(
                        folded.len(),
                        format!("{}{more}", names.join(", ")),
                    ));
                }
            } else if keep.as_ref().is_none_or(|k| k[i]) {
                rows.push(Row::Step(i));
            }
        }
        return rows;
    }
    let edge = opts.max_steps / 3;
    let mut rows = Vec::new();
    let mut gap = 0;
    let mut failures_kept = 0;
    for (pos, &i) in index.iter().enumerate() {
        let in_middle = pos >= edge && pos < index.len() - edge;
        // failures in the middle are kept too, up to a third of the cap, so a
        // mass outage cannot make the cut run as long as the run it replaces
        let failed = in_middle && rv.steps[i].health == Health::Failed && failures_kept < edge;
        failures_kept += usize::from(failed);
        let show = !in_middle || failed;
        if show {
            if gap > 0 {
                rows.push(Row::Gap(gap));
                gap = 0;
            }
            rows.push(Row::Step(i));
        } else {
            gap += 1;
        }
    }
    if gap > 0 {
        rows.push(Row::Gap(gap));
    }
    rows
}

impl Default for RenderOpts {
    fn default() -> Self {
        Self {
            tree: false,
            errors_only: false,
            full: false,
            budget: 110,
            max_steps: MAX_STEPS,
        }
    }
}

pub fn fmt_duration(ms: f64) -> String {
    if ms < 1.0 {
        "<1ms".into()
    } else if ms < 1000.0 {
        format!("{}ms", ms.round() as u64)
    } else if ms < 60_000.0 {
        format!("{:.1}s", ms / 1000.0)
    } else {
        format!(
            "{}m{:02}s",
            (ms / 60_000.0) as u64,
            ((ms % 60_000.0) / 1000.0) as u64
        )
    }
}

fn fmt_size(bytes: usize) -> String {
    if bytes < 1024 {
        format!("{bytes} B")
    } else {
        format!("{:.1} kB", bytes as f64 / 1024.0)
    }
}

/// Cut `s` to `max` characters and say how much was dropped.
/// Text from a trace is written by users and models. Control characters in it
/// (an ESC starts a terminal command) are replaced so printing it is safe.
pub fn clean(s: &str) -> String {
    s.chars()
        .map(|c| {
            // control codes, and the bidi overrides that make text read as something else
            let bidi = matches!(c, '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}' | '\u{2028}' | '\u{2029}');
            if (c.is_control() && c != '\n' && c != '\t') || bidi {
                '\u{fffd}'
            } else {
                c
            }
        })
        .collect()
}

/// `clean` for text that must stay on one line: names, messages, ids.
pub fn clean_line(s: &str) -> String {
    clean(s)
        .chars()
        .map(|c| if c == '\n' || c == '\t' { ' ' } else { c })
        .collect()
}

pub fn clip(s: &str, max: usize) -> String {
    let flat: String = clean(s).split_whitespace().collect::<Vec<_>>().join(" ");
    // not worth cutting for a few characters
    if flat.chars().count() <= max + max / 4 {
        return flat;
    }
    let kept: String = flat.chars().take(max).collect();
    let dropped = flat.len() - kept.len();
    format!("{kept}… (+{})", fmt_size(dropped))
}

fn unrun_note(step: &Step) -> String {
    if step.unrun.is_empty() {
        String::new()
    } else {
        format!(" NEVER RAN: {}", step.unrun.join(", "))
    }
}

/// What a step did, in one line: the words of a model, the arguments and
/// result of a tool, the payload of anything else.
pub fn summary(step: &Step) -> String {
    match step.kind {
        StepKind::Model => {
            let text = step.output.as_ref().and_then(message_text);
            let tools = step
                .output
                .as_ref()
                .map(requested_tools)
                .unwrap_or_default();
            match (text, tools.is_empty()) {
                (Some(t), true) => format!("\"{t}\""),
                (Some(t), false) => {
                    format!("\"{t}\" (calls {}){}", tools.join(", "), unrun_note(step))
                }
                (None, false) => format!("calls {}{}", tools.join(", "), unrun_note(step)),
                (None, true) => String::new(),
            }
        }
        // a tool, or any other step: what went in, then what came out; an empty side is left off
        _ => {
            let side = |v: &Option<Value>| v.as_ref().map(compact).filter(|t| !t.is_empty());
            match (side(&step.input), side(&step.output)) {
                (Some(i), Some(o)) => format!("{i} -> {o}"),
                (Some(t), None) | (None, Some(t)) => t,
                (None, None) => String::new(),
            }
        }
    }
}

/// `ERROR 403 Forbidden`, `WARN upstream 503`, or nothing for a healthy step.
pub fn status_text(step: &Step) -> String {
    match (step.health, &step.message) {
        (Health::Failed, Some(m)) => format!("ERROR {m}"),
        (Health::Failed, None) => "ERROR".into(),
        (Health::Propagated, _) => "ERROR (propagated)".into(),
        (Health::Retried, Some(m)) => format!("RETRIED ok after {m}"),
        (Health::Retried, None) => "RETRIED ok".into(),
        (Health::Warn, Some(m)) => format!("WARN {m}"),
        (Health::Warn, None) => "WARN".into(),
        (Health::Ok, _) => String::new(),
    }
}

fn step_line(step: &Step, opts: &RenderOpts, indent: usize) -> String {
    let n = match step.n {
        Some(n) => format!("{n:>2}"),
        None => " -".into(),
    };
    let label = match step.kind {
        StepKind::Model => step.model.as_deref().unwrap_or(&step.name),
        _ => &step.name,
    };
    // a wrapper has nothing of its own to say beyond its name and whether it failed
    let mut body = if step.kind == StepKind::Wrapper {
        String::new()
    } else {
        summary(step)
    };
    if !opts.full {
        body = clip(&body, opts.budget);
    }
    let status = status_text(step);
    let mut meta = Vec::new();
    if let Some(d) = step.duration_ms {
        meta.push(fmt_duration(d));
    }
    if step.tokens_in.is_some() || step.tokens_out.is_some() {
        meta.push(format!(
            "{}/{}",
            step.tokens_in.unwrap_or(0),
            step.tokens_out.unwrap_or(0)
        ));
    }
    let mut parts = vec![format!(
        "{n}  {}{:<5}",
        " ".repeat(indent),
        step.kind.label()
    )];
    if let Some(lane) = &step.lane {
        parts.push(format!("[{lane}]"));
    }
    parts.push(label.to_string());
    if !body.is_empty() {
        parts.push(body);
    }
    if !status.is_empty() {
        parts.push(status);
    }
    if !step.scores.is_empty() {
        parts.push(format!("score {}", step.scores.join("  ")));
    }
    if !meta.is_empty() {
        parts.push(meta.join("  "));
    }
    parts.join("  ")
}

fn short_time(ts: &str) -> String {
    let t: String = ts.chars().take(19).collect();
    format!("{}Z", t.replace('T', " "))
}

/// The header lines: what trace this is, how big, how it ended.
/// A score as one short piece of text: `resolved=false`, `helpfulness=0.2 "the
/// comment"`. A comment is cut; the whole score is on the step.
pub fn score_text(s: &Score) -> String {
    let value = match (&s.string_value, s.value) {
        (Some(t), _) => clean_line(t),
        (None, Some(v)) if s.data_type.as_deref() == Some("BOOLEAN") => (v != 0.0).to_string(),
        (None, Some(v)) if v.fract() == 0.0 && v.abs() < 1e15 => format!("{v:.0}"),
        (None, Some(v)) => format!("{v}"),
        (None, None) => "?".into(),
    };
    let mut out = format!("{}={value}", clean_line(&s.name));
    if let Some(c) = s.comment.as_deref().filter(|c| !c.is_empty()) {
        out.push_str(&format!(" \"{}\"", clip(&clean_line(c), 80)));
    }
    out
}

pub fn header(trace: &Trace, stats: &TraceStats, rv: &RunView) -> String {
    let mut first = vec![
        format!("trace {}", trace.id),
        clean_line(trace.name.as_deref().unwrap_or("(unnamed)")),
        short_time(&trace.timestamp),
    ];
    if let Some(ms) = stats
        .total_duration_ms
        .or(trace.latency.map(|s| s * 1000.0))
    {
        first.push(fmt_duration(ms));
    }
    if stats.total_tokens_in > 0 || stats.total_tokens_out > 0 {
        first.push(format!(
            "{} in / {} out",
            stats.total_tokens_in, stats.total_tokens_out
        ));
    }
    if stats.total_cost > 0.0 {
        // a cost that is absurdly large reads as a number with an exponent, not 300 digits
        first.push(if stats.total_cost < 1e9 {
            format!("${:.4}", stats.total_cost)
        } else {
            format!("${:.3e}", stats.total_cost)
        });
    }
    if rv.origins > 0 {
        first.push(format!(
            "{} error{}",
            rv.origins,
            if rv.origins == 1 { "" } else { "s" }
        ));
    }
    if rv.retried > 0 {
        first.push(format!("{} retried ok", rv.retried));
    }
    let mut lines = vec![first.join("  ")];
    let mut second = Vec::new();
    if let Some(s) = &trace.session_id {
        second.push(format!("session {}", clean_line(s)));
    }
    if let Some(u) = &trace.user_id {
        second.push(format!("user {}", clean_line(u)));
    }
    if !trace.tags.is_empty() {
        second.push(format!("tags {}", clean_line(&trace.tags.join(","))));
    }
    if !second.is_empty() {
        lines.push(second.join("  "));
    }
    if !stats.scores.is_empty() {
        let shown: Vec<String> = stats.scores.iter().take(8).map(score_text).collect();
        let more = stats.scores.len().saturating_sub(8);
        let tail = if more > 0 {
            format!("  (+{more} more)")
        } else {
            String::new()
        };
        lines.push(format!("scores {}{tail}", shown.join("  ")));
    }
    lines.join("\n")
}

/// Steps worth keeping when only errors matter: failed steps, whatever sits
/// inside them, and every ancestor of one.
pub fn error_context(rv: &RunView) -> Vec<bool> {
    context(rv, &Default::default())
}

/// Failed, WARN and retried steps and the steps around them, leaving out the
/// `skip`ped steps and any wrapper that was only there for them.
fn context(rv: &RunView, skip: &std::collections::HashSet<usize>) -> Vec<bool> {
    let n = rv.steps.len();
    let mut keep = vec![false; n];
    for i in 0..n {
        if !skip.contains(&i)
            && matches!(
                rv.steps[i].health,
                Health::Failed | Health::Warn | Health::Retried
            )
        {
            keep[i] = true;
            let mut depth = rv.steps[i].depth;
            for j in (0..i).rev() {
                if rv.steps[j].depth < depth {
                    keep[j] = true;
                    depth = rv.steps[j].depth;
                }
            }
        }
    }
    keep
}

/// The failure to read first. A failure after the last model call is where the
/// run ended, so it wins; otherwise the earliest failure that was not retried.
pub fn origin_to_read(rv: &RunView) -> Option<&Step> {
    let last_failed = rv.visible().filter(|s| s.health == Health::Failed).last()?;
    let last_model = rv.visible().filter(|s| s.kind == StepKind::Model).last();
    match last_model {
        Some(m) if m.n > last_failed.n => rv.visible().find(|s| s.health == Health::Failed),
        _ => Some(last_failed),
    }
}

/// What a cut or short read left out of a run, one line each.
pub fn cut_notes(stats: &TraceStats) -> Vec<String> {
    let mut notes = Vec::new();
    if stats.truncated {
        notes.push(format!(
            "CUT: {} observation{} from the middle of the run {} left out; the start, the end and the failures among them are shown, so counts and cost cover part of it",
            stats.omitted,
            if stats.omitted == 1 { "" } else { "s" },
            if stats.omitted == 1 { "is" } else { "are" }
        ));
    }
    if stats.tail_unread {
        notes.push(
            "CUT: the API has more rows than the 20,000 read; the end of the run is not shown"
                .to_string(),
        );
    }
    notes
}

/// The run view for the browser: the same steps and notes as `get`, as JSON.
pub fn web_json(trace: &Trace, stats: &TraceStats, rv: &RunView) -> Value {
    let opts = RenderOpts::default();
    let rows: Vec<Value> = selection(rv, &opts)
        .into_iter()
        .map(|row| match row {
            Row::Gap(n) => serde_json::json!({ "gap": n }),
            Row::Folded(n, _) => serde_json::json!({ "gap": n }),
            Row::Step(i) => {
                let s = &rv.steps[i];
                let label = match s.kind {
                    StepKind::Model => s.model.as_deref().unwrap_or(&s.name),
                    _ => &s.name,
                };
                serde_json::json!({
                    "n": s.n,
                    "kind": s.kind.label(),
                    "label": label,
                    "lane": s.lane,
                    "health": s.health,
                    "status": status_text(s),
                    "summary": if s.kind == StepKind::Wrapper { String::new() } else { clip(&summary(s), opts.budget) },
                    "durationMs": s.duration_ms,
                    "tokensIn": s.tokens_in,
                    "tokensOut": s.tokens_out,
                    "scores": s.scores,
                })
            }
        })
        .collect();
    let mut notes = cut_notes(stats);
    if rv.hidden > 0 {
        notes.push(format!(
            "{} wrapper step{} hidden (the tree shows them)",
            rv.hidden,
            if rv.hidden == 1 { "" } else { "s" }
        ));
    }
    serde_json::json!({
        "header": header(trace, stats, rv),
        "steps": rows,
        "notes": notes,
        "origins": rv.origins,
        "retried": rv.retried,
    })
}

pub fn render_text(trace: &Trace, stats: &TraceStats, rv: &RunView, opts: &RenderOpts) -> String {
    let mut out = header(trace, stats, rv);
    out.push_str("\n\n");
    let mut lines = 0;
    for row in selection(rv, opts) {
        match row {
            Row::Step(i) => {
                let s = &rv.steps[i];
                let indent = if opts.tree { s.depth * 2 } else { 0 };
                out.push_str(&step_line(s, opts, indent));
                out.push('\n');
            }
            Row::Gap(n) => out.push_str(&format!(
                "    … {n} more step{} (--all prints every step)\n",
                if n == 1 { "" } else { "s" }
            )),
            Row::Folded(n, names) => out.push_str(&format!(
                "    … {n} more retried step{} ({names}; all recovered; --all lists them)\n",
                if n == 1 { "" } else { "s" }
            )),
        }
        lines += 1;
    }
    if lines == 0 {
        out.push_str(if opts.errors_only {
            "no errors in this trace\n"
        } else {
            "no steps\n"
        });
    }
    out.push('\n');
    if !opts.tree && rv.hidden > 0 {
        out.push_str(&format!(
            "{} wrapper step{} hidden (--tree shows them)\n",
            rv.hidden,
            if rv.hidden == 1 { "" } else { "s" }
        ));
    }
    for note in cut_notes(stats) {
        out.push_str(&note);
        out.push('\n');
    }
    let next = origin_to_read(rv).or_else(|| rv.visible().last());
    match next {
        Some(s) => out.push_str(&format!(
            "next: pistui get {} --step {}\n",
            trace.id,
            s.n.unwrap_or(1)
        )),
        None => out.push_str(&format!("next: pistui get {} --tree\n", trace.id)),
    }
    out
}

/// One step in full: everything the trace recorded for it.
pub fn render_step(step: &Step) -> String {
    let mut out = String::new();
    let head = [
        step.n.map(|n| format!("step {n}")),
        Some(step.kind.label().to_string()),
        Some(step.name.clone()),
        step.model.clone(),
        step.duration_ms.map(fmt_duration),
    ];
    out.push_str(&head.into_iter().flatten().collect::<Vec<_>>().join("  "));
    out.push('\n');
    let status = status_text(step);
    if !status.is_empty() {
        out.push_str(&format!("{status}\n"));
    }
    for s in &step.scores {
        out.push_str(&format!("score {s}\n"));
    }
    if step.tokens_in.is_some() || step.tokens_out.is_some() {
        out.push_str(&format!(
            "tokens {} in / {} out\n",
            step.tokens_in.unwrap_or(0),
            step.tokens_out.unwrap_or(0)
        ));
    }
    for (label, v) in [("input", &step.input), ("output", &step.output)] {
        match v {
            Some(v) => {
                let pretty = serde_json::to_string_pretty(v).unwrap_or_default();
                out.push_str(&format!("\n{label}:\n{pretty}\n"));
            }
            None => out.push_str(&format!("\n{label}: none recorded\n")),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::parser;
    use crate::source::FileSource;

    fn load(name: &str) -> (Trace, TraceStats, RunView) {
        let p = format!("{}/tests/fixtures/{name}.json", env!("CARGO_MANIFEST_DIR"));
        let file = FileSource::load(std::path::Path::new(&p)).unwrap();
        let (trace, obs, scores) = file.parts();
        let (tree, stats) = parser::build_tree(&obs, &scores);
        let rv = build(&tree);
        (trace, stats, rv)
    }

    fn shown_names(rv: &RunView) -> Vec<String> {
        rv.visible().map(|s| s.name.clone()).collect()
    }

    #[test]
    fn tool_error_shows_five_steps_and_hides_nine() {
        let (_, _, rv) = load("tool_error");
        assert_eq!(rv.shown_count(), 5);
        assert_eq!(rv.hidden, 9);
        assert_eq!(rv.origins, 1);
        let failed = rv.visible().find(|s| s.health == Health::Failed).unwrap();
        assert_eq!(failed.name, "issue_refund");
        assert_eq!(failed.n, Some(4));
    }

    #[test]
    fn tool_error_text_matches_the_reviewed_output() {
        let (trace, stats, rv) = load("tool_error");
        let text = render_text(&trace, &stats, &rv, &RenderOpts::default());
        let expected = std::fs::read_to_string(format!(
            "{}/tests/fixtures/tool_error.get.txt",
            env!("CARGO_MANIFEST_DIR")
        ))
        .unwrap();
        assert_eq!(text, expected);
    }

    #[test]
    fn failing_run_names_the_origin_and_not_its_ancestors() {
        let (_, _, rv) = load("run_fails");
        assert_eq!(rv.origins, 1);
        let failed: Vec<_> = rv
            .steps
            .iter()
            .filter(|s| s.health != Health::Ok)
            .map(|s| (s.name.as_str(), s.health, s.shown()))
            .collect();
        assert_eq!(
            failed,
            vec![
                ("support-agent", Health::Propagated, false),
                ("agent", Health::Propagated, false),
                ("ScriptedModel", Health::Failed, true),
            ]
        );
    }

    #[test]
    fn counts_on_every_source() {
        // (fixture, shown, hidden)
        for (name, shown, hidden) in [
            ("ok", 5, 9),
            ("session_1", 3, 6),
            ("big", 49, 75),
            ("seed_travel", 4, 1),
            ("seed_rag", 2, 1),
            ("page-download", 3, 5),
        ] {
            let (_, _, rv) = load(name);
            assert_eq!((rv.shown_count(), rv.hidden), (shown, hidden), "{name}");
        }
    }

    #[test]
    fn adk_with_content_drops_the_empty_tool_marker() {
        let (_, _, rv) = load("adk_status");
        assert!(!shown_names(&rv).contains(&"(merged tools)".to_string()));
        assert_eq!(rv.shown_count(), 4);
    }

    #[test]
    fn adk_without_content_keeps_its_tool_steps() {
        // nothing carries data, so nothing is a marker next to data
        let (_, _, rv) = load("adk_status_nocontent");
        let names = shown_names(&rv);
        assert!(names.contains(&"get_service_status".to_string()));
        assert!(names.contains(&"get_recent_errors".to_string()));
    }

    #[test]
    fn a_bare_status_code_gives_way_to_the_cause_in_the_output() {
        let (_, _, rv) = load("adk_tool_error");
        let tool = rv.visible().find(|s| s.kind == StepKind::Tool).unwrap();
        assert_eq!(tool.health, Health::Failed);
        assert!(tool.message.as_deref().unwrap().contains("operator rights"));
        // without content there is no output to read: the code is all there is
        let (_, _, rv) = load("adk_tool_error_nocontent");
        let tool = rv.visible().find(|s| s.kind == StepKind::Tool).unwrap();
        assert_eq!(tool.message.as_deref(), Some("TOOL_ERROR"));
    }

    #[test]
    fn an_unmarked_tool_that_reports_an_error_is_a_warning() {
        let text = r#"{"observations": [
            {"id":"r","traceId":"t","type":"SPAN","startTime":"2026-12-06T00:00:00Z","name":"root"},
            {"id":"a","traceId":"t","type":"TOOL","startTime":"2026-12-06T00:00:01Z","name":"fetch",
             "parentObservationId":"r","level":"DEFAULT","input":"{}","output":"{\"error\": \"upstream 503\"}"}]}"#;
        let (_, obs, scores) = FileSource::parse(text).unwrap().parts();
        let (tree, _) = parser::build_tree(&obs, &scores);
        let rv = build(&tree);
        let tool = rv.visible().find(|s| s.kind == StepKind::Tool).unwrap();
        assert_eq!(tool.health, Health::Warn);
        assert_eq!(tool.message.as_deref(), Some("upstream 503"));
        assert_eq!(rv.origins, 0);
    }

    #[test]
    fn tree_view_shows_every_step() {
        let (trace, stats, rv) = load("tool_error");
        let opts = RenderOpts {
            tree: true,
            ..Default::default()
        };
        let text = render_text(&trace, &stats, &rv, &opts);
        assert_eq!(text.lines().filter(|l| l.contains("  WRAP ")).count(), 9);
        assert!(!text.contains("wrapper steps hidden"));
    }

    #[test]
    fn errors_only_keeps_the_failure_and_its_ancestors() {
        let (trace, stats, rv) = load("tool_error");
        let opts = RenderOpts {
            errors_only: true,
            tree: true,
            ..Default::default()
        };
        let text = render_text(&trace, &stats, &rv, &opts);
        assert!(text.contains("issue_refund"));
        assert!(!text.contains("lookup_order"));
        let (trace, stats, rv) = load("ok");
        let text = render_text(&trace, &stats, &rv, &opts);
        assert!(text.contains("no errors in this trace"));
    }

    #[test]
    fn payloads_are_cut_and_say_how_much() {
        let long = "word ".repeat(200);
        let cut = clip(&long, 50);
        assert!(cut.chars().count() < 80);
        assert!(cut.contains("… (+"), "{cut}");
        assert_eq!(clip("short  text", 50), "short text");
    }

    #[test]
    fn step_detail_prints_both_payloads_and_says_when_one_is_missing() {
        let (_, _, rv) = load("tool_error");
        let text = render_step(rv.by_number(4).unwrap());
        assert!(text.contains("ERROR 403 Forbidden"));
        assert!(text.contains("\"amount\": 129.0"));
        assert!(text.contains("output: none recorded"));
    }

    #[test]
    fn tool_output_is_shown_as_its_result_not_the_message_wrapper() {
        let wrapped = r#"{\"content\":\"{\\\"status\\\":\\\"processing\\\"}\",\"additional_kwargs\":{},\"type\":\"tool\",\"tool_call_id\":\"c1\"}"#;
        let json = format!(
            r#"{{"trace":{{"id":"t","name":"x","timestamp":"2026-12-06T00:00:00Z"}},"observations":[
            {{"id":"r","traceId":"t","type":"SPAN","name":"root","startTime":"2026-12-06T00:00:00Z","endTime":"2026-12-06T00:00:01Z"}},
            {{"id":"g","traceId":"t","type":"TOOL","name":"lookup","startTime":"2026-12-06T00:00:00Z","endTime":"2026-12-06T00:00:01Z","parentObservationId":"r","input":"{{}}","output":"{wrapped}"}}]}}"#
        );
        let dir = std::env::temp_dir().join(format!("pistui-tool-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let p = dir.join("t.json");
        std::fs::write(&p, json).unwrap();
        let (_, obs, scores) = FileSource::load(&p).unwrap().parts();
        std::fs::remove_dir_all(&dir).ok();
        let (tree, _) = parser::build_tree(&obs, &scores);
        let rv = build(&tree);
        let step = rv.visible().find(|s| s.name == "lookup").unwrap();
        let text = render_step(step);
        assert!(text.contains("\"status\": \"processing\""), "{text}");
        assert!(!text.contains("additional_kwargs"), "{text}");
        assert!(summary(step).contains("processing"));
    }

    #[test]
    fn a_cut_trace_says_so() {
        let (trace, mut stats, rv) = load("tool_error");
        let opts = RenderOpts {
            tree: false,
            errors_only: false,
            full: false,
            budget: 80,
            max_steps: MAX_STEPS,
        };
        assert!(!render_text(&trace, &stats, &rv, &opts).contains("CUT"));
        stats.truncated = true;
        stats.omitted = 7;
        assert!(
            render_text(&trace, &stats, &rv, &opts)
                .contains("CUT: 7 observations from the middle of the run are left out")
        );
        stats.tail_unread = true;
        assert!(
            render_text(&trace, &stats, &rv, &opts).contains("the end of the run is not shown")
        );
    }

    #[test]
    fn a_warning_level_step_is_flagged_with_its_message() {
        let json = r#"{"trace":{"id":"t","name":"x","timestamp":"2026-12-06T00:00:00Z"},"observations":[
            {"id":"r","traceId":"t","type":"SPAN","name":"root","startTime":"2026-12-06T00:00:00Z","endTime":"2026-12-06T00:00:01Z"},
            {"id":"g","traceId":"t","type":"GENERATION","name":"m","model":"gpt","startTime":"2026-12-06T00:00:00Z","endTime":"2026-12-06T00:00:01Z","parentObservationId":"r","level":"WARNING","statusMessage":"retried twice"}]}"#;
        let dir = std::env::temp_dir().join(format!("pistui-warn-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let p = dir.join("w.json");
        std::fs::write(&p, json).unwrap();
        let (_, obs, scores) = FileSource::load(&p).unwrap().parts();
        std::fs::remove_dir_all(&dir).ok();
        let (tree, _) = parser::build_tree(&obs, &scores);
        let rv = build(&tree);
        let step = rv.visible().find(|s| s.name == "m").unwrap();
        assert_eq!(step.health, Health::Warn);
        assert_eq!(status_text(step), "WARN retried twice");
        assert_eq!(rv.origins, 0);
    }

    #[test]
    fn a_plain_text_tool_result_stays_text() {
        let msg = |c: &str| serde_json::json!({"content": c, "type": "tool", "tool_call_id": "c"});
        assert_eq!(unwrap_tool_result(&msg("007")), serde_json::json!("007"));
        assert_eq!(unwrap_tool_result(&msg("null")), serde_json::json!("null"));
        assert_eq!(
            unwrap_tool_result(&msg(r#"{"a":1}"#)),
            serde_json::json!({"a": 1})
        );
    }

    #[test]
    fn an_unknown_step_kind_is_shown_under_its_own_name() {
        let json = r#"{"trace":{"id":"t","name":"x","timestamp":"2026-12-06T00:00:00Z"},"observations":[
            {"id":"r","traceId":"t","type":"SPAN","name":"root","startTime":"2026-12-06T00:00:00Z","endTime":"2026-12-06T00:00:01Z"},
            {"id":"g","traceId":"t","type":"reasoning","name":"think","startTime":"2026-12-06T00:00:00Z","endTime":"2026-12-06T00:00:01Z","parentObservationId":"r","input":"{}","output":"{}"}]}"#;
        let dir = std::env::temp_dir().join(format!("pistui-kind-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let p = dir.join("k.json");
        std::fs::write(&p, json).unwrap();
        let (_, obs, scores) = FileSource::load(&p).unwrap().parts();
        std::fs::remove_dir_all(&dir).ok();
        let (tree, _) = parser::build_tree(&obs, &scores);
        let rv = build(&tree);
        assert!(rv.visible().any(|s| s.name == "think (REASONING)"));
    }

    #[test]
    fn message_shapes() {
        let v: Value = serde_json::json!({"role":"assistant","content":"hi","tool_calls":[{"name":"a","args":{}}]});
        assert_eq!(message_text(&v).as_deref(), Some("hi"));
        assert_eq!(requested_tools(&v), vec!["a"]);
        let parts: Value = serde_json::json!([{"role":"assistant","parts":[{"id":"1","name":"get","arguments":{"x":1}},{"content":"done"}]}]);
        assert_eq!(message_text(&parts).as_deref(), Some("done"));
        assert_eq!(requested_tools(&parts), vec!["get"]);
        assert_eq!(message_text(&serde_json::json!({"content": ""})), None);
    }

    #[test]
    fn control_characters_in_trace_text_are_replaced() {
        assert_eq!(
            clean("a\u{1b}]0;x\u{7}b\tc\nd"),
            "a\u{fffd}]0;x\u{fffd}b\tc\nd"
        );
        assert!(!clip("\u{1b}[31mred", 50).contains('\u{1b}'));
    }

    #[test]
    fn a_failure_the_same_call_recovered_from_is_not_an_error() {
        let (_, _, rv) = load("monster");
        // two 429s on shard 0 and two on shard 10 were retried and worked
        assert_eq!(rv.retried, 4);
        // the offline shard and the final escalation never recovered
        assert_eq!(rv.origins, 2);
        let retried: Vec<_> = rv
            .visible()
            .filter(|s| s.health == Health::Retried)
            .collect();
        assert!(retried.iter().all(|s| s.name == "fetch_shard"));
        // a different step succeeding later is not a recovery (tool_error.json)
        let (_, _, rv) = load("tool_error");
        assert_eq!((rv.origins, rv.retried), (1, 0));
    }

    #[test]
    fn a_long_run_leaves_out_the_middle_but_never_a_failure() {
        let (_, _, rv) = load("monster");
        let opts = RenderOpts {
            max_steps: 30,
            ..RenderOpts::default()
        };
        let rows = selection(&rv, &opts);
        let shown: Vec<usize> = rows
            .iter()
            .filter_map(|r| if let Row::Step(i) = r { Some(*i) } else { None })
            .collect();
        let left_out: usize = rows
            .iter()
            .map(|r| if let Row::Gap(n) = r { *n } else { 0 })
            .sum();
        assert_eq!(shown.len() + left_out, rv.shown_count());
        // the start, the end and both unrecovered failures are there, with their real numbers
        let numbers: Vec<usize> = shown.iter().filter_map(|&i| rv.steps[i].n).collect();
        assert_eq!(numbers[0], 1);
        assert_eq!(*numbers.last().unwrap(), rv.shown_count());
        for s in rv.visible().filter(|s| s.health == Health::Failed) {
            assert!(
                numbers.contains(&s.n.unwrap()),
                "failure {:?} was left out",
                s.n
            );
        }
        let text = render_text(&load("monster").0, &load("monster").1, &rv, &opts);
        assert!(text.contains("more steps (--all prints every step)"));
        // under the limit nothing is left out
        let all = selection(&rv, &RenderOpts::default());
        assert!(all.iter().all(|r| matches!(r, Row::Step(_))));
    }

    #[test]
    fn steps_name_their_agent_only_when_a_run_has_several() {
        let (_, _, rv) = load("monster");
        let lanes: std::collections::HashSet<_> =
            rv.visible().filter_map(|s| s.lane.clone()).collect();
        assert!(lanes.contains("planner") && lanes.contains("worker_3"));
        // a LangGraph run is one agent and its nodes: no labels
        for f in ["tool_error", "big", "run_fails"] {
            let (_, _, rv) = load(f);
            assert!(rv.visible().all(|s| s.lane.is_none()), "{f}");
        }
    }

    #[test]
    fn clean_replaces_control_codes_and_bidi_overrides() {
        assert_eq!(
            clean("a\u{1b}[2Jb\u{7}\u{9b}c"),
            "a\u{fffd}[2Jb\u{fffd}\u{fffd}c"
        );
        assert_eq!(clean("x\u{202e}evil\u{202c}"), "x\u{fffd}evil\u{fffd}");
        assert_eq!(clean("ok\n\t日本語 😀"), "ok\n\t日本語 😀");
    }

    #[test]
    fn next_points_at_where_the_run_ended_when_a_failure_did_that() {
        // monster: the first failure (a worker's shard) is followed by more work; the escalation is last
        let (_, _, rv) = load("monster");
        assert_eq!(origin_to_read(&rv).unwrap().name, "escalate");
        // tool_error: the model answers after the failure, so the failure itself is the origin
        let (_, _, rv) = load("tool_error");
        assert_eq!(origin_to_read(&rv).unwrap().name, "issue_refund");
    }

    fn bare(name: &str, health: Health, input: Option<Value>, at: usize) -> Step {
        Step {
            n: Some(at),
            depth: 0,
            id: at.to_string(),
            kind: StepKind::Model,
            raw_kind: SpanKind::Generation,
            name: name.into(),
            model: None,
            start_time: format!("2026-01-01T00:00:{at:02}Z"),
            duration_ms: None,
            tokens_in: None,
            tokens_out: None,
            cost: None,
            health,
            lane: None,
            unrun: Vec::new(),
            scores: Vec::new(),
            message: None,
            input,
            output: None,
            metadata: None,
        }
    }

    #[test]
    fn steps_with_no_recorded_input_are_never_called_retries() {
        // content capture off: every step of this name has no input
        let mut steps = vec![
            bare("chat", Health::Failed, None, 1),
            bare("chat", Health::Ok, None, 2),
            bare(
                "chat",
                Health::Failed,
                Some(Value::String(String::new())),
                3,
            ),
            bare("chat", Health::Ok, Some(Value::String(String::new())), 4),
        ];
        assert_eq!(mark_retried(&mut steps, &[0, 1, 2, 3]), 0);
        // with an input on both sides it is a retry
        let call = Some(serde_json::json!({"q": 1}));
        let mut steps = vec![
            bare("chat", Health::Failed, call.clone(), 1),
            bare("chat", Health::Ok, call, 2),
        ];
        assert_eq!(mark_retried(&mut steps, &[0, 1]), 1);
    }

    #[test]
    fn a_tool_the_model_asked_for_and_nobody_ran_is_flagged() {
        let ask = |name: &str, at| {
            let mut s = bare("chat", Health::Ok, None, at);
            s.output = Some(serde_json::json!({"tool_calls": [{"name": name}]}));
            s
        };
        let mut ran = bare("search", Health::Ok, None, 2);
        ran.kind = StepKind::Tool;
        let mut steps = vec![ask("search", 1), ran, ask("refund", 3)];
        mark_unrun(&mut steps, &[0, 1, 2]);
        assert!(steps[0].unrun.is_empty());
        assert_eq!(steps[2].unrun, vec!["refund"]);
        assert!(summary(&steps[2]).contains("NEVER RAN: refund"));
        // names that match no tool step prove nothing: no flags at all
        let mut steps = vec![ask("a", 1), ask("b", 2)];
        mark_unrun(&mut steps, &[0, 1]);
        assert!(steps.iter().all(|s| s.unrun.is_empty()));
    }

    #[test]
    fn another_lanes_success_is_not_a_retry() {
        let call = Some(serde_json::json!({"id": 3}));
        let mut a = bare("fetch", Health::Failed, call.clone(), 1);
        a.lane = Some("a".into());
        let mut b = bare("fetch", Health::Ok, call.clone(), 2);
        b.lane = Some("b".into());
        let mut steps = vec![a.clone(), b];
        assert_eq!(mark_retried(&mut steps, &[0, 1]), 0);
        let mut again = bare("fetch", Health::Ok, call, 3);
        again.lane = Some("a".into());
        let mut steps = vec![a, again];
        assert_eq!(mark_retried(&mut steps, &[0, 1]), 1);
    }

    #[test]
    fn errors_folds_retries_past_five_but_never_a_failure() {
        let mut steps: Vec<Step> = (1..=8)
            .map(|at| bare("api", Health::Retried, None, at))
            .collect();
        steps.push(bare("pay", Health::Failed, None, 9));
        let rv = RunView {
            order: (0..steps.len()).collect(),
            steps,
            ..RunView::default()
        };
        let mut opts = RenderOpts {
            errors_only: true,
            ..RenderOpts::default()
        };
        let rows = selection(&rv, &opts);
        assert_eq!(rows.len(), RETRIED_SHOWN + 2);
        assert!(matches!(&rows[RETRIED_SHOWN], Row::Folded(3, n) if n == "api"));
        assert!(matches!(rows.last(), Some(Row::Step(8))));
        // --all lists them
        opts.max_steps = usize::MAX;
        assert_eq!(selection(&rv, &opts).len(), 9);
    }

    #[test]
    fn tree_and_errors_are_not_cut_short() {
        let (_, _, rv) = load("monster");
        for opts in [
            RenderOpts {
                tree: true,
                max_steps: 5,
                ..RenderOpts::default()
            },
            RenderOpts {
                errors_only: true,
                max_steps: 5,
                ..RenderOpts::default()
            },
        ] {
            assert!(
                selection(&rv, &opts)
                    .iter()
                    .all(|r| matches!(r, Row::Step(_)))
            );
        }
    }
}
