//! The command line as a user runs it, against the saved traces in tests/fixtures.

use std::process::{Command, Output};

fn fixture(name: &str) -> String {
    format!("{}/tests/fixtures/{name}", env!("CARGO_MANIFEST_DIR"))
}

fn pistui(args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_pistui"))
        .args(args)
        .env_remove("LANGFUSE_HOST")
        .env_remove("LANGFUSE_BASE_URL")
        .env_remove("LANGFUSE_PUBLIC_KEY")
        .env_remove("LANGFUSE_SECRET_KEY")
        .output()
        .unwrap()
}

fn stdout(o: &Output) -> String {
    String::from_utf8(o.stdout.clone()).unwrap()
}

#[test]
fn get_prints_the_reviewed_run() {
    let file = fixture("tool_error.json");
    let out = pistui(&["get", "--file", &file]);
    assert!(out.status.success());
    assert_eq!(
        stdout(&out),
        std::fs::read_to_string(fixture("tool_error.get.txt")).unwrap()
    );
}

#[test]
fn get_step_prints_one_step_in_full() {
    let file = fixture("tool_error.json");
    let out = pistui(&["get", "--file", &file, "--step", "4"]);
    assert!(out.status.success());
    let text = stdout(&out);
    assert!(text.contains("ERROR 403 Forbidden"));
    assert!(text.contains("\"amount\": 129.0"));
}

#[test]
fn get_step_out_of_range_is_a_usage_error() {
    let file = fixture("tool_error.json");
    let out = pistui(&["get", "--file", &file, "--step", "99"]);
    assert_eq!(out.status.code(), Some(2));
    assert!(String::from_utf8_lossy(&out.stderr).contains("no step 99"));
}

#[test]
fn get_json_is_valid_and_lists_the_shown_steps() {
    let file = fixture("tool_error.json");
    let out = pistui(&["get", "--file", &file, "--json"]);
    let v: serde_json::Value = serde_json::from_str(&stdout(&out)).unwrap();
    assert_eq!(v["steps"].as_array().unwrap().len(), 5);
    assert_eq!(v["hiddenSteps"], 9);
    assert_eq!(v["trace"]["errors"], 1);
    assert!(
        v["steps"][3]["input"].is_null(),
        "payloads only with --full"
    );
    let full = pistui(&["get", "--file", &file, "--json", "--full"]);
    let v: serde_json::Value = serde_json::from_str(&stdout(&full)).unwrap();
    assert_eq!(v["steps"][3]["input"]["amount"], 129.0);
}

#[test]
fn get_without_credentials_exits_3_and_says_what_to_set() {
    let out = pistui(&["get", "some-trace"]);
    assert_eq!(out.status.code(), Some(3));
    assert!(String::from_utf8_lossy(&out.stderr).contains("LANGFUSE_PUBLIC_KEY"));
    assert!(out.stdout.is_empty(), "stdout is data only");
}

#[test]
fn get_without_a_trace_id_says_how_to_find_one() {
    let out = pistui(&[
        "get",
        "--host",
        "http://127.0.0.1:1",
        "--public-key",
        "a",
        "--secret-key",
        "b",
    ]);
    assert_eq!(out.status.code(), Some(2));
    assert!(String::from_utf8_lossy(&out.stderr).contains("pistui ls"));
}

#[test]
fn ls_lists_the_trace_in_a_file() {
    let file = fixture("run_fails.json");
    let out = pistui(&["ls", "--file", &file]);
    let text = stdout(&out);
    assert!(
        text.starts_with("3ff82546851cb9c1ce06e610d40b0cd6"),
        "{text}"
    );
    assert!(text.contains("FAILED"));
    let none = pistui(&["ls", "--file", &file, "--name", "nothing-like-this"]);
    assert_eq!(stdout(&none), "no traces match\n");
}

#[test]
fn step_with_json_is_refused_not_ignored() {
    let file = fixture("tool_error.json");
    let out = pistui(&["get", "--file", &file, "--step", "4", "--json"]);
    assert_eq!(out.status.code(), Some(2));
}

