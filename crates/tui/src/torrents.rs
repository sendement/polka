//! The torrents page (in place of the panes), and adding one.

use polka_core::i18n::tr;
use polka_core::input::Action;
use polka_core::torrents::{AddDlg, Engine, Item, Node, Settings, Source, State, Ticked, TorrentPrefs, any_remembered, speed, state_line};
use polka_core::util::human_size;
use polka_core::vfs::Location;
use ratatui::Frame;
use ratatui::crossterm::event::{KeyCode, KeyEvent, MouseButton, MouseEvent, MouseEventKind};
use ratatui::layout::{Position, Rect};
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, BorderType, Clear, Paragraph};

use crate::app::{App, Ask, AskFor, Cmd, Menu, Overlay};
use crate::ui::{ACCENT, centered, fit};

/// Rows a torrent takes on the page.
const TALL: usize = 2;

pub struct Torrents {
    /// Torrent files and magnet links open here (else in another program).
    pub on: bool,
    autostart: bool,
    pub set: Settings,
    pub engine: Option<Engine>,
    /// The page is what's shown.
    pub shown: bool,
    pub cursor: usize,
    top: usize,
    area: Rect,
    /// Being added, while its folder is asked for.
    adding: Option<Box<AddDlg>>,
}

impl Torrents {
    /// By the window's settings.
    pub fn new(p: &TorrentPrefs) -> Torrents {
        Torrents { on: p.enabled, autostart: p.autostart, set: p.settings(), engine: None, shown: false, cursor: 0, top: 0, area: Rect::ZERO, adding: None }
    }

    pub fn items(&self) -> Vec<Item> {
        self.engine.as_ref().map(|e| e.items()).unwrap_or_default()
    }
}

impl App {
    fn torrent_engine(&mut self) -> &mut Engine {
        let wake = self.wake.clone();
        let t = &mut self.torrents;
        t.engine.get_or_insert_with(|| Engine::start(t.set.clone(), move || wake()))
    }

    /// Torrents left from last time go on (if set so in the window).
    pub fn torrents_autostart(&mut self) {
        let t = &self.torrents;
        if t.on && t.autostart && any_remembered(&t.set.data) {
            self.torrent_engine();
        }
    }

    pub fn torrent_add(&mut self, src: Source) {
        let (title, magnet) = match &src {
            Source::File(p) => (p.file_name().unwrap_or_default().to_string_lossy().into_owned(), false),
            Source::Magnet(_) => (tr("Magnet link").to_string(), true),
            Source::Bytes(_) => (tr("Torrent").to_string(), false),
        };
        let mut dests = vec![self.torrents.set.folder.clone()];
        dests.extend(self.pane().loc.local_path().map(|p| p.to_path_buf()).filter(|p| *p != dests[0]));
        let peek = self.torrent_engine().peek(src);
        self.overlay = Some(Overlay::Torrent(Box::new(AddDlg::new(peek, title, magnet, dests))));
    }

    pub fn tick_torrents(&mut self) {
        // (Not asked for a folder any more: back to what it was for.)
        if self.overlay.is_none() {
            self.overlay = self.torrents.adding.take().map(Overlay::Torrent);
        }
        let Some(e) = self.torrents.engine.as_mut() else { return };
        if let Some(Overlay::Torrent(d)) = &mut self.overlay {
            let before = d.ready();
            d.look(e);
            if d.ready() && !before {
                // On "Download": Enter again is enough.
                d.cursor = d.listing().len() + 1;
            }
        }
        if self.jobs.is_empty() {
            e.moves_over();
        }
        let (finished, failed) = e.take_news();
        for n in finished {
            self.say(format!("{}: {n}", tr("Downloaded")), false);
        }
        for f in failed {
            self.say(format!("{}: {f}", tr("Failed")), true);
        }
    }

    // ------------------------------------------------------------ the page

