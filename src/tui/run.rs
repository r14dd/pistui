//! The event loop: terminal setup and restore, input, fetches, the clipboard.

use std::io::{IsTerminal, Write};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use anyhow::{bail, Result};
use base64::Engine;
use ratatui::crossterm::event::{self, Event, KeyEventKind};
use ratatui::DefaultTerminal;
use tokio::sync::mpsc::{self, UnboundedSender};

use super::app::{App, Detail, Effect, Msg};
use super::ui;
use crate::cache::TraceCache;
use crate::runview;

/// Terminals commonly cap an OSC 52 sequence near 75 kB.
const OSC52_MAX: usize = 70_000;

pub async fn run(cache: Arc<TraceCache>) -> Result<()> {
    if !std::io::stdin().is_terminal() || !std::io::stdout().is_terminal() {
        bail!("the terminal UI needs a terminal; use `pistui get` or `pistui ls` here");
    }
    let color = std::env::var_os("NO_COLOR").is_none_or(|v| v.is_empty());
    // try_init installs a panic hook that restores the terminal first
    let mut terminal = ratatui::try_init()?;
    let result = event_loop(&mut terminal, cache, color).await;
    ratatui::restore();
    result
}

async fn event_loop(
    terminal: &mut DefaultTerminal,
    cache: Arc<TraceCache>,
    color: bool,
) -> Result<()> {
    let (tx, mut rx) = mpsc::unbounded_channel::<Msg>();
    let stop = Arc::new(AtomicBool::new(false));
    spawn_input(tx.clone(), stop.clone());

    let mut app = App::new(color);
    let start = Instant::now();
    let mut tick = tokio::time::interval(Duration::from_millis(50));
    spawn_list(&cache, &tx);

    let outcome = loop {
        if app.dirty {
            if let Err(e) = terminal.draw(|f| ui::draw(f, &mut app)) {
                break Err(e.into());
            }
            app.dirty = false;
        }
        let msg = tokio::select! {
            Some(m) = rx.recv() => m,
            _ = tick.tick() => Msg::Tick(start.elapsed().as_millis() as u64),
        };
        let mut quit = false;
        for effect in app.update(msg) {
            match effect {
                Effect::Quit => quit = true,
                Effect::LoadList => spawn_list(&cache, &tx),
                Effect::Load(id) => spawn_detail(&cache, &tx, id),
                Effect::Copy(text) => {
                    let status = copy(&text);
                    app.update(Msg::Copied(status));
                }
            }
        }
        if quit {
            break Ok(());
        }
    };
    stop.store(true, Ordering::Relaxed);
    outcome
}

/// Key presses and resizes, read on a thread of their own so the loop never
/// blocks on the terminal.
fn spawn_input(tx: UnboundedSender<Msg>, stop: Arc<AtomicBool>) {
    std::thread::spawn(move || {
        while !stop.load(Ordering::Relaxed) {
            match event::poll(Duration::from_millis(100)) {
                Ok(true) => {
                    let msg = match event::read() {
                        Ok(Event::Key(k)) if k.kind != KeyEventKind::Release => Msg::Key(k),
                        Ok(Event::Resize(..)) => Msg::Resize,
                        Ok(_) => continue,
                        Err(_) => break,
                    };
                    if tx.send(msg).is_err() {
                        break;
                    }
                }
                Ok(false) => {}
                Err(_) => break,
            }
        }
    });
}

fn spawn_list(cache: &Arc<TraceCache>, tx: &UnboundedSender<Msg>) {
    let (cache, tx) = (cache.clone(), tx.clone());
    tokio::spawn(async move {
        let result = match cache.refresh().await {
            Ok(()) => Ok(cache.traces().await),
            Err(e) => Err(e.to_string()),
        };
        let _ = tx.send(Msg::List(result));
    });
}

fn spawn_detail(cache: &Arc<TraceCache>, tx: &UnboundedSender<Msg>, id: String) {
    let (cache, tx) = (cache.clone(), tx.clone());
    tokio::spawn(async move {
        let result = cache
            .trace_detail(&id)
            .await
            .map(|(trace, tree, stats, _scores)| Detail {
                trace,
                stats,
                rv: runview::build(&tree),
            })
            .map_err(|e| e.to_string());
        let _ = tx.send(Msg::Detail(id, Box::new(result)));
    });
}

/// Put `text` on the clipboard and say what happened. A system clipboard tool
/// is tried first because it reports success; OSC 52 is the fallback and is
/// never confirmed by the terminal.
fn copy(text: &str) -> String {
    for (cmd, args) in [
        ("pbcopy", &[][..]),
        ("wl-copy", &[][..]),
        ("xclip", &["-selection", "clipboard"][..]),
        ("xsel", &["--clipboard", "--input"][..]),
    ] {
        let Ok(mut child) = Command::new(cmd)
            .args(args)
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
        else {
            continue;
        };
        let wrote = child
            .stdin
            .take()
            .is_some_and(|mut s| s.write_all(text.as_bytes()).is_ok());
        if wrote && child.wait().is_ok_and(|s| s.success()) {
            return format!("copied {} bytes with {cmd}", text.len());
        }
    }
    if text.len() > OSC52_MAX {
        return "not copied: no clipboard tool found and the text is too large for OSC 52".into();
    }
    let b64 = base64::engine::general_purpose::STANDARD.encode(text);
    let mut out = std::io::stdout();
    let sent = out
        .write_all(format!("\x1b]52;c;{b64}\x07").as_bytes())
        .and_then(|()| out.flush());
    match sent {
        Ok(()) => format!(
            "sent {} bytes as OSC 52; your terminal may ignore it",
            text.len()
        ),
        Err(e) => format!("not copied: {e}"),
    }
}