#[test]
fn a_bad_age_is_an_error_not_a_panic() {
    let file = fixture("tool_error.json");
    for age in ["5д", "x", ""] {
        let out = pistui(&["ls", "--file", &file, "--since", age]);
        assert_eq!(out.status.code(), Some(2), "{age:?}");
        assert!(String::from_utf8_lossy(&out.stderr).contains("cannot read"));
    }
}

#[test]
fn a_closed_pipe_ends_quietly() {
    use std::process::Stdio;
    let file = fixture("big.json");
    let mut child = Command::new(env!("CARGO_BIN_EXE_pistui"))
        .args(["get", "--file", &file, "--tree", "--full"])
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    drop(child.stdout.take());
    let out = child.wait_with_output().unwrap();
    assert!(!String::from_utf8_lossy(&out.stderr).contains("panicked"));
}

/// tool_error.json with an escape sequence and a newline planted in the places a user controls.
fn hostile_fixture() -> std::path::PathBuf {
    let text = std::fs::read_to_string(fixture("tool_error.json")).unwrap();
    let evil = "\\u001b]0;pwned\\u0007\\nforged row";
    let text = text
        .replace("lookup_order", &format!("lookup_order{evil}"))
        .replace("support-agent", &format!("support-agent{evil}"))
        .replace("A-1002", &format!("A-1002{evil}"))
        .replace("tool_error-", &format!("{evil}tool_error-"));
    let path = std::env::temp_dir().join(format!("pistui-hostile-{}.json", std::process::id()));
    std::fs::write(&path, text).unwrap();
    path
}

#[test]
fn nothing_a_trace_holds_reaches_the_terminal_as_a_control_sequence() {
    let path = hostile_fixture();
    let file = path.to_str().unwrap();
    for args in [
        vec!["get", "--file", file],
        vec!["get", "--file", file, "--full"],
        vec!["get", "--file", file, "--tree"],
        vec!["get", "--file", file, "--step", "2"],
        vec!["ls", "--file", file],
    ] {
        let out = pistui(&args);
        let text = stdout(&out);
        assert!(!text.is_empty(), "{args:?}");
        assert!(
            !text.contains('\u{1b}') && !text.contains('\u{7}'),
            "{args:?}"
        );
    }
    // a name with a newline cannot forge a second row in `ls`
    let ls = stdout(&pistui(&["ls", "--file", file]));
    assert_eq!(ls.lines().count(), 1, "{ls}");
    std::fs::remove_file(path).ok();
}

#[test]
fn default_output_is_a_small_fraction_of_the_raw_rows() {
    for name in ["tool_error", "run_fails", "big"] {
        let file = fixture(&format!("{name}.json"));
        let raw = std::fs::metadata(&file).unwrap().len() as usize;
        let shown = stdout(&pistui(&["get", "--file", &file])).len();
        eprintln!(
            "{name}: raw {raw} B, get {shown} B, 1/{}",
            raw / shown.max(1)
        );
        assert!(shown * 20 <= raw, "{name}: {shown} of {raw}");
    }
}

#[test]
fn get_json_errors_keeps_only_the_failure_and_its_ancestors() {
    let file = fixture("tool_error.json");
    let all = pistui(&["get", "--file", &file, "--json"]);
    let all: serde_json::Value = serde_json::from_str(&stdout(&all)).unwrap();
    let out = pistui(&["get", "--file", &file, "--json", "--errors"]);
    let v: serde_json::Value = serde_json::from_str(&stdout(&out)).unwrap();
    let steps = v["steps"].as_array().unwrap();
    assert!(!steps.is_empty() && steps.len() < all["steps"].as_array().unwrap().len());
    assert!(steps.iter().any(|s| s["health"] == "failed"));
}

