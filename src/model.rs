use serde::{Deserialize, Serialize};
use std::fmt;

/// Observation kinds Langfuse reports. Newer servers and OpenTelemetry sources
/// send more kinds than the original three; any kind not listed here is read
/// as `Other` with its own name kept, and never fails the parse.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum SpanKind {
    Span,
    Generation,
    Event,
    Agent,
    Tool,
    Chain,
    Retriever,
    Embedding,
    Evaluator,
    Guardrail,
    Other(OtherKind),
}

/// A kind this program does not know, as an index into a small table of the
/// names seen so far, so that `SpanKind` stays `Copy`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct OtherKind(u8);

const MAX_OTHER_KINDS: usize = 255;
static OTHER_KINDS: std::sync::Mutex<Vec<String>> = std::sync::Mutex::new(Vec::new());

/// Whether a recorded level is ERROR, however it is cased.
pub fn level_is_error(level: Option<&str>) -> bool {
    level.is_some_and(|l| l.eq_ignore_ascii_case("ERROR"))
}

/// A timestamp as something that sorts by when it happened, not by its text:
/// `…:01Z` is before `…:01.5Z`, and `+04:00` is not `Z`. One that does not parse
/// sorts after every one that does, by its text.
pub fn time_key(s: &str) -> (bool, i64, &str) {
    match chrono::DateTime::parse_from_rfc3339(s) {
        Ok(t) => (false, t.timestamp_nanos_opt().unwrap_or(i64::MAX), ""),
        Err(_) => (true, 0, s),
    }
}

impl SpanKind {
    pub fn from_name(name: &str) -> SpanKind {
        match name.trim().to_uppercase().as_str() {
            "SPAN" => Self::Span,
            "GENERATION" => Self::Generation,
            "EVENT" => Self::Event,
            "AGENT" => Self::Agent,
            "TOOL" => Self::Tool,
            "CHAIN" => Self::Chain,
            "RETRIEVER" => Self::Retriever,
            "EMBEDDING" => Self::Embedding,
            "EVALUATOR" => Self::Evaluator,
            "GUARDRAIL" => Self::Guardrail,
            other => {
                let other = other.to_string();
                let mut seen = OTHER_KINDS.lock().unwrap_or_else(|e| e.into_inner());
                let at = match seen.iter().position(|n| *n == other) {
                    Some(at) => at,
                    None if seen.len() < MAX_OTHER_KINDS => {
                        seen.push(other);
                        seen.len() - 1
                    }
                    // past the table: further new kinds read as UNKNOWN
                    None => MAX_OTHER_KINDS,
                };
                Self::Other(OtherKind(at as u8))
            }
        }
    }

    /// The kind's own name when it is not one this program knows.
    pub fn other_name(self) -> Option<String> {
        match self {
            Self::Other(OtherKind(i)) => {
                let seen = OTHER_KINDS.lock().unwrap_or_else(|e| e.into_inner());
                Some(
                    seen.get(i as usize)
                        .cloned()
                        .unwrap_or_else(|| "UNKNOWN".into()),
                )
            }
            _ => None,
        }
    }
}

impl Serialize for SpanKind {
    fn serialize<S: serde::Serializer>(&self, s: S) -> std::result::Result<S::Ok, S::Error> {
        s.collect_str(self)
    }
}

impl<'de> Deserialize<'de> for SpanKind {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> std::result::Result<Self, D::Error> {
        Ok(Self::from_name(&String::deserialize(d)?))
    }
}

impl fmt::Display for SpanKind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let s = match self {
            Self::Span => "SPAN",
            Self::Generation => "GENERATION",
            Self::Event => "EVENT",
            Self::Agent => "AGENT",
            Self::Tool => "TOOL",
            Self::Chain => "CHAIN",
            Self::Retriever => "RETRIEVER",
            Self::Embedding => "EMBEDDING",
            Self::Evaluator => "EVALUATOR",
            Self::Guardrail => "GUARDRAIL",
            Self::Other(_) => return f.write_str(&self.other_name().unwrap_or_default()),
        };
        f.write_str(s)
    }
}

