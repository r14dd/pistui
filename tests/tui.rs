//! The terminal UI without a terminal: messages in, state and frames out.

use pistui::model::Trace;
use pistui::runview;
use pistui::source::FileSource;
use pistui::tui::app::{App, DEBOUNCE_MS, Detail, Effect, Focus, Msg};
use pistui::tui::ui;
use ratatui::Terminal;
use ratatui::backend::TestBackend;
use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyModifiers};

fn load(name: &str) -> Detail {
    let path = format!("{}/tests/fixtures/{name}.json", env!("CARGO_MANIFEST_DIR"));
    let (trace, obs, scores) = FileSource::load(path.as_ref()).unwrap().parts();
    let (tree, stats) = pistui::parser::build_tree(&obs, &scores);
    Detail {
        trace,
        stats,
        rv: runview::build(&tree),
    }
}

fn key(c: char) -> Msg {
    Msg::Key(KeyEvent::new(KeyCode::Char(c), KeyModifiers::NONE))
}

fn trace(id: &str, session: Option<&str>, ts: &str) -> Trace {
    serde_json::from_value(serde_json::json!({
        "id": id, "name": format!("trace {id}"), "timestamp": ts, "sessionId": session
    }))
    .unwrap()
}

/// An app that has listed `traces` and loaded the first one from `fixture`.
fn app_with(traces: Vec<Trace>, fixture: &str) -> App {
    let mut app = App::new(false);
    let effects = app.update(Msg::List(Ok(traces)));
    let id = match &effects[..] {
        [Effect::Load(id)] => id.clone(),
        other => panic!("expected one load, got {other:?}"),
    };
    let mut d = load(fixture);
    d.trace.id = id.clone();
    app.update(Msg::Detail(id, Box::new(Ok(d))));
    app
}

fn screen(app: &mut App, w: u16, h: u16) -> String {
    let mut term = Terminal::new(TestBackend::new(w, h)).unwrap();
    term.draw(|f| ui::draw(f, app)).unwrap();
    let buf = term.backend().buffer().clone();
    (0..h)
        .map(|y| {
            (0..w)
                .map(|x| buf[(x, y)].symbol().to_string())
                .collect::<String>()
                .trim_end()
                .to_string()
        })
        .collect::<Vec<_>>()
        .join("\n")
}

#[test]
fn first_list_loads_the_first_trace_at_once() {
    let mut app = App::new(false);
    let e = app.update(Msg::List(Ok(vec![trace(
        "a",
        None,
        "2026-12-06T01:00:00Z",
    )])));
    assert_eq!(e, vec![Effect::Load("a".into())]);
}

#[test]
fn moving_through_the_list_waits_before_fetching() {
    let mut app = app_with(
        vec![
            trace("a", None, "2026-12-06T03:00:00Z"),
            trace("b", None, "2026-12-06T02:00:00Z"),
            trace("c", None, "2026-12-06T01:00:00Z"),
        ],
        "tool_error",
    );
    assert!(app.update(Msg::Tick(1000)).is_empty());
    assert!(app.update(key('j')).is_empty());
    assert!(app.update(key('j')).is_empty());
    assert!(
        app.update(Msg::Tick(1000 + DEBOUNCE_MS - 1)).is_empty(),
        "still resting"
    );
    assert_eq!(
        app.update(Msg::Tick(1000 + DEBOUNCE_MS)),
        vec![Effect::Load("c".into())],
        "only the trace the selection rests on is fetched"
    );
}

#[test]
fn a_late_result_for_another_trace_is_dropped() {
    let mut app = app_with(
        vec![
            trace("a", None, "2026-12-06T02:00:00Z"),
            trace("b", None, "2026-12-06T01:00:00Z"),
        ],
        "tool_error",
    );
    app.update(Msg::Key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE)));
    app.update(key('h'));
    app.update(key('j'));
    let shown = app.detail.as_ref().unwrap().trace.id.clone();
    // the result for "a" arrives after the selection moved to "b"
    let mut stale = load("run_fails");
    stale.trace.id = "a".into();
    app.update(Msg::Detail("a".into(), Box::new(Ok(stale))));
    assert_eq!(app.detail.as_ref().unwrap().trace.id, shown);
    assert_eq!(app.selected_trace().unwrap().id, "b");
}

#[test]
fn ctrl_c_quits_like_q() {
    let mut app = App::new(false);
    let ctrl_c = Msg::Key(KeyEvent::new(KeyCode::Char('c'), KeyModifiers::CONTROL));
    assert_eq!(app.update(ctrl_c), vec![Effect::Quit]);
    assert_eq!(app.update(key('q')), vec![Effect::Quit]);
}

#[test]
fn opening_a_trace_lands_on_its_first_error() {
    let app = app_with(vec![trace("a", None, "2026-12-06T01:00:00Z")], "tool_error");
    let step = app.selected_step().unwrap();
    assert_eq!(step.n, Some(4), "the failed refund, not step 1");
}

#[test]
fn e_cycles_through_errors_and_says_when_there_are_none() {
    let mut app = app_with(vec![trace("a", None, "2026-12-06T01:00:00Z")], "tool_error");
    app.update(key('e'));
    assert_eq!(
        app.selected_step().unwrap().n,
        Some(4),
        "one error: stays on it"
    );
    let mut clean = app_with(vec![trace("a", None, "2026-12-06T01:00:00Z")], "big");
    clean.update(key('e'));
    if clean
        .selected_step()
        .is_some_and(|s| s.health == runview::Health::Ok)
    {
        assert_eq!(clean.status.as_deref(), Some("no errors in this trace"));
    }
}