    pub fn torrents_key(&mut self, k: KeyEvent) {
        let a = match k.code {
            KeyCode::Up | KeyCode::Char('k') => Action::Up,
            KeyCode::Down | KeyCode::Char('j') => Action::Down,
            KeyCode::Home => Action::Home,
            KeyCode::End => Action::End,
            KeyCode::Enter | KeyCode::Char(' ') => Action::Accept,
            KeyCode::Char('m') | KeyCode::F(7) | KeyCode::Insert => Action::Select,
            KeyCode::F(9) | KeyCode::Menu => Action::Actions,
            KeyCode::F(10) => Action::Menu,
            KeyCode::Esc | KeyCode::Backspace | KeyCode::Char('q' | 't') => Action::Back,
            KeyCode::Delete | KeyCode::F(8) => return self.torrents_menu(2),
            _ => return,
        };
        self.torrents_action(a);
    }

    pub fn torrents_action(&mut self, a: Action) {
        let n = self.torrents.items().len();
        let c = &mut self.torrents.cursor;
        match a {
            Action::Up => *c = c.saturating_sub(1),
            Action::Down => *c = (*c + 1).min(n.saturating_sub(1)),
            Action::Home => *c = 0,
            Action::End => *c = n.saturating_sub(1),
            Action::Accept => self.run(Cmd::TorrentToggle),
            Action::Select => self.run(Cmd::TorrentMagnet),
            Action::Actions => self.torrents_menu(0),
            Action::Menu => self.app_menu(),
            Action::Back => self.torrents.shown = false,
            _ => {}
        }
    }

    fn torrents_menu(&mut self, cursor: usize) {
        let now = self.torrents.items();
        let mut items: Vec<(String, Cmd)> = Vec::new();
        let mut title = tr("Torrents").to_string();
        if let Some(t) = now.get(self.torrents.cursor) {
            title = fit(&t.name, 50);
            items.push((t.button().into(), Cmd::TorrentToggle));
            if t.state == State::Queued {
                items.push((tr("Pause").into(), Cmd::TorrentPause));
            }
            items.push((tr("Show in folder").into(), Cmd::TorrentReveal));
            items.push((tr("Remove from the list").into(), Cmd::TorrentRemove(t.id, false)));
            // (Its disk away: its files can't be reached.)
            if t.state != State::Away {
                items.push((tr("Remove with its files").into(), Cmd::TorrentRemove(t.id, true)));
            }
        }
        items.push((tr("Add a magnet link…").into(), Cmd::TorrentMagnet));
        items.push((tr("Close").into(), Cmd::Torrents));
        let cursor = cursor.min(items.len() - 1);
        self.overlay = Some(Overlay::Menu(Menu { title, items, cursor, top: 0, back: None }));
    }

    pub fn torrents_cmd(&mut self, cmd: Cmd) {
        let now = self.torrents.items();
        let here = now.get(self.torrents.cursor);
        match cmd {
            Cmd::Torrents => {
                self.torrents.shown = !self.torrents.shown;
                if self.torrents.shown {
                    self.torrent_engine();
                }
            }
            Cmd::TorrentMagnet => self.overlay = Some(Overlay::Ask(Ask { title: tr("Magnet link").into(), text: String::new(), for_: AskFor::Magnet })),
            Cmd::TorrentToggle => {
                if let (Some(t), Some(e)) = (here, &self.torrents.engine) {
                    e.toggle(t);
                }
            }
            Cmd::TorrentPause => {
                if let (Some(t), Some(e)) = (here, &self.torrents.engine) {
                    e.pause(t.id);
                }
            }
            Cmd::TorrentReveal => {
                let Some(t) = here else { return };
                let (dir, focus) = t.reveal();
                if !dir.exists() {
                    return self.say(format!("{}: {}", tr("Not found"), dir.display()), true);
                }
                self.torrents.shown = false;
                let hidden = self.hidden;
                self.pane_mut().go(Location::Local(dir), focus.as_deref(), hidden);
            }
            Cmd::TorrentRemove(id, files) => {
                if let Some(e) = &self.torrents.engine {
                    e.remove(id, files);
                }
            }
            _ => {}
        }
    }

