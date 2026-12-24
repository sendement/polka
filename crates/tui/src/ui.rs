//! Drawing the app into a ratatui frame.

use std::sync::atomic::Ordering;

use polka_core::i18n::tr;
use polka_core::util::human_size;
use ratatui::Frame;
use ratatui::layout::{Constraint, Layout, Rect};
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, BorderType, Borders, Clear, Gauge, Paragraph};
use unicode_width::UnicodeWidthStr;

use crate::app::{App, Overlay};
use crate::pane::Pane;

const ACCENT: Color = Color::Cyan;
const CHOSEN: Color = Color::Yellow;

pub fn draw(f: &mut Frame, app: &mut App) {
    let jobs = app.jobs.len().min(3) as u16;
    let [tabs, body, jobs_area, status] = Layout::vertical([Constraint::Length(1), Constraint::Min(3), Constraint::Length(jobs), Constraint::Length(1)]).areas(f.area());
    draw_tabs(f, app, tabs);
    let panes: Vec<Rect> = if app.dual { Layout::horizontal([Constraint::Ratio(1, 2); 2]).split(body).to_vec() } else { vec![body] };
    app.areas.lists = [Rect::default(); 2];
    for (side, area) in panes.into_iter().enumerate() {
        let focused = side == app.side;
        let band = app.band.filter(|b| b.side == side);
        let tab = app.tab;
        let inner = draw_pane(f, &mut app.tabs[tab].panes[side], area, focused, band.map(|b| (b.from, b.to)));
        app.areas.lists[side] = inner;
    }
    draw_jobs(f, app, jobs_area);
    draw_status(f, app, status);
    app.areas.menu = None;
    match &app.overlay {
        Some(Overlay::Menu(m)) => {
            let w = m.items.iter().map(|i| i.0.width()).chain([m.title.width()]).max().unwrap_or(10) as u16 + 6;
            let r = centered(f.area(), w, m.items.len() as u16 + 2);
            f.render_widget(Clear, r);
            let block = Block::bordered().border_type(BorderType::Rounded).title(Line::from(m.title.clone()).style(Style::new().add_modifier(Modifier::BOLD))).border_style(Style::new().fg(ACCENT));
            let lines: Vec<Line> = m
                .items
                .iter()
                .enumerate()
                .map(|(i, (label, _))| {
                    let s = if i == m.cursor { Style::new().bg(ACCENT).fg(Color::Black) } else { Style::new() };
                    Line::from(format!(" {label:<width$} ", width = (w as usize).saturating_sub(4))).style(s)
                })
                .collect();
            f.render_widget(Paragraph::new(lines).block(block), r);
            app.areas.menu = Some(r);
        }
        Some(Overlay::Ask(a)) => {
            let w = (a.title.width().max(a.text.width()) as u16 + 8).clamp(30, f.area().width.saturating_sub(4).max(30));
            let r = centered(f.area(), w, 3);
            f.render_widget(Clear, r);
            let block = Block::bordered().border_type(BorderType::Rounded).title(a.title.clone()).border_style(Style::new().fg(ACCENT));
            let text = Line::from(vec![Span::raw(a.text.clone()), Span::styled("▏", Style::new().fg(ACCENT))]);
            f.render_widget(Paragraph::new(text).block(block), r);
        }
        None => {}
    }
}

fn centered(area: Rect, w: u16, h: u16) -> Rect {
    let w = w.min(area.width);
    let h = h.min(area.height);
    Rect::new(area.x + (area.width - w) / 2, area.y + (area.height - h) / 2, w, h)
}

fn draw_tabs(f: &mut Frame, app: &mut App, area: Rect) {
    app.areas.tabs.clear();
    let mut x = area.x;
    let mut spans = Vec::new();
    for (i, t) in app.tabs.iter().enumerate() {
        let label = format!(" {} ", t.panes[app.side.min(1)].loc.title());
        let w = label.width() as u16;
        let s = if i == app.tab { Style::new().bg(ACCENT).fg(Color::Black).add_modifier(Modifier::BOLD) } else { Style::new().fg(Color::Gray) };
        app.areas.tabs.push((Rect::new(x, area.y, w, 1), i));
        x += w + 1;
        spans.push(Span::styled(label, s));
        spans.push(Span::raw(" "));
    }
    f.render_widget(Paragraph::new(Line::from(spans)), area);
}

