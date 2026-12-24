//! Drawing the app into a ratatui frame.

use std::sync::atomic::Ordering;

use polka_core::i18n::tr;
use polka_core::measure;
use polka_core::util::human_size;
use ratatui::Frame;
use ratatui::layout::{Constraint, Layout, Rect};
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, BorderType, Borders, Clear, Gauge, Paragraph};
use unicode_width::{UnicodeWidthChar, UnicodeWidthStr};

use crate::app::{App, Overlay};
use crate::icons::Icons;
use crate::pane::Pane;
use crate::view::What;

pub const ACCENT: Color = Color::Cyan;
const CHOSEN: Color = Color::Yellow;

pub fn draw(f: &mut Frame, app: &mut App) {
    app.icons.begin();
    draw_all(f, app);
    if app.icons.end(f.buffer_mut(), app.areas.over) {
        // Room made in the console's font for what is on the screen now.
        f.buffer_mut().reset();
        app.icons.begin();
        draw_all(f, app);
        app.icons.end(f.buffer_mut(), app.areas.over);
    }
}

fn draw_all(f: &mut Frame, app: &mut App) {
    let jobs = app.jobs.len().min(3) as u16;
    let [tabs, body, jobs_area, status] = Layout::vertical([Constraint::Length(1), Constraint::Min(3), Constraint::Length(jobs), Constraint::Length(1)]).areas(f.area());
    draw_tabs(f, app, tabs);
    if let Some(v) = &mut app.viewer {
        // Instead of the panes and the tabs.
        app.areas.tabs.clear();
        f.render_widget(Clear, tabs);
        let title = format!(" {} ", fit(&v.name, tabs.width.saturating_sub(2) as usize));
        f.render_widget(Paragraph::new(title).style(Style::new().bg(ACCENT).fg(Color::Black)), tabs);
        v.draw(f, &mut app.icons, body);
        draw_jobs(f, app, jobs_area);
        draw_status(f, app, status);
        return draw_overlay(f, app);
    }
    if app.torrents.shown {
        app.areas.tabs.clear();
        crate::torrents::draw(f, app, tabs, body);
        draw_jobs(f, app, jobs_area);
        draw_status(f, app, status);
        return draw_overlay(f, app);
    }
    let panes: Vec<Rect> = if app.dual { Layout::horizontal([Constraint::Ratio(1, 2); 2]).split(body).to_vec() } else { vec![body] };
    app.areas.lists = [Rect::default(); 2];
    for (side, area) in panes.into_iter().enumerate() {
        let focused = side == app.side;
        let band = app.band.filter(|b| b.side == side && b.from != b.to).map(|b| b.rect());
        let look = Look { focused, band, tiles: app.tiles.then_some(app.icon_rows) };
        let inner = draw_pane(f, &mut app.tabs[app.tab].panes[side], &mut app.icons, area, look);
        app.areas.lists[side] = inner;
    }
    draw_jobs(f, app, jobs_area);
    draw_status(f, app, status);
    draw_overlay(f, app);
}

