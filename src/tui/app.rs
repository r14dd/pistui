//! Terminal UI state and its update function. No drawing and no I/O here: a
//! message goes in, the state changes, and a list of effects comes out for the
//! event loop to carry out. That keeps every behaviour testable.

use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use ratatui::widgets::ListState;

use crate::model::{Trace, TraceStats};
use crate::runview::{self, Health, RenderOpts, RunView, Step};

/// How long the selection must rest on a trace before its detail is fetched,
/// so scrolling through the list does not fire a request per row.
pub const DEBOUNCE_MS: u64 = 180;
const SCROLL_STEP: u16 = 8;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Focus {
    List,
    Steps,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum View {
    Run,
    Tree,
}

pub struct Detail {
    pub trace: Trace,
    pub stats: TraceStats,
    pub rv: RunView,
}

pub enum Msg {
    Key(KeyEvent),
    Resize,
    /// Milliseconds since the UI started.
    Tick(u64),
    List(Result<Vec<Trace>, String>),
    /// The id says which trace the result is for.
    Detail(String, Box<Result<Detail, String>>),
    /// What happened to a copy.
    Copied(String),
}

#[derive(Debug, PartialEq, Eq)]
pub enum Effect {
    Quit,
    LoadList,
    Load(String),
    Copy(String),
}

pub struct App {
    pub traces: Vec<Trace>,
    pub filter: String,
    pub filtering: bool,
    pub list_state: ListState,
    pub steps_state: ListState,
    pub focus: Focus,
    pub view: View,
    pub detail: Option<Detail>,
    pub loading: Option<String>,
    pub pending: Option<(String, u64)>,
    pub now: u64,
    pub scroll: u16,
    pub status: Option<String>,
    pub error: Option<String>,
    pub help: bool,
    /// Timing bars on the step rows (`b`).
    pub bars: bool,
    pub dirty: bool,
    pub color: bool,
}

impl App {
    pub fn new(color: bool) -> Self {
        Self {
            traces: Vec::new(),
            filter: String::new(),
            filtering: false,
            list_state: ListState::default(),
            steps_state: ListState::default(),
            focus: Focus::List,
            view: View::Run,
            detail: None,
            loading: None,
            pending: None,
            now: 0,
            scroll: 0,
            status: None,
            error: None,
            help: false,
            bars: false,
            dirty: true,
            color,
        }
    }

    // --- what is on screen ---

    pub fn visible_traces(&self) -> Vec<&Trace> {
        let q = self.filter.to_lowercase();
        self.traces
            .iter()
            .filter(|t| {
                q.is_empty()
                    || [
                        Some(t.id.as_str()),
                        t.name.as_deref(),
                        t.session_id.as_deref(),
                        t.user_id.as_deref(),
                    ]
                    .into_iter()
                    .flatten()
                    .chain(t.tags.iter().map(String::as_str))
                    .any(|f| f.to_lowercase().contains(&q))
            })
            .collect()
    }

    pub fn selected_trace(&self) -> Option<&Trace> {
        let i = self.list_state.selected()?;
        self.visible_traces().get(i).copied()
    }

    pub fn displayed_steps(&self) -> Vec<&Step> {
        match (&self.detail, self.view) {
            (Some(d), View::Run) => d.rv.visible().collect(),
            (Some(d), View::Tree) => d.rv.steps.iter().collect(),
            (None, _) => Vec::new(),
        }
    }

    pub fn selected_step(&self) -> Option<&Step> {
        let i = self.steps_state.selected()?;
        self.displayed_steps().get(i).copied()
    }

    fn detail_is_for_selection(&self) -> bool {
        match (&self.detail, self.selected_trace()) {
            (Some(d), Some(t)) => d.trace.id == t.id,
            _ => false,
        }
    }

    // --- update ---

    pub fn update(&mut self, msg: Msg) -> Vec<Effect> {
        match msg {
            Msg::Tick(now) => {
                self.now = now;
                match self.pending.clone() {
                    Some((id, since)) if now.saturating_sub(since) >= DEBOUNCE_MS => {
                        self.pending = None;
                        self.start_load(id)
                    }
                    _ => Vec::new(),
                }
            }
            Msg::List(Ok(traces)) => {
                self.dirty = true;
                self.error = None;
                let keep = self.selected_trace().map(|t| t.id.clone());
                self.traces = traces;
                let visible = self.visible_traces();
                // a reload keeps the trace you were on, if it is still listed
                let kept = keep.and_then(|id| visible.iter().position(|t| t.id == id));
                let at = kept.or(if visible.is_empty() { None } else { Some(0) });
                self.list_state.select(at);
                // the cache was cleared: fetch the open trace again, it may have grown
                if kept.is_some() && self.detail_is_for_selection() {
                    let id = self
                        .selected_trace()
                        .map(|t| t.id.clone())
                        .unwrap_or_default();
                    self.loading = Some(id.clone());
                    return vec![Effect::Load(id)];
                }
                self.after_selection_change(true)
            }
            Msg::List(Err(e)) => {
                self.dirty = true;
                self.error = Some(format!("could not load traces: {e}"));
                Vec::new()
            }
            Msg::Detail(id, result) => {
                self.dirty = true;
                if self.loading.as_deref() == Some(id.as_str()) {
                    self.loading = None;
                }
                // a result for a trace that is no longer selected is dropped
                if self.selected_trace().map(|t| t.id.as_str()) != Some(id.as_str()) {
                    return Vec::new();
                }
                let same = self.detail.as_ref().is_some_and(|d| d.trace.id == id);
                match *result {
                    Ok(detail) => {
                        self.error = None;
                        self.detail = Some(detail);
                        if same {
                            // a refresh of the open trace keeps your place
                            let len = self.displayed_steps().len();
                            let at = self.steps_state.selected().filter(|_| len > 0);
                            self.steps_state.select(at.map(|i| i.min(len - 1)));
                        } else {
                            self.scroll = 0;
                            self.select_first_step();
                        }
                    }
                    Err(e) => {
                        self.detail = None;
                        self.steps_state.select(None);
                        self.error = Some(format!("could not load trace: {e}"));
                    }
                }
                Vec::new()
            }
            Msg::Resize => {
                self.dirty = true;
                Vec::new()
            }
            Msg::Copied(text) => {
                self.dirty = true;
                self.status = Some(text);
                Vec::new()
            }
            Msg::Key(key) => {
                self.dirty = true;
                self.status = None;
                self.on_key(key)
            }
        }
    }

    fn start_load(&mut self, id: String) -> Vec<Effect> {
        if self.detail.as_ref().map(|d| d.trace.id.as_str()) == Some(id.as_str())
            || self.loading.as_deref() == Some(id.as_str())
        {
            return Vec::new();
        }
        self.dirty = true;
        self.loading = Some(id.clone());
        vec![Effect::Load(id)]
    }

    /// The list selection moved (or the list changed). Queue a fetch after a
    /// pause, or at once when `now` is true.
    fn after_selection_change(&mut self, now: bool) -> Vec<Effect> {
        let Some(id) = self.selected_trace().map(|t| t.id.clone()) else {
            self.detail = None;
            self.pending = None;
            return Vec::new();
        };
        if self.detail_is_for_selection() {
            self.pending = None;
            return Vec::new();
        }
        if now {
            self.pending = None;
            self.start_load(id)
        } else {
            self.pending = Some((id, self.now));
            Vec::new()
        }
    }

    fn select_first_step(&mut self) {
        let steps = self.displayed_steps();
        let first_error = steps
            .iter()
            .position(|s| matches!(s.health, Health::Failed | Health::Warn | Health::Retried));
        let pick = first_error.or(if steps.is_empty() { None } else { Some(0) });
        self.steps_state.select(pick);
        *self.steps_state.offset_mut() = 0;
    }

    fn on_key(&mut self, key: KeyEvent) -> Vec<Effect> {
        let ctrl = key.modifiers.contains(KeyModifiers::CONTROL);
        // Raw mode delivers Ctrl-C as a key, not a signal.
        if ctrl && key.code == KeyCode::Char('c') {
            return vec![Effect::Quit];
        }
        if self.help {
            self.help = false;
            return Vec::new();
        }
        if self.filtering {
            return self.on_filter_key(key);
        }
        match key.code {
            KeyCode::Char('q') => return vec![Effect::Quit],
            KeyCode::Char('?') => self.help = true,
            KeyCode::Char('/') => {
                self.filtering = true;
                self.focus = Focus::List;
            }
            KeyCode::Tab | KeyCode::Char('l') | KeyCode::Right => self.focus = Focus::Steps,
            KeyCode::BackTab | KeyCode::Char('h') | KeyCode::Left => self.focus = Focus::List,
            KeyCode::Char('j') | KeyCode::Down => return self.move_selection(1),
            KeyCode::Char('k') | KeyCode::Up => return self.move_selection(-1),
            KeyCode::Char('g') | KeyCode::Home => return self.move_to(0),
            KeyCode::Char('G') | KeyCode::End => return self.move_to(usize::MAX),
            KeyCode::Enter => return self.open(),
            KeyCode::Char('t') => {
                self.view = if self.view == View::Run {
                    View::Tree
                } else {
                    View::Run
                };
                self.scroll = 0;
                self.select_first_step();
            }
            KeyCode::Char('b') => self.bars = !self.bars,
            KeyCode::Char('e') => self.jump_to_error(true),
            KeyCode::Char('E') => self.jump_to_error(false),
            KeyCode::Char('n') => return self.turn(1),
            KeyCode::Char('p') => return self.turn(-1),
            KeyCode::Char('d') | KeyCode::PageDown => {
                self.scroll = self.scroll.saturating_add(SCROLL_STEP)
            }
            KeyCode::Char('u') | KeyCode::PageUp => {
                self.scroll = self.scroll.saturating_sub(SCROLL_STEP)
            }
            KeyCode::Char('y') => return self.copy(),
            KeyCode::Char('r') => return vec![Effect::LoadList],
            _ => {}
        }
        Vec::new()
    }

    fn on_filter_key(&mut self, key: KeyEvent) -> Vec<Effect> {
        match key.code {
            KeyCode::Esc => {
                self.filtering = false;
                self.filter.clear();
            }
            KeyCode::Enter => self.filtering = false,
            KeyCode::Backspace => {
                self.filter.pop();
            }
            KeyCode::Char(c) => self.filter.push(c),
            _ => return Vec::new(),
        }
        self.list_state.select(if self.visible_traces().is_empty() {
            None
        } else {
            Some(0)
        });
        self.after_selection_change(false)
    }

    fn move_selection(&mut self, delta: isize) -> Vec<Effect> {
        let (len, current) = match self.focus {
            Focus::List => (self.visible_traces().len(), self.list_state.selected()),
            Focus::Steps => (self.displayed_steps().len(), self.steps_state.selected()),
        };
        if len == 0 {
            return Vec::new();
        }
        let next = current
            .unwrap_or(0)
            .saturating_add_signed(delta)
            .min(len - 1);
        self.move_to(next)
    }

    fn move_to(&mut self, index: usize) -> Vec<Effect> {
        match self.focus {
            Focus::List => {
                let len = self.visible_traces().len();
                if len == 0 {
                    return Vec::new();
                }
                self.list_state.select(Some(index.min(len - 1)));
                self.after_selection_change(false)
            }
            Focus::Steps => {
                let len = self.displayed_steps().len();
                if len > 0 {
                    self.steps_state.select(Some(index.min(len - 1)));
                    self.scroll = 0;
                }
                Vec::new()
            }
        }
    }

    fn open(&mut self) -> Vec<Effect> {
        if self.focus == Focus::Steps {
            return Vec::new();
        }
        self.focus = Focus::Steps;
        self.after_selection_change(true)
    }

    fn jump_to_error(&mut self, forward: bool) {
        let steps = self.displayed_steps();
        let n = steps.len();
        if n == 0 {
            return;
        }
        let from = self.steps_state.selected().unwrap_or(0);
        let hit = (1..=n)
            .map(|k| {
                if forward {
                    (from + k) % n
                } else {
                    (from + n - k % n) % n
                }
            })
            .find(|&i| {
                matches!(
                    steps[i].health,
                    Health::Failed | Health::Warn | Health::Retried
                )
            });
        match hit {
            Some(i) => {
                self.steps_state.select(Some(i));
                self.focus = Focus::Steps;
                self.scroll = 0;
            }
            None => self.status = Some("no errors in this trace".into()),
        }
    }

    /// Previous or next trace of the same session, oldest first.
    fn turn(&mut self, delta: isize) -> Vec<Effect> {
        let Some(current) = self.selected_trace().cloned() else {
            return Vec::new();
        };
        let Some(session) = current.session_id.clone() else {
            self.status = Some("this trace has no session".into());
            return Vec::new();
        };
        let mut turns: Vec<&Trace> = self
            .traces
            .iter()
            .filter(|t| t.session_id.as_deref() == Some(session.as_str()))
            .collect();
        turns.sort_by(|a, b| a.timestamp.cmp(&b.timestamp));
        let pos = turns.iter().position(|t| t.id == current.id).unwrap_or(0);
        let Some(target) = pos.checked_add_signed(delta).and_then(|i| turns.get(i)) else {
            self.status = Some(format!(
                "{} of the session ({} turn{})",
                if delta > 0 { "last turn" } else { "first turn" },
                turns.len(),
                if turns.len() == 1 { "" } else { "s" }
            ));
            return Vec::new();
        };
        let id = target.id.clone();
        // a filter that hides the turn gives way to it
        if !self.visible_traces().iter().any(|t| t.id == id) {
            self.filter.clear();
        }
        let idx = self.visible_traces().iter().position(|t| t.id == id);
        self.list_state.select(idx);
        self.after_selection_change(true)
    }

    fn copy(&mut self) -> Vec<Effect> {
        let Some(d) = &self.detail else {
            self.status = Some("nothing to copy yet".into());
            return Vec::new();
        };
        let text = match (self.focus, self.selected_step()) {
            (Focus::Steps, Some(step)) => runview::render_step(step),
            _ => runview::render_text(&d.trace, &d.stats, &d.rv, &RenderOpts::default()),
        };
        vec![Effect::Copy(text)]
    }
}
