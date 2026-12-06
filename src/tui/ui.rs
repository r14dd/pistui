//! Drawing. Reads the state, writes to a frame, changes nothing but the
//! scroll positions ratatui keeps for its lists.

use ratatui::Frame;
use ratatui::layout::{Constraint, Layout, Rect};
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span, Text};
use ratatui::widgets::{Block, BorderType, Clear, List, ListItem, ListState, Paragraph, Wrap};

use super::app::{App, Focus, View};
use crate::runview::{self, Health, Step, StepKind};

const MIN_WIDTH: u16 = 50;
const MIN_HEIGHT: u16 = 8;
/// Width at which all three panes fit side by side.
const WIDE: u16 = 110;
/// Most characters of a payload drawn in the detail pane.
const DETAIL_MAX: usize = 20_000;

pub fn draw(f: &mut Frame, app: &mut App) {
    let area = f.area();
    if area.width < MIN_WIDTH || area.height < MIN_HEIGHT {
        f.render_widget(
            Paragraph::new(format!(
                "terminal too small (need {MIN_WIDTH}x{MIN_HEIGHT})"
            )),
            area,
        );
        return;
    }
    let [main, bar] = Layout::vertical([Constraint::Min(3), Constraint::Length(1)]).areas(area);

    // wide terminals give the trace list room for its names
    let list_w = (main.width / 5).clamp(32, 48);
    if main.width >= WIDE {
        let [list, steps, detail] = Layout::horizontal([
            Constraint::Length(list_w),
            Constraint::Percentage(40),
            Constraint::Fill(1),
        ])
        .areas(main);
        draw_list(f, list, app);
        draw_steps(f, steps, app);
        draw_detail(f, detail, app);
    } else if app.focus == Focus::List {
        let [list, steps] =
            Layout::horizontal([Constraint::Length(list_w), Constraint::Fill(1)]).areas(main);
        draw_list(f, list, app);
        draw_steps(f, steps, app);
    } else {
        let [steps, detail] =
            Layout::horizontal([Constraint::Percentage(50), Constraint::Fill(1)]).areas(main);
        draw_steps(f, steps, app);
        draw_detail(f, detail, app);
    }
    draw_bar(f, bar, app);
    if app.help {
        draw_help(f, main);
    }
}

fn pane<'a>(app: &App, title: Line<'a>, focus: Focus) -> Block<'a> {
    let focused = app.focus == focus;
    Block::bordered()
        .border_type(if focused {
            BorderType::Thick
        } else {
            BorderType::Plain
        })
        .title(title)
}

fn kind_style(app: &App, kind: StepKind) -> Style {
    if !app.color {
        return match kind {
            StepKind::Wrapper => Style::new().add_modifier(Modifier::DIM),
            _ => Style::new(),
        };
    }
    match kind {
        StepKind::Model => Style::new().fg(Color::Green),
        StepKind::Tool => Style::new().fg(Color::Cyan),
        StepKind::Fetch | StepKind::Embed | StepKind::Check => Style::new().fg(Color::Magenta),
        StepKind::Wrapper => Style::new().add_modifier(Modifier::DIM),
        StepKind::Event | StepKind::Step => Style::new(),
    }
}

fn health_style(app: &App, health: Health) -> Style {
    match (health, app.color) {
        (Health::Ok, _) => Style::new(),
        (Health::Failed, true) => Style::new().fg(Color::Red).add_modifier(Modifier::BOLD),
        (Health::Failed, false) => Style::new().add_modifier(Modifier::BOLD | Modifier::UNDERLINED),
        (Health::Propagated, true) => Style::new().fg(Color::Red).add_modifier(Modifier::DIM),
        (Health::Propagated, false) => Style::new().add_modifier(Modifier::DIM),
        (Health::Warn | Health::Retried, true) => Style::new().fg(Color::Yellow),
        (Health::Warn | Health::Retried, false) => Style::new().add_modifier(Modifier::UNDERLINED),
    }
}

fn dim() -> Style {
    Style::new().add_modifier(Modifier::DIM)
}

fn short_time(ts: &str) -> String {
    // 2026-12-06T07:22:10.693Z -> 12-06 07:22:10
    let date = ts.get(5..10).unwrap_or("");
    let time = ts.get(11..19).unwrap_or("");
    format!("{date} {time}")
}