fn draw_overlay(f: &mut Frame, app: &mut App) {
    app.areas.menu = None;
    app.areas.over = None;
    match &mut app.overlay {
        Some(Overlay::Menu(m)) => {
            let w = m.items.iter().map(|i| i.0.width()).chain([m.title.width()]).max().unwrap_or(10) as u16 + 6;
            let r = centered(f.area(), w, m.items.len() as u16 + 2);
            let rows = r.height.saturating_sub(2).max(1) as usize;
            m.top = m.top.clamp((m.cursor + 1).saturating_sub(rows), m.cursor);
            f.render_widget(Clear, r);
            let block = Block::bordered().border_type(BorderType::Rounded).title(Line::from(m.title.clone()).style(Style::new().add_modifier(Modifier::BOLD))).border_style(Style::new().fg(ACCENT));
            let lines: Vec<Line> = m
                .items
                .iter()
                .enumerate()
                .skip(m.top)
                .take(rows)
                .map(|(i, (label, _))| {
                    let s = if i == m.cursor { Style::new().bg(ACCENT).fg(Color::Black) } else { Style::new() };
                    Line::from(format!(" {label:<width$} ", width = (w as usize).saturating_sub(4))).style(s)
                })
                .collect();
            f.render_widget(Paragraph::new(lines).block(block), r);
            app.areas.menu = Some(r);
            app.areas.over = Some(r);
        }
        Some(Overlay::Ask(a)) => {
            let w = (a.title.width().max(a.text.width()) as u16 + 8).clamp(30, f.area().width.saturating_sub(4).max(30));
            let r = centered(f.area(), w, 3);
            f.render_widget(Clear, r);
            let block = Block::bordered().border_type(BorderType::Rounded).title(a.title.clone()).border_style(Style::new().fg(ACCENT));
            // (Of a long one, its end: that's where one types.)
            let room = (w as usize).saturating_sub(4);
            let mut from = 0;
            while a.text[from..].width() > room {
                from += a.text[from..].chars().next().map_or(1, char::len_utf8);
            }
            let text = Line::from(vec![Span::raw(a.text[from..].to_string()), Span::styled("▏", Style::new().fg(ACCENT))]);
            f.render_widget(Paragraph::new(text).block(block), r);
            app.areas.over = Some(r);
        }
        Some(Overlay::Torrent(d)) => app.areas.over = Some(crate::torrents::draw_add(f, d)),
        Some(Overlay::Props(p)) => {
            let mut rows = p.rows.clone();
            // (After the name, type and place.)
            let at = rows.len().min(3);
            let mut live = vec![(tr("Size").to_string(), measure::size_text(&p.total, true))];
            live.extend(measure::disk_text(&p.total).map(|d| (tr("On disk").to_string(), d)));
            if p.inside {
                live.push((tr("Contents").into(), measure::contents(&p.total)));
            }
            rows.splice(at..at, live);
            let k = rows.iter().map(|r| r.0.width()).max().unwrap_or(0);
            let v = rows.iter().map(|r| r.1.width()).max().unwrap_or(0).max(30);
            let w = ((k + v + 6) as u16).min(f.area().width.saturating_sub(4));
            let room = (w as usize).saturating_sub(k + 6).max(1);
            let mut lines = Vec::new();
            for (key, value) in rows {
                // Long values (a path) go on in the next lines.
                let chars: Vec<char> = value.chars().collect();
                for (i, part) in chars.chunks(room).enumerate() {
                    let key = if i == 0 { key.as_str() } else { "" };
                    let pad = " ".repeat(k - key.width());
                    lines.push(Line::from(vec![Span::styled(format!(" {key}{pad}  "), Style::new().fg(Color::DarkGray)), Span::raw(part.iter().collect::<String>())]));
                }
            }
            let r = centered(f.area(), w, lines.len() as u16 + 2);
            f.render_widget(Clear, r);
            let block = Block::bordered().border_type(BorderType::Rounded).title(tr("Properties")).border_style(Style::new().fg(ACCENT));
            f.render_widget(Paragraph::new(lines).block(block), r);
            app.areas.over = Some(r);
        }
        None => {}
    }
}