// --- Langfuse API response types ---

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Trace {
    pub id: String,
    #[serde(default)]
    pub name: Option<String>,
    pub timestamp: String,
    #[serde(default)]
    pub input: Option<serde_json::Value>,
    #[serde(default)]
    pub output: Option<serde_json::Value>,
    #[serde(default)]
    pub tags: Vec<String>,
    #[serde(default)]
    pub user_id: Option<String>,
    #[serde(default)]
    pub session_id: Option<String>,
    #[serde(default)]
    pub release: Option<String>,
    #[serde(default)]
    pub latency: Option<f64>,
    #[serde(default)]
    pub total_cost: Option<f64>,
    /// Level of the trace's root step (DEFAULT, WARNING, ERROR) where the API
    /// gives one; the legacy API does not.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub level: Option<String>,
    /// The API had more rows than we read: the end of the run is missing.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub rows_unread: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Observation {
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
    pub input: Option<serde_json::Value>,
    #[serde(default)]
    pub output: Option<serde_json::Value>,
    #[serde(default)]
    pub metadata: Option<serde_json::Value>,
    #[serde(default)]
    pub level: Option<String>,
    #[serde(default)]
    pub status_message: Option<String>,
    #[serde(default)]
    pub parent_observation_id: Option<String>,
    #[serde(default)]
    pub usage: Option<Usage>,
    #[serde(default)]
    pub calculated_total_cost: Option<f64>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Usage {
    #[serde(default)]
    pub input: Option<u64>,
    #[serde(default)]
    pub output: Option<u64>,
    #[serde(default)]
    pub total: Option<u64>,
    #[serde(default)]
    pub unit: Option<String>,
}

// --- Domain types (served to frontend) ---

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SpanNode {
    pub id: String,
    pub name: String,
    pub kind: SpanKind,
    pub start_time: String,
    pub end_time: Option<String>,
    pub duration_ms: Option<f64>,
    pub ttft_ms: Option<f64>,
    pub status: SpanStatus,
    pub status_message: Option<String>,
    pub model: Option<String>,
    pub input: Option<serde_json::Value>,
    pub output: Option<serde_json::Value>,
    pub metadata: Option<serde_json::Value>,
    pub tokens_in: Option<u64>,
    pub tokens_out: Option<u64>,
    pub tokens_total: Option<u64>,
    pub cost: Option<f64>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub scores: Vec<Score>,
    pub children: Vec<SpanNode>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum SpanStatus {
    Ok,
    Warning,
    Error,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TraceStats {
    pub total_duration_ms: Option<f64>,
    pub total_tokens_in: u64,
    pub total_tokens_out: u64,
    pub total_cost: f64,
    pub span_count: usize,
    pub generation_count: usize,
    pub event_count: usize,
    pub error_count: usize,
    pub deepest_nesting: usize,
    pub orphan_count: usize,
    pub truncated: bool,
    /// Rows left out of the middle of a cut trace.
    pub omitted: usize,
    /// Rows past the read ceiling were never fetched, so the real end is missing.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub tail_unread: bool,
    /// Scores on the trace itself (an eval result such as `resolved=false`).
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub scores: Vec<Score>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub model_breakdown: Vec<ModelStats>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ModelStats {
    pub model: String,
    pub count: usize,
    pub tokens_in: u64,
    pub tokens_out: u64,
    pub cost: f64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Score {
    pub id: String,
    pub trace_id: String,
    pub name: String,
    #[serde(default)]
    pub value: Option<f64>,
    #[serde(default)]
    pub string_value: Option<String>,
    #[serde(default)]
    pub comment: Option<String>,
    #[serde(default)]
    pub observation_id: Option<String>,
    #[serde(default)]
    pub source: Option<String>,
    #[serde(default)]
    pub data_type: Option<String>,
}

// --- Errors ---

pub type Result<T> = std::result::Result<T, Error>;

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("HTTP request failed: {0}")]
    Http(#[from] reqwest::Error),

    #[error("failed to parse response: {0}")]
    Parse(String),

    /// A saved trace file that cannot be used: a usage error, not a server one.
    #[error("{0}")]
    File(String),

    #[error("authentication failed (check your Langfuse keys)")]
    Auth,

    #[error("trace not found: {0}")]
    NotFound(String),

    #[error("rate limited - try again shortly")]
    RateLimit,

    #[error("upstream error: {0}")]
    Upstream(String),

    #[error("explanation failed: {0}")]
    Explain(String),
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn span_kind_display() {
        assert_eq!(SpanKind::Span.to_string(), "SPAN");
        assert_eq!(SpanKind::Generation.to_string(), "GENERATION");
        assert_eq!(SpanKind::Event.to_string(), "EVENT");
    }

    #[test]
    fn span_kind_reads_newer_kinds_and_never_fails_on_unknown_ones() {
        for (text, kind) in [
            ("AGENT", SpanKind::Agent),
            ("TOOL", SpanKind::Tool),
            ("CHAIN", SpanKind::Chain),
            ("RETRIEVER", SpanKind::Retriever),
            ("SOMETHING_NEW", SpanKind::from_name("SOMETHING_NEW")),
        ] {
            let json = format!("\"{text}\"");
            assert_eq!(serde_json::from_str::<SpanKind>(&json).unwrap(), kind);
        }
    }

    #[test]
    fn span_kind_roundtrips_through_json() {
        for kind in [
            SpanKind::Span,
            SpanKind::Generation,
            SpanKind::Event,
            SpanKind::Tool,
        ] {
            let json = serde_json::to_string(&kind).unwrap();
            let back: SpanKind = serde_json::from_str(&json).unwrap();
            assert_eq!(kind, back);
        }
    }

    #[test]
    fn span_kind_deserializes_from_langfuse_format() {
        assert_eq!(
            serde_json::from_str::<SpanKind>(r#""SPAN""#).unwrap(),
            SpanKind::Span
        );
        assert_eq!(
            serde_json::from_str::<SpanKind>(r#""GENERATION""#).unwrap(),
            SpanKind::Generation
        );
        assert_eq!(
            serde_json::from_str::<SpanKind>(r#""EVENT""#).unwrap(),
            SpanKind::Event
        );
    }

    #[test]
    fn score_deserializes_from_langfuse_response() {
        let json = r#"{
            "id": "s-1",
            "traceId": "t-1",
            "name": "user-feedback",
            "value": 1.0,
            "comment": "great",
            "source": "API"
        }"#;
        let score: Score = serde_json::from_str(json).unwrap();
        assert_eq!(score.id, "s-1");
        assert_eq!(score.name, "user-feedback");
        assert_eq!(score.value, Some(1.0));
        assert_eq!(score.comment.as_deref(), Some("great"));
    }

    #[test]
    fn score_deserializes_string_value() {
        let json = r#"{
            "id": "s-2",
            "traceId": "t-1",
            "name": "category",
            "stringValue": "positive",
            "dataType": "CATEGORICAL"
        }"#;
        let score: Score = serde_json::from_str(json).unwrap();
        assert_eq!(score.string_value.as_deref(), Some("positive"));
        assert_eq!(score.data_type.as_deref(), Some("CATEGORICAL"));
    }

    #[test]
    fn observation_deserializes_type_field_as_kind() {
        let json = r#"{
            "id": "obs-1",
            "traceId": "trace-1",
            "type": "GENERATION",
            "startTime": "2026-06-10T14:23:01.000Z"
        }"#;
        let obs: Observation = serde_json::from_str(json).unwrap();
        assert_eq!(obs.kind, SpanKind::Generation);
        assert_eq!(obs.trace_id, "trace-1");
        assert!(obs.parent_observation_id.is_none());
    }
}