fn draw_list(f: &mut Frame, area: Rect, app: &mut App) {
    let traces = app.visible_traces();
    let items: Vec<ListItem> = traces
        .iter()
        .map(|t| {
            let mut spans = vec![
                Span::styled(short_time(&t.timestamp), dim()),
                Span::raw(" "),
                Span::raw(runview::clean_line(
                    t.name.as_deref().unwrap_or("(unnamed)"),
                )),
            ];
            if crate::model::level_is_error(t.level.as_deref()) {
                spans.push(Span::styled(" !", health_style(app, Health::Failed)));
            }
            ListItem::new(clip_line(
                Line::from(spans),
                area.width.saturating_sub(2) as usize,
            ))
        })
        .collect();
    let title = if app.filter.is_empty() {
        format!(" traces ({}) ", traces.len())
    } else {
        format!(" traces ({} of {}) ", traces.len(), app.traces.len())
    };
    let block = pane(app, Line::from(title), Focus::List);
    let list = List::new(items)
        .block(block)
        .highlight_style(Style::new().add_modifier(Modifier::REVERSED));
    f.render_stateful_widget(list, area, &mut app.list_state);
}

/// Cut a line to `width` columns and end it with `…` when something was dropped.
fn clip_line(line: Line<'static>, width: usize) -> Line<'static> {
    let total: usize = line.spans.iter().map(|s| s.content.chars().count()).sum();
    if total <= width || width == 0 {
        return line;
    }
    let mut left = width - 1;
    let mut spans = Vec::new();
    for s in line.spans {
        if left == 0 {
            break;
        }
        let n = s.content.chars().count();
        if n <= left {
            left -= n;
            spans.push(s);
        } else {
            let part: String = s.content.chars().take(left).collect();
            spans.push(Span::styled(part, s.style));
            left = 0;
        }
    }
    spans.push(Span::raw("…"));
    Line::from(spans)
}

/// Where a trace starts and how long it runs, in milliseconds, for timing bars.
fn timeline(steps: &[Step]) -> Option<(f64, f64)> {
    let ms = |t: &str| {
        chrono::DateTime::parse_from_rfc3339(t)
            .ok()
            .map(|d| d.timestamp_micros() as f64 / 1000.0)
    };
    let mut t0 = f64::MAX;
    let mut t1 = f64::MIN;
    for s in steps {
        let start = ms(&s.start_time)?;
        t0 = t0.min(start);
        t1 = t1.max(start + s.duration_ms.unwrap_or(0.0));
    }
    (t1 > t0).then_some((t0, t1 - t0))
}

const BAR_WIDTH: usize = 16;

/// A step's place in the run: blanks up to its start, blocks for its length.
fn bar_text(s: &Step, (t0, total): (f64, f64)) -> String {
    let start = chrono::DateTime::parse_from_rfc3339(&s.start_time)
        .map(|d| d.timestamp_micros() as f64 / 1000.0)
        .unwrap_or(t0);
    let w = BAR_WIDTH as f64;
    let from = (((start - t0) / total) * w).floor().clamp(0.0, w - 1.0) as usize;
    let len = ((s.duration_ms.unwrap_or(0.0) / total) * w)
        .ceil()
        .clamp(1.0, w - from as f64) as usize;
    format!(
        "{}{}{}",
        " ".repeat(from),
        "█".repeat(len),
        " ".repeat(BAR_WIDTH - from - len)
    )
}

fn step_line(app: &App, s: &Step, tree: bool, bars: Option<(f64, f64)>) -> Line<'static> {
    let n = match s.n {
        Some(n) => format!("{n:>2} "),
        None => " - ".into(),
    };
    let indent = if tree {
        "  ".repeat(s.depth)
    } else {
        String::new()
    };
    let label = match s.kind {
        StepKind::Model => s.model.as_deref().unwrap_or(&s.name),
        _ => &s.name,
    };
    let mut spans = vec![Span::styled(n, dim())];
    // the bar sits in a fixed column so the rows line up as a waterfall
    if let Some(tl) = bars {
        spans.push(Span::styled(
            format!("{} ", bar_text(s, tl)),
            health_style(app, s.health),
        ));
    }
    spans.extend([
        Span::raw(indent),
        Span::styled(format!("{:<5} ", s.kind.label()), kind_style(app, s.kind)),
    ]);
    if let Some(lane) = &s.lane {
        spans.push(Span::styled(format!("[{lane}] "), dim()));
    }
    spans.push(Span::styled(label.to_string(), health_style(app, s.health)));
    let status = runview::status_text(s);
    if !status.is_empty() {
        spans.push(Span::styled(
            format!("  {status}"),
            health_style(app, s.health),
        ));
    }
    if let Some(d) = s.duration_ms {
        spans.push(Span::styled(
            format!("  {}", runview::fmt_duration(d)),
            dim(),
        ));
    }
    if s.kind != StepKind::Wrapper {
        let sum = runview::clip(&runview::summary(s), 200);
        if !sum.is_empty() {
            spans.push(Span::styled(format!("  {sum}"), dim()));
        }
    }
    Line::from(spans)
}