#[test]
fn n_and_p_walk_the_turns_of_a_session_oldest_first() {
    let mut app = app_with(
        vec![
            trace("t3", Some("s"), "2026-12-06T03:00:00Z"),
            trace("t2", Some("s"), "2026-12-06T02:00:00Z"),
            trace("t1", Some("s"), "2026-12-06T01:00:00Z"),
            trace("other", Some("x"), "2026-12-06T04:00:00Z"),
        ],
        "tool_error",
    );
    assert_eq!(app.selected_trace().unwrap().id, "t3");
    assert!(app.update(key('n')).is_empty());
    assert!(app.status.as_deref().unwrap().contains("last turn"));
    assert_eq!(app.update(key('p')), vec![Effect::Load("t2".into())]);
    assert_eq!(app.selected_trace().unwrap().id, "t2");
}

#[test]
fn filter_narrows_the_list_and_esc_clears_it() {
    let mut app = app_with(
        vec![
            trace("aaa", None, "2026-12-06T02:00:00Z"),
            trace("bbb", None, "2026-12-06T01:00:00Z"),
        ],
        "tool_error",
    );
    for c in "/bbb".chars() {
        app.update(key(c));
    }
    assert_eq!(app.visible_traces().len(), 1);
    app.update(Msg::Key(KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE)));
    assert_eq!(app.visible_traces().len(), 2);
}

#[test]
fn copy_asks_for_the_step_or_the_trace_depending_on_focus() {
    let mut app = app_with(vec![trace("a", None, "2026-12-06T01:00:00Z")], "tool_error");
    app.focus = Focus::Steps;
    let Effect::Copy(step) = app.update(key('y')).remove(0) else {
        panic!("expected a copy")
    };
    assert!(step.starts_with("step 4"));
    app.focus = Focus::List;
    let Effect::Copy(run) = app.update(key('y')).remove(0) else {
        panic!("expected a copy")
    };
    assert!(run.starts_with("trace "));
}

#[test]
fn frames_at_both_sizes() {
    for (fixture, id) in [("tool_error", "a"), ("run_fails", "a"), ("big", "a")] {
        for (w, h) in [(80, 24), (120, 40)] {
            let mut app = app_with(vec![trace(id, None, "2026-12-06T01:00:00Z")], fixture);
            app.focus = Focus::Steps;
            insta::assert_snapshot!(format!("{fixture}_{w}x{h}"), screen(&mut app, w, h));
        }
    }
}

#[test]
fn a_tiny_terminal_gets_a_message_not_a_panic() {
    let mut app = App::new(false);
    assert!(screen(&mut app, 20, 4).contains("too small"));
}

#[test]
fn tree_view_and_help_draw() {
    let mut app = app_with(vec![trace("a", None, "2026-12-06T01:00:00Z")], "tool_error");
    app.update(key('t'));
    assert!(screen(&mut app, 120, 40).contains("tree"));
    app.update(key('?'));
    assert!(screen(&mut app, 120, 40).contains("quit"));
}

#[test]
fn reload_keeps_the_selected_trace() {
    let list = || {
        vec![
            trace("a", None, "2026-12-06T04:00:00Z"),
            trace("b", None, "2026-12-06T03:00:00Z"),
            trace("c", None, "2026-12-06T02:00:00Z"),
        ]
    };
    let mut app = app_with(list(), "tool_error");
    app.update(key('j'));
    app.update(Msg::Tick(DEBOUNCE_MS * 2));
    assert_eq!(app.selected_trace().unwrap().id, "b");
    // a new trace arrives at the top; the cursor stays on b
    let mut fresh = list();
    fresh.insert(0, trace("z", None, "2026-12-06T05:00:00Z"));
    app.update(Msg::List(Ok(fresh)));
    assert_eq!(app.selected_trace().unwrap().id, "b");
}

#[test]
fn reload_refetches_the_open_trace_and_keeps_the_step() {
    let mut app = app_with(vec![trace("a", None, "2026-12-06T04:00:00Z")], "tool_error");
    app.update(key('l'));
    app.update(key('j'));
    let step = app.selected_step().unwrap().n;
    let e = app.update(Msg::List(Ok(vec![trace(
        "a",
        None,
        "2026-12-06T04:00:00Z",
    )])));
    assert_eq!(e, vec![Effect::Load("a".into())]);
    let mut d = load("tool_error");
    d.trace.id = "a".into();
    app.update(Msg::Detail("a".into(), Box::new(Ok(d))));
    assert_eq!(app.selected_step().unwrap().n, step);
}

#[test]
fn b_shows_timing_bars_on_the_step_rows() {
    let mut app = app_with(vec![trace("a", None, "2026-12-06T04:00:00Z")], "tool_error");
    assert!(!screen(&mut app, 120, 30).contains('█'));
    app.update(key('b'));
    assert!(screen(&mut app, 120, 30).contains('█'));
    app.update(key('b'));
    assert!(!screen(&mut app, 120, 30).contains('█'));
}