    pub fn torrents_mouse(&mut self, m: MouseEvent) {
        let t = &mut self.torrents;
        let at = Position::new(m.column, m.row);
        match m.kind {
            MouseEventKind::ScrollUp => self.torrents_action(Action::Up),
            MouseEventKind::ScrollDown => self.torrents_action(Action::Down),
            MouseEventKind::Down(b) if t.area.contains(at) => {
                let i = t.top + (at.y - t.area.y) as usize / TALL;
                let there = i < t.items().len();
                if there {
                    t.cursor = i;
                }
                if b == MouseButton::Right {
                    self.torrents_menu(0);
                }
            }
            _ => {}
        }
    }

    // ------------------------------------------------------------ adding

    /// What was typed for a question of the torrents'.
    pub fn torrent_answer(&mut self, a: Ask) {
        let text = a.text.trim();
        if a.for_ == AskFor::Magnet {
            return match Source::parse(text) {
                Some(src) => self.torrent_add(src),
                None if text.is_empty() => {}
                None => self.say(tr("That's not a magnet link"), true),
            };
        }
        let Some(mut d) = self.torrents.adding.take() else { return };
        let p = match (text.strip_prefix('~'), dirs::home_dir()) {
            (Some(rest), Some(home)) if rest.is_empty() || rest.starts_with('/') => home.join(rest.trim_start_matches('/')),
            _ => text.into(),
        };
        if p.is_absolute() && std::fs::create_dir_all(&p).is_ok() {
            d.set_dest(p);
        } else if !text.is_empty() {
            self.say(format!("{}: {text}", tr("Not a folder")), true);
        }
        self.overlay = Some(Overlay::Torrent(d));
    }

    /// Rows of the window: where it goes, the files, "Download".
    pub fn torrent_add_action(&mut self, a: Action) {
        let Some(Overlay::Torrent(d)) = &mut self.overlay else { return };
        // (Nothing to choose yet, or ever: only to close.)
        if !d.ready() && a != Action::Back {
            return;
        }
        let list = d.listing();
        let (c, last) = (d.cursor, list.len() + 1);
        let node = c.checked_sub(1).and_then(|i| list.get(i).cloned());
        match a {
            Action::Up => d.cursor = c.saturating_sub(1),
            Action::Down => d.cursor = (c + 1).min(last),
            Action::Home => d.cursor = 0,
            Action::End => d.cursor = last,
            Action::Left | Action::Right if c == 0 => {
                let k = d.dests.len();
                d.dest = (d.dest + if a == Action::Right { 1 } else { k - 1 }) % k;
            }
            Action::Accept if c == 0 => {
                let text = d.dest_folder().display().to_string();
                if let Some(Overlay::Torrent(d)) = self.overlay.take() {
                    self.torrents.adding = Some(d);
                }
                self.overlay = Some(Overlay::Ask(Ask { title: tr("Save to").into(), text, for_: AskFor::TorrentFolder }));
            }
            Action::Accept if c == last => self.torrent_download(),
            Action::Menu => self.torrent_download(),
            Action::Actions => {
                let dir = d.dir.clone();
                d.toggle_dir(&dir);
            }
            Action::Accept | Action::Select | Action::Right => match node {
                Some(Node::File(i)) if a != Action::Right => d.toggle(i),
                Some(Node::Dir(p, _)) if a == Action::Select => d.toggle_dir(&p),
                Some(Node::Dir(p, _)) => d.open(p),
                Some(Node::Up) if a != Action::Right => d.up(),
                _ => {}
            },
            Action::Back | Action::Left if !d.dir.is_empty() => d.up(),
            Action::Back => {
                if let Some(e) = &self.torrents.engine {
                    e.forget_peek(d.peek);
                }
                self.overlay = None;
            }
            _ => {}
        }
    }

