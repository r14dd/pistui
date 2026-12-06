//! Where traces come from. Everything downstream (cache, tree builder, server)
//! asks a [`Source`] and does not know which one it got.

use std::path::Path;

use serde::Deserialize;

use crate::langfuse::Client;
use crate::model::{Error, Observation, Result, Score, Trace};
use crate::v2::{self, Row, ScoreRow};

/// First Langfuse server version that serves the current read API. Langfuse
/// documents v4.59.0 as the floor for its SDKs that use it; the endpoints
/// themselves were confirmed only on Langfuse Cloud (4.94.0).
const V2_FROM: (u32, u32, u32) = (4, 59, 0);

/// Most traces a list holds, on either API.
pub const LIST_MAX: usize = 1000;

/// Start of the window a trace list covers, as RFC 3339.
fn list_window_start() -> String {
    (chrono::Utc::now() - chrono::Duration::days(v2::LIST_WINDOW_DAYS))
        .to_rfc3339_opts(chrono::SecondsFormat::Millis, true)
}

pub enum Source {
    /// `/traces`, `/observations`, `/scores`: Langfuse 3.x and earlier.
    Legacy(Client),
    /// `/v2/observations`, `/v3/scores`: Langfuse Cloud and 4.x.
    V2(Client),
    /// One trace read from a JSON file.
    File(Box<FileSource>),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Api {
    Legacy,
    V2,
}

/// What the caller asked for with `--api`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ApiChoice {
    Auto,
    Fixed(Api),
}

pub struct FileSource {
    trace: Trace,
    observations: Vec<Observation>,
    scores: Vec<Score>,
}

pub fn parse_version(s: &str) -> Option<(u32, u32, u32)> {
    let core = s.trim().trim_start_matches('v');
    let core = core.split(['-', '+']).next()?;
    let mut parts = core.split('.');
    let major = parts.next()?.parse().ok()?;
    let minor = parts.next().unwrap_or("0").parse().ok()?;
    let patch = parts.next().unwrap_or("0").parse().ok()?;
    Some((major, minor, patch))
}

/// Pick the API for a server version. An unknown version gets the current API,
/// since that is what Langfuse Cloud serves.
pub fn api_for_version(version: Option<&str>) -> Api {
    match version.and_then(parse_version) {
        Some(v) if v < V2_FROM => Api::Legacy,
        _ => Api::V2,
    }
}

/// Build the source for a Langfuse server. Returns it with a line saying what
/// was chosen and why, for the caller to print.
pub async fn detect(client: Client, choice: ApiChoice) -> (Source, String) {
    let (api, note) = match choice {
        ApiChoice::Fixed(api) => (api, "chosen with --api".to_string()),
        ApiChoice::Auto => match client.server_version().await {
            Ok(Some(v)) => (api_for_version(Some(&v)), format!("server {v}")),
            Ok(None) => (Api::V2, "server reports no version".to_string()),
            Err(e) => (Api::V2, format!("version check failed: {e}")),
        },
    };
    let (source, name) = match api {
        Api::Legacy => (Source::Legacy(client), "legacy read API"),
        Api::V2 => (Source::V2(client), "current read API (v2)"),
    };
    (source, format!("{name} ({note})"))
}

impl Source {
    pub async fn list_traces(&self) -> Result<Vec<Trace>> {
        match self {
            Source::Legacy(c) => c.list_traces_since(&list_window_start(), LIST_MAX).await,
            Source::V2(c) => c.v2_list_traces().await,
            Source::File(f) => Ok(vec![f.trace.clone()]),
        }
    }

    pub async fn trace_detail(&self, id: &str) -> Result<(Trace, Vec<Observation>, Vec<Score>)> {
        match self {
            Source::Legacy(c) => {
                let trace = c.get_trace(id).await?;
                let (observations, scores) =
                    tokio::try_join!(c.get_observations(id), c.get_scores(id))?;
                Ok((trace, observations, scores))
            }
            Source::V2(c) => {
                let (trace_and_obs, scores) = tokio::try_join!(c.v2_trace(id), c.v3_scores(id))?;
                let (trace, observations) = trace_and_obs;
                Ok((trace, observations, scores))
            }
            Source::File(f) if f.trace.id == id => {
                Ok((f.trace.clone(), f.observations.clone(), f.scores.clone()))
            }
            Source::File(_) => Err(Error::NotFound(id.to_string())),
        }
    }
}

#[derive(Deserialize)]
struct TraceFile {
    observations: Vec<Row>,
    #[serde(default)]
    scores: Vec<ScoreRow>,
}

impl FileSource {
    /// The trace, its observations and its scores.
    pub fn parts(&self) -> (Trace, Vec<Observation>, Vec<Score>) {
        (
            self.trace.clone(),
            self.observations.clone(),
            self.scores.clone(),
        )
    }

    /// Read a trace saved from the Langfuse page ("download JSON") or captured
    /// from `/v2/observations`: `{"observations": [...], "scores": [...]}`.
    pub fn load(path: &Path) -> Result<Self> {
        let text = std::fs::read_to_string(path)
            .map_err(|e| Error::File(format!("cannot read {}: {e}", path.display())))?;
        Self::parse(text.trim_start_matches('\u{feff}'))
    }