fn draw_steps(f: &mut Frame, area: Rect, app: &mut App) {
    let tree = app.view == View::Tree;
    let title = match &app.detail {
        Some(d) => {
            let mut parts = vec![runview::clean_line(
                d.trace.name.as_deref().unwrap_or("(unnamed)"),
            )];
            // first after the name: a long title is cut at the end, and a cut run must not hide that
            if d.stats.truncated {
                parts.push(format!("CUT {} rows", d.stats.omitted));
            }
            if d.stats.tail_unread {
                parts.push("END NOT READ".to_string());
            }
            if d.stats.total_tokens_in + d.stats.total_tokens_out > 0 {
                parts.push(format!(
                    "{}/{} tok",
                    d.stats.total_tokens_in, d.stats.total_tokens_out
                ));
            }
            if d.rv.origins > 0 {
                parts.push(format!(
                    "{} error{}",
                    d.rv.origins,
                    if d.rv.origins == 1 { "" } else { "s" }
                ));
            }
            if d.rv.retried > 0 {
                parts.push(format!("{} retried ok", d.rv.retried));
            }
            if !tree && d.rv.hidden > 0 {
                parts.push(format!("{} hidden", d.rv.hidden));
            }
            if tree {
                parts.push("tree".into());
            }
            format!(" {} ", parts.join("  "))
        }
        None => " run ".to_string(),
    };
    let block = pane(app, Line::from(title), Focus::Steps);
    if app.detail.is_none() {
        let msg = match (&app.loading, &app.error) {
            (Some(_), _) => "loading…".to_string(),
            (None, Some(e)) => runview::clean_line(e),
            (None, None) if app.traces.is_empty() => "no traces in the window".into(),
            _ => "select a trace".into(),
        };
        f.render_widget(
            Paragraph::new(msg).block(block).wrap(Wrap { trim: true }),
            area,
        );
        return;
    }
    let steps = app.displayed_steps();
    let bars = app
        .bars
        .then(|| app.detail.as_ref().and_then(|d| timeline(&d.rv.steps)))
        .flatten();
    // Only the rows on screen are built: a row's summary reads its whole payload,
    // and a long run has thousands of rows.
    let height = area.height.saturating_sub(2) as usize;
    let mut offset = app.steps_state.offset();
    if let Some(selected) = app.steps_state.selected() {
        if selected < offset {
            offset = selected;
        } else if height > 0 && selected >= offset + height {
            offset = selected + 1 - height;
        }
    }
    let offset = offset.min(steps.len().saturating_sub(1));
    let end = (offset + height).min(steps.len());
    let items: Vec<ListItem> = steps[offset..end]
        .iter()
        .map(|s| {
            ListItem::new(clip_line(
                step_line(app, s, tree, bars),
                area.width.saturating_sub(2) as usize,
            ))
        })
        .collect();
    let list = List::new(items)
        .block(block)
        .highlight_style(Style::new().add_modifier(Modifier::REVERSED));
    let mut window = ListState::default();
    window.select(app.steps_state.selected().map(|i| i.saturating_sub(offset)));
    f.render_stateful_widget(list, area, &mut window);
    *app.steps_state.offset_mut() = offset;
}

fn payload_lines(label: &str, v: &Option<serde_json::Value>, out: &mut Vec<Line<'static>>) {
    out.push(Line::from(Span::styled(
        label.to_string(),
        Style::new().add_modifier(Modifier::BOLD),
    )));
    let text = match v {
        None => {
            out.push(Line::from(Span::styled("none recorded", dim())));
            return;
        }
        // a model's words read better as text than as an escaped JSON string
        Some(serde_json::Value::String(s)) => runview::clean(s),
        Some(v) => runview::clean(&serde_json::to_string_pretty(v).unwrap_or_default()),
    };
    let total = text.chars().count();
    let shown: String = text.chars().take(DETAIL_MAX).collect();
    for l in shown.lines() {
        out.push(Line::from(l.to_string()));
    }
    if total > DETAIL_MAX {
        out.push(Line::from(Span::styled(
            format!("… (+{} chars; y copies it all)", total - DETAIL_MAX),
            dim(),
        )));
    }
}