    fn torrent_download(&mut self) {
        if !matches!(&self.overlay, Some(Overlay::Torrent(d)) if d.ready() && d.chosen().0 > 0) {
            return;
        }
        let Some(Overlay::Torrent(d)) = self.overlay.take() else { return };
        d.download(self.torrent_engine());
        self.torrents.shown = true;
        self.torrents.cursor = self.torrents.items().len();
    }

    pub fn torrent_add_mouse(&mut self, m: MouseEvent) {
        let Some(r) = self.areas.over else { return };
        let Some(Overlay::Torrent(d)) = &mut self.overlay else { return };
        match m.kind {
            MouseEventKind::ScrollUp => self.torrent_add_action(Action::Up),
            MouseEventKind::ScrollDown => self.torrent_add_action(Action::Down),
            MouseEventKind::Down(MouseButton::Left) if d.ready() && r.contains(Position::new(m.column, m.row)) => {
                // The frame, the name, where to; the list; "Download".
                let (row, h) = (m.row - r.y, r.height);
                let i = d.scrolled.unwrap_or(0) + row.saturating_sub(3) as usize;
                let n = d.listing().len();
                d.cursor = match row {
                    2 => 0,
                    row if row + 2 == h => n + 1,
                    row if row >= 3 && row + 2 < h && i < n => i + 1,
                    _ => return,
                };
                self.torrent_add_action(Action::Accept);
            }
            _ => {}
        }
    }
}

// ---------------------------------------------------------------- drawing

/// The page: a line at the top, then each torrent in two.
pub fn draw(f: &mut Frame, app: &mut App, head: Rect, area: Rect) {
    let items = app.torrents.items();
    let trouble = app.torrents.engine.as_ref().and_then(|e| e.trouble());
    let t = &mut app.torrents;
    let (down, up) = items.iter().fold((0.0, 0.0), |(d, u), i| (d + i.down, u + i.up));
    let sum = if items.is_empty() { String::new() } else { format!("   ↓ {}  ↑ {}", speed(down), speed(up)) };
    f.render_widget(Clear, head);
    f.render_widget(Paragraph::new(format!(" {}{sum}", tr("Torrents"))).style(Style::new().bg(ACCENT).fg(Color::Black)), head);
    // A free line below the head.
    let area = Rect { y: area.y + 1, height: area.height.saturating_sub(1), ..area };
    t.area = area;
    let words = |f: &mut Frame, lines: Vec<Line<'static>>| {
        let p = Paragraph::new(lines).centered().wrap(ratatui::widgets::Wrap { trim: true });
        f.render_widget(p, Rect { y: area.y + area.height / 3, height: area.height - area.height / 3, ..area });
    };
    if let Some(e) = trouble {
        return words(f, vec![Line::styled(e, Style::new().fg(Color::Yellow))]);
    }
    if items.is_empty() {
        let hint = Line::styled(tr("Open a .torrent file in the panes, or add a magnet link."), Style::new().fg(Color::DarkGray));
        return words(f, vec![Line::from(tr("No torrents yet")), hint]);
    }
    t.cursor = t.cursor.min(items.len() - 1);
    let fits = (area.height as usize / TALL).max(1);
    t.top = t.top.min(items.len().saturating_sub(fits)).clamp((t.cursor + 1).saturating_sub(fits), t.cursor);
    let w = area.width as usize;
    let bar = (w / 5).clamp(6, 24);
    let mut lines = Vec::new();
    for (i, it) in items.iter().enumerate().skip(t.top).take(fits) {
        let name = format!(" {:<1$}", fit(&it.name, w.saturating_sub(2)), w);
        lines.push(Line::styled(name, if i == t.cursor { Style::new().bg(ACCENT).fg(Color::Black) } else { Style::new().add_modifier(Modifier::BOLD) }));
        let full = (it.fraction() * bar as f32) as usize;
        let colour = match it.state {
            State::Error(_) | State::Away => Color::Red,
            _ if it.finished() => Color::Green,
            State::Paused | State::Queued => Color::DarkGray,
            _ => ACCENT,
        };
        lines.push(Line::from(vec![
            Span::styled(format!(" {}", "█".repeat(full)), Style::new().fg(colour)),
            Span::styled("─".repeat(bar - full), Style::new().fg(Color::DarkGray)),
            Span::raw(format!("  {}", fit(&state_line(it), w.saturating_sub(bar + 4)))),
        ]));
    }
    f.render_widget(Paragraph::new(lines), area);
}