pub fn centered(area: Rect, w: u16, h: u16) -> Rect {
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

struct Look {
    focused: bool,
    band: Option<Rect>,
    /// Rows of a tile's icon; None: a list.
    tiles: Option<u16>,
}

/// The pane in its frame; the area its entries are in.
fn draw_pane(f: &mut Frame, p: &mut Pane, icons: &mut Icons, area: Rect, look: Look) -> Rect {
    let border = if look.focused { Style::new().fg(ACCENT) } else { Style::new().fg(Color::DarkGray) };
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
    match look.tiles {
        // (The icon, two lines of the name, a gap.)
        Some(rows) if inner.height >= rows + 2 => {
            let w = (icons.cols(rows) + 4).max(14).min(inner.width);
            let h = rows + 3;
            // The last row may do without its gap.
            p.scroll((inner.height as usize + 1) / h as usize, (inner.width / w) as usize, (w, h));
            for i in p.top..p.entries.len() {
                let Some(r) = p.spot(i, inner) else { break };
                draw_tile(f, p, icons, i, r, rows, look.focused);
            }
        }
        _ => {
            p.scroll(inner.height as usize, 1, (1, 1));
            for i in p.top..p.entries.len() {
                let Some(r) = p.spot(i, inner) else { break };
                draw_line(f, p, icons, i, r, look.focused);
            }
        }
    }
    // The frame being pulled, drawn in characters over the rest.
    if let Some(b) = look.band {
        f.render_widget(Block::bordered().border_type(BorderType::Plain).border_style(Style::new().fg(CHOSEN)), b.intersection(inner));
    }
    inner
}

/// How an entry's name looks: chosen, under the cursor.
fn name_style(p: &Pane, i: usize, focused: bool) -> Style {
    let chosen = p.selected.contains(&p.entries[i].name);
    let style = if chosen { Style::new().fg(CHOSEN).add_modifier(Modifier::BOLD) } else { Style::new() };
    match (i == p.cursor, focused) {
        (true, true) => Style::new().bg(if chosen { CHOSEN } else { ACCENT }).fg(Color::Black),
        (true, false) => style.add_modifier(Modifier::REVERSED),
        _ => style,
    }
}

fn draw_line(f: &mut Frame, p: &Pane, icons: &mut Icons, i: usize, r: Rect, focused: bool) {
    let e = &p.entries[i];
    let chosen = p.selected.contains(&e.name);
    let (glyph, color) = kind(e);
    // The icon has its place to itself: the cursor's bar starts after it.
    let iw = if icons.in_rows() { icons.cols(1) } else { 0 };
    let icon = Rect::new(r.x + 1, r.y, iw, 1).intersection(r);
    let drawn = iw > 0 && icons.draw(f.buffer_mut(), icon, e, p.loc.entry_path(&e.name).as_deref());
    let left = if drawn { iw + 1 } else { 0 };
    let r = Rect::new(r.x + left.min(r.width), r.y, r.width.saturating_sub(left), 1);
    let size_w = 10usize;
    let name_w = (r.width as usize).saturating_sub(size_w + 4);
    let mut name = e.name.clone();
    if e.is_dir {
        name.push('/');
    }
    let name = fit(&name, name_w);
    let size = if e.is_dir { String::new() } else { human_size(e.size) };
    let mut style = name_style(p, i, focused);
    if style.fg.is_none() {
        style = style.fg(color);
    }
    let mark = if chosen { "✓" } else { " " };
    let pad = " ".repeat(name_w.saturating_sub(name.width()));
    let glyph = if drawn { "" } else { glyph };
    f.render_widget(Paragraph::new(Line::from(format!("{mark}{glyph} {name}{pad} {size:>size_w$}"))).style(style), r);
}

fn draw_tile(f: &mut Frame, p: &Pane, icons: &mut Icons, i: usize, r: Rect, rows: u16, focused: bool) {
    let e = &p.entries[i];
    let cols = icons.cols(rows).min(r.width);
    let icon = Rect::new(r.x + (r.width - cols) / 2, r.y, cols, rows).intersection(r);
    if !icons.draw(f.buffer_mut(), icon, e, p.loc.entry_path(&e.name).as_deref()) {
        let (glyph, color) = kind(e);
        let mid = Rect::new(r.x, r.y + rows / 2, r.width, 1).intersection(r);
        f.render_widget(Paragraph::new(glyph).centered().style(Style::new().fg(color)), mid);
    }
    let style = name_style(p, i, focused);
    let w = r.width.saturating_sub(2) as usize;
    let mark = if p.selected.contains(&e.name) { "✓ " } else { "" };
    for (n, part) in two_lines(&format!("{mark}{}", e.name), w).into_iter().enumerate() {
        let len = part.width() as u16;
        let at = Rect::new(r.x + r.width.saturating_sub(len) / 2, r.y + rows + n as u16, len, 1).intersection(r);
        f.render_widget(Paragraph::new(part).style(style), at);
    }
}

/// A name over two lines, broken at a space or a mark if one is near the
/// end; what's left is cut, its extension kept.
fn two_lines(s: &str, w: usize) -> Vec<String> {
    if s.width() <= w || w < 4 {
        return vec![fit(s, w)];
    }
    let mut len = 0;
    let mut at = 0;
    for (i, c) in s.char_indices() {
        len += c.width().unwrap_or(0);
        if len > w {
            break;
        }
        at = i + c.len_utf8();
    }
    if let Some(b) = s[..at].rfind([' ', '-', '_', '.']).filter(|b| s[..*b].width() * 3 > w) {
        // (A dot goes with what follows it.)
        at = if s[b..].starts_with('.') { b } else { b + 1 };
    }
    let (a, rest) = (s[..at].trim_end(), s[at..].trim_start());
    let second = if rest.width() <= w {
        rest.to_string()
    } else {
        let ext = rest.rfind('.').map(|d| &rest[d..]).filter(|x| x.width() <= w / 2).unwrap_or("");
        format!("{}{ext}", fit(rest, w - ext.width()))
    };
    vec![a.to_string(), second]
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
pub fn fit(s: &str, w: usize) -> String {
    if s.width() <= w {
        return s.to_string();
    }
    let mut out = String::new();
    for c in s.chars() {
        if out.width() + c.width().unwrap_or(0) + 1 > w {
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
            if let Some(v) = &app.viewer {
                let keys = match v.what {
                    What::Text(_) => [("/", tr("Find")), ("n N", tr("Next")), ("w", tr("Wrap lines")), ("o", tr("Open in another app")), ("Esc", tr("Close"))].to_vec(),
                    What::Image(_) => [("← →", tr("Previous / next")), ("+ −", tr("Zoom")), ("o", tr("Open in another app")), ("Esc", tr("Close"))].to_vec(),
                };
                let line = status_line(&v.info(), &keys, area.width as usize);
                return f.render_widget(Paragraph::new(line), area);
            }
            if app.torrents.shown || matches!(app.overlay, Some(Overlay::Torrent(_))) {
                let keys = match app.overlay {
                    Some(Overlay::Torrent(_)) => [("Space", tr("Choose")), ("F10", tr("Download")), ("Esc", tr("Close"))].to_vec(),
                    _ => [("Enter", tr("Pause / resume")), ("m", tr("Magnet link")), ("F9", tr("Actions")), ("Esc", tr("Close"))].to_vec(),
                };
                let line = status_line("", &keys, area.width as usize);
                return f.render_widget(Paragraph::new(line), area);
            }
            let p = app.pane();
            let info = match p.current() {
                Some(e) if !e.is_dir => format!("{} · {}", e.name, human_size(e.size)),
                Some(e) => e.name.clone(),
                None => String::new(),
            };
            let keys = [("F2", tr("Rename")), ("F5", tr("Copy")), ("F6", tr("Moving")), ("F7", tr("New folder")), ("F8", tr("Move to trash")), ("F9", tr("Actions")), ("F10", tr("Menu"))];
            status_line(&info, &keys, area.width as usize)
        }
    };
    f.render_widget(Paragraph::new(line), area);
}

/// What's there on the left, the keys on the right (as many as fit beside
/// a good part of it).
fn status_line(info: &str, keys: &[(&str, &str)], w: usize) -> Line<'static> {
    let need = info.width().min(w / 2);
    let mut hints = String::new();
    for (k, word) in keys {
        let more = format!("  {k} {word}");
        if need + hints.width() + more.width() > w {
            break;
        }
        hints += &more;
    }
    let info = fit(info, w.saturating_sub(hints.width()));
    let gap = " ".repeat(w.saturating_sub(info.width() + hints.width()));
    Line::from(vec![Span::raw(info), Span::raw(gap), Span::styled(hints, Style::new().fg(Color::DarkGray))])
}