fn detail_text(app: &App) -> Text<'static> {
    let Some(step) = app.selected_step() else {
        return Text::from(match &app.detail {
            Some(_) => "no steps",
            None => "",
        });
    };
    let mut lines: Vec<Line<'static>> = Vec::new();
    let mut head = vec![
        Span::styled(
            step.n.map(|n| format!("step {n}  ")).unwrap_or_default(),
            dim(),
        ),
        Span::styled(
            format!("{}  ", step.kind.label()),
            kind_style(app, step.kind),
        ),
        Span::styled(step.name.clone(), Style::new().add_modifier(Modifier::BOLD)),
    ];
    if let Some(m) = step
        .model
        .as_ref()
        .filter(|m| !step.name.contains(m.as_str()))
    {
        head.push(Span::styled(format!("  {m}"), dim()));
    }
    lines.push(Line::from(head));
    for s in &step.scores {
        lines.push(Line::from(Span::styled(format!("score {s}"), dim())));
    }
    let status = runview::status_text(step);
    if !status.is_empty() {
        lines.push(Line::from(Span::styled(
            status,
            health_style(app, step.health),
        )));
    }
    let mut meta = Vec::new();
    if let Some(d) = step.duration_ms {
        meta.push(runview::fmt_duration(d));
    }
    if step.tokens_in.is_some() || step.tokens_out.is_some() {
        meta.push(format!(
            "{} in / {} out",
            step.tokens_in.unwrap_or(0),
            step.tokens_out.unwrap_or(0)
        ));
    }
    if let Some(c) = step.cost.filter(|c| *c > 0.0) {
        meta.push(format!("${c:.4}"));
    }
    if !meta.is_empty() {
        lines.push(Line::from(Span::styled(meta.join("  "), dim())));
    }
    lines.push(Line::raw(""));
    payload_lines("input", &step.input, &mut lines);
    lines.push(Line::raw(""));
    payload_lines("output", &step.output, &mut lines);
    Text::from(lines)
}

fn draw_detail(f: &mut Frame, area: Rect, app: &mut App) {
    let block = pane(app, Line::from(" step "), Focus::Steps);
    let para = Paragraph::new(detail_text(app))
        .block(block)
        .wrap(Wrap { trim: false })
        .scroll((app.scroll, 0));
    f.render_widget(para, area);
}

fn draw_bar(f: &mut Frame, area: Rect, app: &App) {
    let line = if app.filtering {
        Line::from(vec![
            Span::styled("/", Style::new().add_modifier(Modifier::BOLD)),
            Span::raw(app.filter.clone()),
            Span::styled("▏  Enter keeps  Esc clears", dim()),
        ])
    } else if let Some(s) = &app.status {
        Line::from(runview::clean_line(s))
    } else if let Some(e) = &app.error {
        Line::from(Span::styled(
            runview::clean_line(e),
            health_style(app, Health::Failed),
        ))
    } else if app.loading.is_some() {
        Line::from(Span::styled("loading…", dim()))
    } else {
        Line::from(Span::styled(
            "j/k move  Tab pane  Enter open  t tree  e error  n/p turn  y copy  / filter  ? help  q quit",
            dim(),
        ))
    };
    f.render_widget(Paragraph::new(line), area);
}

fn draw_help(f: &mut Frame, area: Rect) {
    let rows = [
        ("j k / arrows", "move in the focused pane"),
        ("Tab h l", "switch between the list and the steps"),
        ("Enter", "open the selected trace"),
        ("g G", "first, last"),
        ("t", "run view / full tree"),
        ("b", "timing bars on or off"),
        ("e E", "next, previous error"),
        ("n p", "next, previous turn of the same session"),
        ("d u", "scroll the step's payloads"),
        ("y", "copy the step (steps) or the trace (list)"),
        ("/", "filter traces by name, id, session, user, tag"),
        ("r", "reload the list"),
        ("q Ctrl-C", "quit"),
    ];
    let lines: Vec<Line> = rows
        .iter()
        .map(|(k, d)| {
            Line::from(vec![
                Span::styled(
                    format!("{k:<14}"),
                    Style::new().add_modifier(Modifier::BOLD),
                ),
                Span::raw(*d),
            ])
        })
        .collect();
    let w = 66.min(area.width);
    let h = (lines.len() as u16 + 2).min(area.height);
    let x = area.x + (area.width - w) / 2;
    let y = area.y + (area.height - h) / 2;
    let rect = Rect::new(x, y, w, h);
    f.render_widget(Clear, rect);
    f.render_widget(
        Paragraph::new(lines).block(Block::bordered().title(" keys ")),
        rect,
    );
}