pub fn draw_add(f: &mut Frame, d: &mut AddDlg) -> Rect {
    let full = f.area();
    let list = d.listing();
    let w = full.width.saturating_sub(4).min(90);
    let room = (w as usize).saturating_sub(4);
    let wrong: Vec<String> = d.error.iter().flat_map(|e| e.chars().collect::<Vec<_>>().chunks(room.max(1)).map(|c| c.iter().collect()).collect::<Vec<_>>()).collect();
    let r = centered(full, w, if d.ready() { list.len() as u16 + 5 } else { 3 + wrong.len().max(1) as u16 });
    let on = |i: usize| if i == d.cursor { Style::new().bg(ACCENT).fg(Color::Black) } else { Style::new() };
    let row = |left: String, right: String, st: Style| {
        let left = fit(&left, room.saturating_sub(right.chars().count() + 1));
        let gap = " ".repeat(room.saturating_sub(unicode_width::UnicodeWidthStr::width(left.as_str()) + right.chars().count()));
        Line::styled(format!(" {left}{gap}{right} "), st)
    };
    let mut lines = Vec::new();
    if d.error.is_some() {
        lines.push(row(d.title.clone(), String::new(), Style::new()));
        lines.extend(wrong.into_iter().map(|e| row(e, String::new(), Style::new().fg(Color::Red))));
    } else if !d.ready() {
        lines.push(row(d.title.clone(), String::new(), Style::new()));
        lines.push(row(if d.magnet { tr("Looking for peers that have its list of files…") } else { tr("Reading it…") }.into(), String::new(), Style::new().fg(Color::DarkGray)));
    } else {
        let (n, size) = d.chosen();
        lines.push(row(d.name.clone(), String::new(), Style::new().add_modifier(Modifier::BOLD)));
        let many = if d.dests.len() > 1 { "◄ ►" } else { "" };
        lines.push(row(format!("{}: {}", tr("Save to"), d.dest_folder().display()), many.into(), on(0)));
        let fits = (r.height as usize).saturating_sub(5).max(1);
        let c = d.cursor.saturating_sub(1).min(list.len().saturating_sub(1));
        let top = d.scrolled.unwrap_or(0).min(list.len().saturating_sub(fits)).clamp((c + 1).saturating_sub(fits), c);
        for (i, node) in list.iter().enumerate().skip(top).take(fits) {
            let (left, right) = match node {
                Node::Up => ("..".into(), String::new()),
                Node::Dir(p, name) => {
                    let (t, _, size) = d.dir_state(p);
                    let mark = match t {
                        Ticked::All => "✓",
                        Ticked::Some => "~",
                        Ticked::None => " ",
                    };
                    (format!("[{mark}] {name}/"), human_size(size))
                }
                Node::File(k) => {
                    let (path, size, on) = &d.files[*k];
                    (format!("[{}] {}", if *on { "✓" } else { " " }, path.rsplit('/').next().unwrap_or(path)), human_size(*size))
                }
            };
            lines.push(row(left, right, on(i + 1)));
        }
        lines.push(row(format!("{} · {}", tr("Download"), polka_core::i18n::trn("%n files", n)), human_size(size), on(list.len() + 1)));
        d.scrolled = Some(top);
    }
    f.render_widget(Clear, r);
    let block = Block::bordered().border_type(BorderType::Rounded).title(tr("Download a torrent")).border_style(Style::new().fg(ACCENT));
    f.render_widget(Paragraph::new(lines).block(block), r);
    r
}