    pub fn parse(text: &str) -> Result<Self> {
        let file: TraceFile = serde_json::from_str(text)
            .map_err(|e| Error::File(format!("not a trace file: {e}")))?;
        let trace = v2::trace_from_rows(&file.observations, true)
            .ok_or_else(|| Error::File("the file has no observations".into()))?;
        if file.observations.iter().any(|r| r.trace_id != trace.id) {
            return Err(Error::File("the file holds more than one trace".into()));
        }
        let scores = file
            .scores
            .into_iter()
            .filter_map(|s| s.into_score(&trace.id))
            .collect();
        let observations = file
            .observations
            .into_iter()
            .map(Row::into_observation)
            .collect();
        Ok(Self {
            trace,
            observations,
            scores,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use wiremock::matchers::{method, path};
    use wiremock::{Mock, MockServer, ResponseTemplate};

    fn fixture_path(name: &str) -> std::path::PathBuf {
        format!("{}/tests/fixtures/{name}.json", env!("CARGO_MANIFEST_DIR")).into()
    }

    #[test]
    fn versions_parse() {
        assert_eq!(parse_version("4.94.0"), Some((4, 94, 0)));
        assert_eq!(parse_version("v3.150.2"), Some((3, 150, 2)));
        assert_eq!(parse_version("4.59.0-rc.1"), Some((4, 59, 0)));
        assert_eq!(parse_version("3"), Some((3, 0, 0)));
        assert_eq!(parse_version("latest"), None);
    }

    #[test]
    fn version_picks_the_api() {
        assert_eq!(api_for_version(Some("3.150.0")), Api::Legacy);
        assert_eq!(api_for_version(Some("4.58.9")), Api::Legacy);
        assert_eq!(api_for_version(Some("4.59.0")), Api::V2);
        assert_eq!(api_for_version(Some("4.94.0")), Api::V2);
        assert_eq!(api_for_version(Some("5.0.0")), Api::V2);
        assert_eq!(api_for_version(Some("garbage")), Api::V2);
        assert_eq!(api_for_version(None), Api::V2);
    }

    async fn server_with_version(v: &str) -> MockServer {
        let server = MockServer::start().await;
        Mock::given(method("GET"))
            .and(path("/api/public/health"))
            .respond_with(
                ResponseTemplate::new(200)
                    .set_body_json(serde_json::json!({"status": "OK", "version": v})),
            )
            .mount(&server)
            .await;
        server
    }

    #[tokio::test]
    async fn detect_reads_the_server_version() {
        let old = server_with_version("3.150.0").await;
        let (src, note) = detect(Client::with_base_url(old.uri()), ApiChoice::Auto).await;
        assert!(matches!(src, Source::Legacy(_)));
        assert!(note.contains("3.150.0"));

        let new = server_with_version("4.94.0").await;
        let (src, _) = detect(Client::with_base_url(new.uri()), ApiChoice::Auto).await;
        assert!(matches!(src, Source::V2(_)));
    }

    #[tokio::test]
    async fn detect_obeys_the_flag_without_asking_the_server() {
        // no mock mounted: any request would fail the test with a 404
        let server = MockServer::start().await;
        let (src, _) = detect(
            Client::with_base_url(server.uri()),
            ApiChoice::Fixed(Api::Legacy),
        )
        .await;
        assert!(matches!(src, Source::Legacy(_)));
        assert!(server.received_requests().await.unwrap().is_empty());
    }

    #[tokio::test]
    async fn detect_falls_back_to_v2_when_the_version_check_fails() {
        let server = MockServer::start().await; // health answers 404
        let (src, note) = detect(Client::with_base_url(server.uri()), ApiChoice::Auto).await;
        assert!(matches!(src, Source::V2(_)));
        assert!(note.contains("version check failed"));
    }

    #[tokio::test]
    async fn file_source_reads_the_page_download_and_api_captures() {
        for (name, id_prefix, rows) in [
            ("page-download", "3ff82546", 8),
            ("tool_error", "db9902e7", 14),
            ("big", "71ac7e42", 124),
        ] {
            let f = FileSource::load(&fixture_path(name)).unwrap();
            let src = Source::File(Box::new(f));
            let traces = src.list_traces().await.unwrap();
            assert_eq!(traces.len(), 1, "{name}");
            assert!(traces[0].id.starts_with(id_prefix), "{name}");
            let (_, obs, _) = src.trace_detail(&traces[0].id).await.unwrap();
            assert_eq!(obs.len(), rows, "{name}");
            let missing = src.trace_detail("other").await.unwrap_err();
            assert!(matches!(missing, Error::NotFound(_)), "{name}");
        }
    }

    #[tokio::test]
    async fn legacy_list_is_bounded_in_time_and_count() {
        let server = MockServer::start().await;
        let page: Vec<serde_json::Value> = (0..100)
            .map(|i| serde_json::json!({"id": format!("t-{i}"), "timestamp": "2026-12-06T00:00:00Z"}))
            .collect();
        Mock::given(method("GET"))
            .and(path("/api/public/traces"))
            .and(wiremock::matchers::query_param_contains(
                "fromTimestamp",
                "T",
            ))
            .respond_with(
                ResponseTemplate::new(200).set_body_json(serde_json::json!({ "data": page })),
            )
            .mount(&server)
            .await;
        let src = Source::Legacy(Client::with_base_url(server.uri()));
        let traces = src.list_traces().await.unwrap();
        // every page is full, so only the cap stops it
        assert_eq!(traces.len(), LIST_MAX);
        assert_eq!(
            server.received_requests().await.unwrap().len(),
            LIST_MAX / 100
        );
    }

    #[test]
    fn file_source_rejects_bad_files() {
        assert!(FileSource::parse("not json").is_err());
        assert!(FileSource::parse(r#"{"observations": []}"#).is_err());
        let two = r#"{"observations": [
            {"id":"a","traceId":"t1","type":"SPAN","startTime":"2026-12-06T00:00:00Z"},
            {"id":"b","traceId":"t2","type":"SPAN","startTime":"2026-12-06T00:00:01Z"}]}"#;
        let err = FileSource::parse(two).err().unwrap();
        assert!(err.to_string().contains("more than one trace"));
    }
}
