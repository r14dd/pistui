//! The synthetic case corpus: one trace per situation (examples/agents/gen_cases.py),
//! each run through every `get` view and held to the rules in run_cases.py.
//! Needs python3; skipped with a message when it is missing.

use std::process::Command;

#[test]
fn every_synthetic_case_holds() {
    let root = env!("CARGO_MANIFEST_DIR");
    if Command::new("python3").arg("--version").output().is_err() {
        // a silent skip would let CI go green with the whole corpus unrun
        assert!(
            std::env::var_os("CI").is_none(),
            "python3 is required in CI to run the case corpus"
        );
        eprintln!("python3 not found: skipping the case corpus");
        return;
    }
    let dir = std::env::temp_dir().join(format!("pistui-cases-{}", std::process::id()));
    let made = Command::new("python3")
        .arg(format!("{root}/examples/agents/gen_cases.py"))
        .arg(&dir)
        .output()
        .unwrap();
    if !made.status.success() {
        std::fs::remove_dir_all(&dir).ok();
        panic!("{}", String::from_utf8_lossy(&made.stderr));
    }
    let ran = Command::new("python3")
        .arg(format!("{root}/examples/agents/run_cases.py"))
        .arg(env!("CARGO_BIN_EXE_pistui"))
        .arg(&dir)
        .output()
        .unwrap();
    std::fs::remove_dir_all(&dir).ok();
    assert!(
        ran.status.success(),
        "{}{}",
        String::from_utf8_lossy(&ran.stdout),
        String::from_utf8_lossy(&ran.stderr)
    );
}