fn trace_file(name: &str, rows: usize) -> String {
    let mut obs = vec![
        serde_json::json!({"id":"r","traceId":"t","type":"SPAN","name":"root",
        "startTime":"2026-12-06T00:00:00Z","endTime":"2026-12-06T00:00:01Z"}),
    ];
    for i in 1..rows {
        obs.push(
            serde_json::json!({"id":format!("o{i}"),"traceId":"t","type":"TOOL","name":"t",
            "startTime":"2026-12-06T00:00:00Z","endTime":"2026-12-06T00:00:01Z",
            "parentObservationId":"r","input":"{}","output":"{}"}),
        );
    }
    let doc = serde_json::json!({"trace":{"id":"t","name":"x","timestamp":"2026-12-06T00:00:00Z"},"observations":obs});
    let dir = std::env::temp_dir().join(format!("pistui-cut-{}-{name}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let p = dir.join("t.json");
    std::fs::write(&p, doc.to_string()).unwrap();
    p.to_string_lossy().into_owned()
}

#[test]
fn get_says_cut_only_above_the_row_limit() {
    let exact = trace_file("exact", 5000);
    let over = trace_file("over", 5001);
    let out = stdout(&pistui(&["get", "--file", &exact, "--budget", "20"]));
    assert!(!out.contains("CUT"), "exactly the limit is not a cut");
    let out = stdout(&pistui(&["get", "--file", &over, "--budget", "20"]));
    assert!(
        out.contains("CUT: 1 observation from the middle of the run is left out"),
        "{}",
        &out[out.len().saturating_sub(300)..]
    );
    let json = stdout(&pistui(&["get", "--file", &over, "--json"]));
    let v: serde_json::Value = serde_json::from_str(&json).unwrap();
    assert_eq!(v["truncated"], true);
    assert_eq!(v["omitted"], 1);
}

#[test]
fn langfuse_base_url_works_as_the_host() {
    let out = Command::new(env!("CARGO_BIN_EXE_pistui"))
        .args(["get", "some-trace"])
        .env_remove("LANGFUSE_HOST")
        .env("LANGFUSE_BASE_URL", "http://127.0.0.1:1")
        .env("LANGFUSE_PUBLIC_KEY", "pk-lf-test")
        .env("LANGFUSE_SECRET_KEY", "sk-lf-test")
        .output()
        .unwrap();
    // credentials were found (not exit 3); nothing listens there (network, 4)
    assert_eq!(
        out.status.code(),
        Some(4),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
}

#[test]
fn help_never_prints_credentials_from_the_environment() {
    for args in [
        &["get", "--help"][..],
        &["ls", "--help"],
        &["--help"],
        &["web", "--help"],
    ] {
        let out = Command::new(env!("CARGO_BIN_EXE_pistui"))
            .args(args)
            .env("LANGFUSE_HOST", "http://example.invalid")
            .env("LANGFUSE_PUBLIC_KEY", "pk-lf-SENTINEL-public")
            .env("LANGFUSE_SECRET_KEY", "sk-lf-SENTINEL-secret")
            .output()
            .unwrap();
        let text = String::from_utf8_lossy(&out.stdout);
        assert!(!text.contains("SENTINEL"), "{args:?} leaked a key:\n{text}");
    }
}

/// Start `pistui web` on a file with `env` set; return what it said on stderr.
fn web_stderr(env: &[(&str, &str)]) -> String {
    use std::io::Read;
    use std::process::Stdio;
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_pistui"));
    cmd.args(["web", "--no-open", "--file", &fixture("tool_error.json")])
        .env_remove("LLM_API_KEY")
        .env_remove("OPENAI_API_KEY")
        .stderr(Stdio::piped())
        .stdout(Stdio::null());
    for (k, v) in env {
        cmd.env(k, v);
    }
    let mut child = cmd.spawn().unwrap();
    std::thread::sleep(std::time::Duration::from_millis(1500));
    child.kill().unwrap();
    let mut text = String::new();
    child
        .stderr
        .take()
        .unwrap()
        .read_to_string(&mut text)
        .unwrap();
    child.wait().unwrap();
    text
}

#[test]
fn explain_is_off_for_a_key_set_for_other_tools() {
    let off = web_stderr(&[("OPENAI_API_KEY", "sk-not-for-pistui")]);
    assert!(!off.contains("explain enabled"), "{off}");
    let on = web_stderr(&[("LLM_API_KEY", "sk-for-pistui")]);
    assert!(on.contains("explain enabled"), "{on}");
}

#[test]
fn monster_get_snapshot() {
    let out = pistui(&["get", "--file", &fixture("monster.json")]);
    assert!(out.status.success());
    insta::assert_snapshot!("monster_get", stdout(&out));
}