/// The pane in its frame; the list's area (one row per entry).
fn draw_pane(f: &mut Frame, p: &mut Pane, area: Rect, focused: bool, band: Option<(ratatui::layout::Position, ratatui::layout::Position)>) -> Rect {
    let border = if focused { Style::new().fg(ACCENT) } else { Style::new().fg(Color::DarkGray) };
    let mut title = p.loc.display();
    let room = area.width.saturating_sub(4) as usize;
    if title.width() > room {
        // The end of a long path matters most.
        let chars: Vec<char> = title.chars().collect();
        let mut keep = String::new();
        for c in chars.iter().rev() {
            if keep.width() + 2 > room {
                break;
            }
            keep.insert(0, *c);
        }
        title = format!("…{keep}");
    }
    let count = if p.selected.is_empty() { format!(" {} ", p.entries.len()) } else { format!(" {} / {} ", p.selected.len(), p.entries.len()) };
    let block = Block::new().borders(Borders::ALL).border_type(BorderType::Rounded).border_style(border).title(Line::from(format!(" {title} ")).style(border.add_modifier(Modifier::BOLD))).title_bottom(Line::from(count).right_aligned());
    let inner = block.inner(area);
    f.render_widget(block, area);
    if let Some(e) = &p.error {
        f.render_widget(Paragraph::new(e.clone()).style(Style::new().fg(Color::Red)), inner);
        return inner;
    }
    if p.entries.is_empty() {
        f.render_widget(Paragraph::new(tr("Empty folder")).style(Style::new().fg(Color::DarkGray)), inner);
        return inner;
    }
    p.scroll(inner.height as usize);
    let size_w = 10usize;
    let name_w = (inner.width as usize).saturating_sub(size_w + 4);
    let mut lines = Vec::new();
    for (row, e) in p.entries.iter().enumerate().skip(p.top).take(inner.height as usize) {
        let chosen = p.selected.contains(&e.name);
        let (glyph, color) = kind(e);
        let mut name = e.name.clone();
        if e.is_dir {
            name.push('/');
        }
        let name = fit(&name, name_w);
        let size = if e.is_dir { String::new() } else { human_size(e.size) };
        let mut style = Style::new().fg(color);
        if chosen {
            style = style.fg(CHOSEN).add_modifier(Modifier::BOLD);
        }
        if row == p.cursor {
            style = if focused { Style::new().bg(if chosen { CHOSEN } else { ACCENT }).fg(Color::Black) } else { style.add_modifier(Modifier::REVERSED) };
        }
        let mark = if chosen { "✓" } else { " " };
        let text = format!("{mark}{glyph} {name:<name_w$} {size:>size_w$}");
        lines.push(Line::from(text).style(style));
    }
    f.render_widget(Paragraph::new(lines), inner);
    // The frame being pulled, drawn in characters over the rows.
    if let Some((a, b)) = band
        && a != b
    {
        let r = Rect::new(a.x.min(b.x), a.y.min(b.y), a.x.abs_diff(b.x) + 1, a.y.abs_diff(b.y) + 1).intersection(inner);
        f.render_widget(Block::bordered().border_type(BorderType::Plain).border_style(Style::new().fg(CHOSEN)), r);
    }
    inner
}

/// A mark for the kind of entry and its colour (until icons come).
fn kind(e: &polka_core::vfs::Entry) -> (&'static str, Color) {
    if e.is_dir {
        return ("▸", Color::Blue);
    }
    if e.is_link {
        return ("↪", Color::Cyan);
    }
    let ext = e.name.rsplit_once('.').map(|(_, x)| x.to_lowercase()).unwrap_or_default();
    let ext = ext.as_str();
    if polka_core::vfs::is_archive_name(&e.name) {
        ("▣", Color::Red)
    } else if ["png", "jpg", "jpeg", "gif", "webp", "svg", "bmp", "avif", "heic", "tif", "tiff", "jxl"].contains(&ext) {
        ("▨", Color::Magenta)
    } else if polka_core::media::AUDIO.contains(&ext) {
        ("♪", Color::Green)
    } else if polka_core::media::VIDEO.contains(&ext) {
        ("▶", Color::LightMagenta)
    } else if e.executable() {
        ("✱", Color::LightGreen)
    } else {
        ("·", Color::Reset)
    }
}

/// Cut to `w` columns, with … at the end.
fn fit(s: &str, w: usize) -> String {
    if s.width() <= w {
        return s.to_string();
    }
    let mut out = String::new();
    for c in s.chars() {
        if out.width() + unicode_width::UnicodeWidthChar::width(c).unwrap_or(0) + 1 > w {
            break;
        }
        out.push(c);
    }
    out.push('…');
    out
}

fn draw_jobs(f: &mut Frame, app: &App, area: Rect) {
    for (i, j) in app.jobs.iter().take(area.height as usize).enumerate() {
        let r = Rect::new(area.x, area.y + i as u16, area.width, 1);
        let (done, total) = (j.done.load(Ordering::Relaxed), j.total.load(Ordering::Relaxed));
        let ratio = if total > 0 { (done as f64 / total as f64).clamp(0.0, 1.0) } else { 0.0 };
        let current = j.current.lock().unwrap().clone();
        let label = if current.is_empty() { j.label.clone() } else { format!("{} · {current}", j.label) };
        f.render_widget(Gauge::default().ratio(ratio).label(fit(&label, area.width as usize - 2)).gauge_style(Style::new().fg(ACCENT).bg(Color::DarkGray)), r);
    }
}

fn draw_status(f: &mut Frame, app: &App, area: Rect) {
    let line = match &app.msg {
        Some((text, err, _)) => Line::from(text.clone()).style(if *err { Style::new().fg(Color::Red) } else { Style::new().fg(Color::Green) }),
        None => {
            let p = app.pane();
            let info = match p.current() {
                Some(e) if !e.is_dir => format!("{} · {}", e.name, human_size(e.size)),
                Some(e) => e.name.clone(),
                None => String::new(),
            };
            let hints = [("F2", tr("Rename")), ("F5", tr("Copy")), ("F6", tr("Moving")), ("F7", tr("New folder")), ("F8", tr("Move to trash")), ("F9", tr("Actions")), ("F10", tr("Menu"))]
                .iter()
                .map(|(k, w)| format!("{k} {w}"))
                .collect::<Vec<_>>()
                .join("  ");
            let room = (area.width as usize).saturating_sub(hints.width() + 2);
            Line::from(vec![Span::raw(fit(&info, room)), Span::raw(" ".repeat(room.saturating_sub(fit(&info, room).width()) + 2)), Span::styled(hints, Style::new().fg(Color::DarkGray))])
        }
    };
    f.render_widget(Paragraph::new(line), area);
}
