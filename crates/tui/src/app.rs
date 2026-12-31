//! What the terminal Polka is doing, and what keys, the mouse and the
//! gamepad do to it. Drawn by `ui`; nothing here touches the terminal.

use std::sync::Arc;
use std::time::{Duration, Instant};

use polka_core::i18n::tr;
use polka_core::input::{Action, Input};
use polka_core::measure::{self, Measure};
use polka_core::ops::{self, Conflict, Job, Op};
use polka_core::vfs::{self, Location};
use ratatui::crossterm::event::{Event, KeyCode, KeyEvent, KeyEventKind, KeyModifiers, MouseButton, MouseEvent, MouseEventKind};
use ratatui::layout::{Position, Rect};

use crate::icons::{Icons, Mode};
use crate::pane::Pane;
use crate::torrents::Torrents;
use crate::view::{self, Out, Viewer, What};

/// What the app is told.
pub enum Ev {
    Term(Event),
    Pad(Input),
    /// Time passes (jobs going on, folders changing).
    Tick,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Cmd {
    Open,
    /// In the program the desktop has for it.
    OpenOutside,
    ViewText,
    Properties,
    Find,
    Settings(usize),
    Choose(Pref),
    Set(Pref, Option<String>),
    Copy,
    Cut,
    Paste,
    /// Paste with this answer to names already there.
    PasteAs(Conflict),
    Rename,
    NewFolder,
    Trash,
    Delete,
    /// Asked again, sure.
    DeleteNow,
    SelectAll,
    ToggleHidden,
    ToggleDual,
    /// A list, or tiles with big icons.
    ToggleTiles,
    /// Icons of the tiles bigger or smaller.
    IconSize(i16),
    NewTab,
    CloseTab,
    Refresh,
    Cancel,
    Quit,
    /// The page, or the panes again.
    Torrents,
    TorrentMagnet,
    TorrentToggle,
    TorrentPause,
    TorrentReveal,
    TorrentRemove(usize, bool),
}

pub struct Menu {
    pub title: String,
    pub items: Vec<(String, Cmd)>,
    pub cursor: usize,
    /// The first item seen, when they don't all fit.
    pub top: usize,
    /// Where Back goes (else the menu closes).
    pub back: Option<Cmd>,
}

/// What can be chosen here; None: as in the window's settings.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Prefs {
    pub language: Option<String>,
    pub icon_theme: Option<String>,
    pub folder_color: Option<String>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Pref {
    Language,
    IconTheme,
    FolderColor,
}

impl Prefs {
    pub fn get(&mut self, p: Pref) -> &mut Option<String> {
        match p {
            Pref::Language => &mut self.language,
            Pref::IconTheme => &mut self.icon_theme,
            Pref::FolderColor => &mut self.folder_color,
        }
    }
}

/// A line of text asked for.
pub struct Ask {
    pub title: String,
    pub text: String,
    pub for_: AskFor,
}

#[derive(Clone, Debug, PartialEq)]
pub enum AskFor {
    Rename(String),
    NewFolder,
    Find,
    Magnet,
    /// Where the torrent being added goes.
    TorrentFolder,
}

/// Facts about the chosen, and what is being counted.
pub struct Props {
    pub rows: Vec<(String, String)>,
    pub total: Arc<Measure>,
    /// Its contents are counted too.
    pub inside: bool,
}

pub enum Overlay {
    Props(Props),
    Menu(Menu),
    Ask(Ask),
    Torrent(Box<polka_core::torrents::AddDlg>),
}

pub struct Tab {
    pub panes: [Pane; 2],
}

/// The mouse pulling a frame over rows of a pane.
#[derive(Clone, Copy, Debug)]
pub struct Band {
    pub side: usize,
    pub from: Position,
    pub to: Position,
}

impl Band {
    pub fn rect(&self) -> Rect {
        let (a, b) = (self.from, self.to);
        Rect::new(a.x.min(b.x), a.y.min(b.y), a.x.abs_diff(b.x) + 1, a.y.abs_diff(b.y) + 1)
    }
}

/// Where things were drawn (the mouse finds them there).
#[derive(Default, Clone)]
pub struct Areas {
    pub lists: [Rect; 2],
    pub tabs: Vec<(Rect, usize)>,
    pub menu: Option<Rect>,
    /// The menu or the question, over everything.
    pub over: Option<Rect>,
}

pub struct App {
    pub tabs: Vec<Tab>,
    pub tab: usize,
    pub dual: bool,
    /// The pane in use (0 left, 1 right).
    pub side: usize,
    pub hidden: bool,
    pub tiles: bool,
    /// How many rows a tile's icon takes.
    pub icon_rows: u16,
    pub icons: Icons,
    /// Copied or cut (true) items.
    pub clip: Option<(Vec<Location>, bool)>,
    pub jobs: Vec<Arc<Job>>,
    pub overlay: Option<Overlay>,
    pub viewer: Option<Viewer>,
    pub torrents: Torrents,
    /// Said lately: (text, an error).
    pub msg: Option<(String, bool, Instant)>,
    pub quit: bool,
    pub prefs: Prefs,
    /// The window's.
    pub window: Prefs,
    /// Other programs' windows can be shown.
    pub desktop: bool,
    pub band: Option<Band>,
    pub areas: Areas,
    last_click: Option<(Instant, usize, usize)>,
    pub wake: Arc<dyn Fn() + Send + Sync>,
    last_look: Instant,
}

impl App {
    pub fn new(start: Location, wake: Arc<dyn Fn() + Send + Sync>) -> Self {
        let other = dirs::home_dir().map(Location::Local).unwrap_or_else(|| start.clone());
        let hidden = false;
        let tab = Tab { panes: [Pane::new(start, hidden), Pane::new(other, hidden)] };
        App {
            tabs: vec![tab],
            tab: 0,
            dual: false,
            side: 0,
            hidden,
            tiles: false,
            icon_rows: 4,
            icons: Icons::new(Mode::Off, (8, 16), [0; 3], None, None, wake.clone()),
            clip: None,
            jobs: Vec::new(),
            overlay: None,
            viewer: None,
            torrents: Torrents::new(&Default::default()),
            msg: None,
            quit: false,
            prefs: Prefs::default(),
            window: Prefs::default(),
            desktop: true,
            band: None,
            areas: Areas::default(),
            last_click: None,
            wake,
            last_look: Instant::now(),
        }
    }

    pub fn pane(&self) -> &Pane {
        &self.tabs[self.tab].panes[self.side]
    }

    pub fn pane_mut(&mut self) -> &mut Pane {
        &mut self.tabs[self.tab].panes[self.side]
    }

    pub fn other(&self) -> &Pane {
        &self.tabs[self.tab].panes[1 - self.side]
    }

    pub fn say(&mut self, text: impl Into<String>, error: bool) {
        self.msg = Some((text.into(), error, Instant::now()));
    }

    pub fn handle(&mut self, ev: Ev) {
        match ev {
            Ev::Term(Event::Key(k)) if k.kind != KeyEventKind::Release => self.key(k),
            Ev::Term(Event::Mouse(m)) => self.mouse(m),
            Ev::Term(Event::Paste(s)) => self.pasted(&s),
            Ev::Pad(Input::Press(a) | Input::StickPress(a)) => self.action(a),
            Ev::Term(Event::Resize(..)) => self.icons.resized(crate::probe::cell()),
            Ev::Tick => self.tick(),
            _ => {}
        }
    }

    // ------------------------------------------------------------ time

    fn tick(&mut self) {
        let before = self.jobs.len();
        let finished: Vec<Arc<Job>> = self.jobs.iter().filter(|j| j.finished_at.lock().unwrap().is_some()).cloned().collect();
        self.jobs.retain(|j| j.finished_at.lock().unwrap().is_none());
        for j in finished {
            // Torrents whose files were moved go on from there.
            if let (Some((step, _)), Some(e)) = (j.history.lock().unwrap().take(), &mut self.torrents.engine) {
                e.moved(&step.moved);
            }
            match j.result.lock().unwrap().clone() {
                Some(Err(e)) if !j.cancel.load(std::sync::atomic::Ordering::Relaxed) => self.say(format!("{}: {e}", j.label), true),
                _ => {
                    if let Some(n) = j.note.lock().unwrap().clone() {
                        self.say(n, false);
                    }
                }
            }
        }
        // (After the jobs: a move that ended has moved its torrents.)
        self.tick_torrents();
        // Folders changed (by a job, or by someone else).
        if self.jobs.len() != before || self.last_look.elapsed() > Duration::from_secs(1) {
            self.last_look = Instant::now();
            let hidden = self.hidden;
            for p in self.tabs[self.tab].panes.iter_mut() {
                p.refresh_if_changed(hidden);
            }
        }
        if self.msg.as_ref().is_some_and(|m| m.2.elapsed() > Duration::from_secs(6)) {
            self.msg = None;
        }
    }

    // ------------------------------------------------------------ input

    /// Text from the terminal's own paste (Shift+Insert, Ctrl+Shift+V): into
    /// a line being typed; in the panes it's the files' paste, as most
    /// terminals keep Shift+Insert to themselves.
    fn pasted(&mut self, s: &str) {
        if let Some(Overlay::Ask(a)) = &mut self.overlay {
            a.text.extend(s.trim().chars().map(|c| if c.is_control() { ' ' } else { c }));
        } else if self.overlay.is_none() && self.viewer.is_none() && !self.torrents.shown {
            self.run(Cmd::Paste);
        }
    }

    fn key(&mut self, mut k: KeyEvent) {
        // The older copy and paste.
        if k.code == KeyCode::Insert && matches!(k.modifiers, KeyModifiers::CONTROL | KeyModifiers::SHIFT) {
            k.code = KeyCode::Char(if k.modifiers == KeyModifiers::CONTROL { 'c' } else { 'v' });
            k.modifiers = KeyModifiers::CONTROL;
        }
        let ctrl = k.modifiers.contains(KeyModifiers::CONTROL);
        if let Some(Overlay::Ask(a)) = &mut self.overlay {
            match k.code {
                KeyCode::Esc => self.overlay = None,
                KeyCode::Enter => self.answer(),
                KeyCode::Backspace => {
                    a.text.pop();
                }
                KeyCode::Char(c) if !ctrl => a.text.push(c),
                _ => {}
            }
            return;
        }
        if self.viewer.is_some() && self.overlay.is_none() {
            return self.viewer_key(k);
        }
        if self.torrents.shown && self.overlay.is_none() {
            return self.torrents_key(k);
        }
        let a = match k.code {
            KeyCode::Up | KeyCode::Char('k') if !ctrl => Some(Action::Up),
            KeyCode::Down | KeyCode::Char('j') if !ctrl => Some(Action::Down),
            KeyCode::Left => Some(Action::Left),
            KeyCode::Right => Some(Action::Right),
            KeyCode::Enter if k.modifiers.contains(KeyModifiers::ALT) => None,
            KeyCode::Enter => Some(Action::Accept),
            KeyCode::Backspace | KeyCode::Esc => Some(Action::Back),
            KeyCode::Char(' ') | KeyCode::Insert => Some(Action::Select),
            KeyCode::Home => Some(Action::Home),
            KeyCode::End => Some(Action::End),
            _ => None,
        };
        if let Some(a) = a {
            return self.action(a);
        }
        let cmd = match (k.code, ctrl) {
            (KeyCode::Tab, _) => {
                if self.overlay.is_none() {
                    self.switch_side();
                }
                return;
            }
            (KeyCode::Enter, _) => Cmd::Properties,
            (KeyCode::PageUp, true) => return self.step_tab(-1),
            (KeyCode::PageDown, true) => return self.step_tab(1),
            (KeyCode::PageUp, false) => return self.page(-1),
            (KeyCode::PageDown, false) => return self.page(1),
            (KeyCode::Char('i'), false) => Cmd::Properties,
            (KeyCode::Char('o'), false) => Cmd::OpenOutside,
            (KeyCode::Char('c'), true) => Cmd::Copy,
            (KeyCode::Char('x'), true) => Cmd::Cut,
            (KeyCode::Char('v'), true) => Cmd::Paste,
            (KeyCode::Char('a'), true) => Cmd::SelectAll,
            (KeyCode::Char('h'), true) | (KeyCode::Char('.'), false) => Cmd::ToggleHidden,
            (KeyCode::Char('t'), true) => Cmd::NewTab,
            (KeyCode::Char('w'), true) => Cmd::CloseTab,
            (KeyCode::Char('r'), true) => Cmd::Refresh,
            (KeyCode::Char('q'), _) => Cmd::Quit,
            (KeyCode::Char('t'), false) => Cmd::Torrents,
            (KeyCode::F(2), _) => Cmd::Rename,
            (KeyCode::F(3), _) => Cmd::ToggleDual,
            (KeyCode::F(4) | KeyCode::Char('v'), false) => Cmd::ToggleTiles,
            (KeyCode::Char('+' | '='), _) => Cmd::IconSize(1),
            (KeyCode::Char('-'), _) => Cmd::IconSize(-1),
            (KeyCode::F(5), _) => return self.copy_to_other(false),
            (KeyCode::F(6), _) => return self.copy_to_other(true),
            (KeyCode::F(7), _) => Cmd::NewFolder,
            (KeyCode::F(8) | KeyCode::Delete, _) if k.modifiers.contains(KeyModifiers::SHIFT) => Cmd::Delete,
            (KeyCode::F(8) | KeyCode::Delete, _) => Cmd::Trash,
            (KeyCode::F(9) | KeyCode::Menu, _) => return self.action(Action::Actions),
            (KeyCode::F(10), _) => return self.action(Action::Menu),
            _ => return,
        };
        if self.overlay.is_none() {
            self.run(cmd);
        }
    }

    /// A gamepad button (or the key standing for it).
    pub fn action(&mut self, a: Action) {
        if let Some(Overlay::Menu(m)) = &mut self.overlay {
            match a {
                Action::Up => m.cursor = m.cursor.saturating_sub(1),
                Action::Down => m.cursor = (m.cursor + 1).min(m.items.len().saturating_sub(1)),
                Action::Accept => {
                    let cmd = m.items.get(m.cursor).map(|i| i.1.clone());
                    self.overlay = None;
                    if let Some(c) = cmd {
                        self.run(c);
                    }
                }
                Action::Home => m.cursor = 0,
                Action::End => m.cursor = m.items.len().saturating_sub(1),
                Action::Back => match m.back.take() {
                    Some(c) => self.run(c),
                    None => self.overlay = None,
                },
                Action::Actions | Action::Menu => self.overlay = None,
                _ => {}
            }
            return;
        }
        if let Some(Overlay::Torrent(_)) = &self.overlay {
            return self.torrent_add_action(a);
        }
        if let Some(o) = &self.overlay {
            if a == Action::Back || (a == Action::Accept && matches!(o, Overlay::Props(_))) {
                self.overlay = None;
            }
            return;
        }
        if let Some(v) = &mut self.viewer {
            match v.action(a) {
                Out::Stay => {}
                Out::Close => self.viewer = None,
                Out::Moved(name) => {
                    let p = self.pane_mut();
                    if let Some(i) = p.entries.iter().position(|e| e.name == name) {
                        p.cursor = i;
                    }
                }
            }
            return;
        }
        if self.torrents.shown {
            return self.torrents_action(a);
        }
        let hidden = self.hidden;
        match a {
            Action::Up => self.pane_mut().move_row(-1),
            Action::Down => self.pane_mut().move_row(1),
            Action::Home => self.pane_mut().cursor = 0,
            Action::End => {
                let p = self.pane_mut();
                p.cursor = p.entries.len().saturating_sub(1);
            }
            Action::Accept => self.run(Cmd::Open),
            Action::Back => {
                if !self.pane().selected.is_empty() {
                    self.pane_mut().selected.clear();
                } else {
                    self.pane_mut().up(hidden);
                }
            }
            Action::Select => {
                let Some(name) = self.pane().current().map(|e| e.name.clone()) else { return };
                let p = self.pane_mut();
                p.toggle(&name);
                p.move_cursor(1);
            }
            // Tiles: along the row, over its edge into the other pane.
            Action::Left | Action::Right if self.pane().cols > 1 => {
                let p = self.pane();
                let (col, last) = (p.cursor % p.cols, p.cursor + 1 >= p.entries.len());
                let out = if a == Action::Left { col == 0 && self.side == 1 } else { (col + 1 == p.cols || last) && self.side == 0 };
                if self.dual && out {
                    self.side = 1 - self.side;
                } else {
                    self.pane_mut().move_cursor(if a == Action::Left { -1 } else { 1 });
                }
            }
            // Two panes: ← → go between them; one: up a level and in.
            Action::Left if self.dual && self.side == 1 => self.side = 0,
            Action::Right if self.dual && self.side == 0 => self.side = 1,
            Action::Left => {
                self.pane_mut().up(hidden);
            }
            Action::Right => {
                if self.pane().current().is_some_and(|e| e.is_dir) {
                    self.run(Cmd::Open);
                }
            }
            Action::LeftTrigger if self.dual => self.side = 0,
            Action::RightTrigger if self.dual => self.side = 1,
            Action::PrevTab => self.step_tab(-1),
            Action::NextTab => self.step_tab(1),
            Action::View => self.run(Cmd::ToggleDual),
            Action::Actions => self.actions_menu(),
            Action::Menu => self.app_menu(),
            _ => {}
        }
    }

    /// Keys while a file is shown.
    fn viewer_key(&mut self, k: KeyEvent) {
        let Some(v) = &mut self.viewer else { return };
        let ctrl = k.modifiers.contains(KeyModifiers::CONTROL);
        match (&mut v.what, k.code) {
            (_, KeyCode::Char('q') | KeyCode::Esc | KeyCode::Backspace) => self.viewer = None,
            (_, KeyCode::Char('i')) => self.run(Cmd::Properties),
            (_, KeyCode::Char('o')) => self.run(Cmd::OpenOutside),
            (What::Text(_), KeyCode::Char('/') | KeyCode::F(7)) => self.run(Cmd::Find),
            (What::Text(_), KeyCode::Char('f')) if ctrl => self.run(Cmd::Find),
            (What::Text(t), KeyCode::Char('n')) => t.next(1),
            (What::Text(t), KeyCode::Char('N')) => t.next(-1),
            (What::Text(t), KeyCode::Char('w')) => t.wrap = !t.wrap,
            (What::Image(_), KeyCode::Char(' ')) => self.action(Action::NextTab),
            (What::Image(v), KeyCode::Char('+' | '=')) => v.zoom_by(1.25),
            (What::Image(v), KeyCode::Char('-')) => v.zoom_by(0.8),
            (What::Image(_), KeyCode::Char('0')) => self.action(Action::Home),
            (What::Image(_), KeyCode::Char('1')) => self.action(Action::Accept),
            (What::Image(_), KeyCode::PageUp) => self.action(Action::PrevTab),
            (What::Image(_), KeyCode::PageDown) => self.action(Action::NextTab),
            (_, KeyCode::PageUp) => self.action(Action::LeftTrigger),
            (_, KeyCode::PageDown | KeyCode::Char(' ')) => self.action(Action::RightTrigger),
            (_, KeyCode::Up | KeyCode::Char('k')) => self.action(Action::Up),
            (_, KeyCode::Down | KeyCode::Char('j')) => self.action(Action::Down),
            (_, KeyCode::Left) => self.action(Action::Left),
            (_, KeyCode::Right) => self.action(Action::Right),
            (_, KeyCode::Home) => self.action(Action::Home),
            (_, KeyCode::End) => self.action(Action::End),
            (_, KeyCode::Enter) => self.action(Action::Accept),
            _ => {}
        }
    }

    fn page(&mut self, d: isize) {
        let rows = self.pane().rows.max(2) as isize - 1;
        let cols = self.pane().cols as isize;
        self.pane_mut().move_cursor(d * rows * cols);
    }

    fn switch_side(&mut self) {
        if self.dual {
            self.side = 1 - self.side;
        }
    }

    fn step_tab(&mut self, d: isize) {
        let n = self.tabs.len() as isize;
        self.tab = (self.tab as isize + d).rem_euclid(n) as usize;
    }

    // ------------------------------------------------------------ the mouse

    fn mouse(&mut self, m: MouseEvent) {
        let at = Position::new(m.column, m.row);
        if let Some(Overlay::Menu(menu)) = &mut self.overlay {
            if let MouseEventKind::Down(MouseButton::Left) = m.kind {
                let inside = self.areas.menu.filter(|r| r.contains(at));
                let Some(r) = inside else {
                    self.overlay = None;
                    return;
                };
                // (Inside its frame: one row per item.)
                let row = at.y.saturating_sub(r.y + 1) as usize + menu.top;
                if at.y > r.y && at.y + 1 < r.bottom() && row < menu.items.len() {
                    menu.cursor = row;
                    self.action(Action::Accept);
                }
            }
            return;
        }
        if let Some(Overlay::Torrent(_)) = &self.overlay {
            return self.torrent_add_mouse(m);
        }
        if self.overlay.is_some() {
            if matches!(self.overlay, Some(Overlay::Props(_))) && matches!(m.kind, MouseEventKind::Down(_)) {
                self.overlay = None;
            }
            return;
        }
        if let Some(v) = &mut self.viewer {
            match (&mut v.what, m.kind) {
                (What::Text(t), MouseEventKind::ScrollUp) => t.wheel(-3),
                (What::Text(t), MouseEventKind::ScrollDown) => t.wheel(3),
                (What::Image(v), MouseEventKind::ScrollUp) => v.zoom_by(1.25),
                (What::Image(v), MouseEventKind::ScrollDown) => v.zoom_by(0.8),
                (_, MouseEventKind::Down(MouseButton::Right)) => self.viewer = None,
                _ => {}
            }
            return;
        }
        if self.torrents.shown {
            return self.torrents_mouse(m);
        }
        let side = (0..2).find(|&s| (s == 0 || self.dual) && self.areas.lists[s].contains(at));
        match m.kind {
            MouseEventKind::Down(MouseButton::Left) => {
                if let Some(&(_, t)) = self.areas.tabs.iter().find(|(r, _)| r.contains(at)) {
                    self.tab = t;
                    return;
                }
                let Some(side) = side else { return };
                self.side = side;
                let row = self.entry_at(side, at);
                let ctrl = m.modifiers.contains(KeyModifiers::CONTROL);
                match row {
                    Some(i) => {
                        let p = self.pane_mut();
                        p.cursor = i;
                        let name = p.entries[i].name.clone();
                        if ctrl {
                            p.toggle(&name);
                        }
                        let double = self.last_click.is_some_and(|(t, s, r)| s == side && r == i && t.elapsed() < Duration::from_millis(400));
                        self.last_click = Some((Instant::now(), side, i));
                        if double && !ctrl {
                            self.last_click = None;
                            self.run(Cmd::Open);
                        }
                    }
                    None => {
                        if !ctrl {
                            self.pane_mut().selected.clear();
                        }
                    }
                }
                // A frame may be pulled from here.
                self.band = Some(Band { side, from: at, to: at });
            }
            MouseEventKind::Drag(MouseButton::Left) => {
                if let Some(b) = &mut self.band {
                    let r = self.areas.lists[b.side];
                    b.to = Position::new(at.x.clamp(r.x, r.right().saturating_sub(1)), at.y.clamp(r.y, r.bottom().saturating_sub(1)));
                    let b = *b;
                    self.band_select(b);
                }
            }
            MouseEventKind::Up(MouseButton::Left) => self.band = None,
            MouseEventKind::Down(MouseButton::Right) => {
                if let Some(side) = side {
                    self.side = side;
                    if let Some(i) = self.entry_at(side, at) {
                        let p = self.pane_mut();
                        if !p.selected.contains(&p.entries[i].name) {
                            p.selected.clear();
                        }
                        p.cursor = i;
                    }
                    self.actions_menu();
                }
            }
            MouseEventKind::ScrollUp => self.scroll(side, -3),
            MouseEventKind::ScrollDown => self.scroll(side, 3),
            _ => {}
        }
    }

    fn scroll(&mut self, side: Option<usize>, d: isize) {
        if let Some(s) = side {
            let p = &mut self.tabs[self.tab].panes[s];
            if p.cols > 1 { p.move_row(d.signum()) } else { p.move_cursor(d) }
        }
    }

    /// The entry at a place on the screen.
    fn entry_at(&self, side: usize, at: Position) -> Option<usize> {
        let r = self.areas.lists[side];
        let p = &self.tabs[self.tab].panes[side];
        (p.top..p.entries.len()).map_while(|i| Some((i, p.spot(i, r)?))).find(|(_, s)| s.contains(at)).map(|(i, _)| i)
    }

    /// What the frame touches is chosen (only that, once it's bigger than
    /// a click).
    fn band_select(&mut self, b: Band) {
        if b.from == b.to {
            return;
        }
        let r = self.areas.lists[b.side];
        let p = &mut self.tabs[self.tab].panes[b.side];
        let frame = b.rect();
        let hit: Vec<usize> = (p.top..p.entries.len()).map_while(|i| Some((i, p.spot(i, r)?))).filter(|(_, s)| s.intersects(frame)).map(|(i, _)| i).collect();
        p.selected = hit.iter().map(|&i| p.entries[i].name.clone()).collect();
        if let (Some(&first), Some(&last)) = (hit.first(), hit.last()) {
            p.cursor = if b.to.y >= b.from.y { last } else { first };
        }
    }

    // ------------------------------------------------------------ menus

    fn actions_menu(&mut self) {
        let p = self.pane();
        let any = !p.targets().is_empty();
        let mut items: Vec<(String, Cmd)> = Vec::new();
        if any {
            items.push((tr("Open").into(), Cmd::Open));
            if p.current().is_some_and(|e| !e.is_dir) {
                items.push((tr("View as text").into(), Cmd::ViewText));
                items.push((tr("Open in another app").into(), Cmd::OpenOutside));
            }
            items.push((tr("Copy").into(), Cmd::Copy));
            items.push((tr("Cut").into(), Cmd::Cut));
        }
        if self.clip.is_some() {
            items.push((tr("Paste").into(), Cmd::Paste));
        }
        if any {
            items.push((tr("Rename").into(), Cmd::Rename));
        }
        items.push((tr("New folder").into(), Cmd::NewFolder));
        if any {
            items.push((tr("Move to trash").into(), Cmd::Trash));
            items.push((tr("Delete permanently").into(), Cmd::Delete));
        }
        items.push((tr("Select all").into(), Cmd::SelectAll));
        if any {
            items.push((tr("Properties").into(), Cmd::Properties));
        }
        let title = match p.targets().as_slice() {
            [one] => one.name.clone(),
            [] => p.loc.title(),
            many => format!("{} · {}", p.loc.title(), many.len()),
        };
        self.overlay = Some(Overlay::Menu(Menu { title, items, cursor: 0, top: 0, back: None }));
    }

    pub fn app_menu(&mut self) {
        let items = vec![
            (tr("New tab").into(), Cmd::NewTab),
            (tr("Close tab").into(), Cmd::CloseTab),
            (checked(tr("Dual pane"), self.dual), Cmd::ToggleDual),
            (checked(tr("Tiles"), self.tiles), Cmd::ToggleTiles),
            (checked(tr("Show hidden files"), self.hidden), Cmd::ToggleHidden),
            (tr("Refresh").into(), Cmd::Refresh),
            (checked(tr("Torrents"), self.torrents.shown), Cmd::Torrents),
            (tr("Settings").into(), Cmd::Settings(0)),
            (tr("Quit").into(), Cmd::Quit),
        ];
        self.overlay = Some(Overlay::Menu(Menu { title: "Polka".into(), items, cursor: 0, top: 0, back: None }));
    }

    fn settings(&mut self, cursor: usize) {
        let value = |v: &Option<String>| v.clone().unwrap_or_else(|| tr("Default").into());
        let lang = self.prefs.language.as_ref().and_then(|c| polka_core::i18n::LANGUAGES.iter().find(|l| l.0 == c)).map(|l| l.1.to_string());
        let theme = self.prefs.icon_theme.as_ref().map(|id| polka_core::icontheme::installed_themes().into_iter().find(|t| t.id == *id).map_or(id.clone(), |t| t.name));
        let items = vec![
            (format!("{}: {}", tr("Language"), value(&lang)), Cmd::Choose(Pref::Language)),
            (format!("{}: {}", tr("Icon theme"), value(&theme)), Cmd::Choose(Pref::IconTheme)),
            (format!("{}: {}", tr("Folder color"), value(&self.prefs.folder_color)), Cmd::Choose(Pref::FolderColor)),
        ];
        self.overlay = Some(Overlay::Menu(Menu { title: tr("Settings").into(), items, cursor, top: 0, back: None }));
    }

    /// The values of one setting; the first leaves it to the window.
    fn choose(&mut self, p: Pref) {
        let (title, all): (_, Vec<(String, String)>) = match p {
            Pref::Language => (tr("Language"), polka_core::i18n::LANGUAGES.iter().map(|l| (l.0.into(), l.1.into())).collect()),
            Pref::IconTheme => (tr("Icon theme"), polka_core::icontheme::installed_themes().into_iter().map(|t| (t.id, t.name)).collect()),
            Pref::FolderColor => (tr("Folder color"), polka_core::icontheme::place_icons_in(self.icons.theme()).into_iter().filter_map(|g| g.color).map(|c| (c.clone(), c)).collect()),
        };
        let now = self.prefs.get(p).clone();
        let cursor = all.iter().position(|v| Some(&v.0) == now.as_ref()).map_or(0, |i| i + 1);
        let items = std::iter::once((None, tr("Default").to_string())).chain(all.into_iter().map(|(id, name)| (Some(id), name))).map(|(id, name)| (checked(&name, id == now), Cmd::Set(p, id))).collect();
        self.overlay = Some(Overlay::Menu(Menu { title: title.into(), items, cursor, top: 0, back: Some(Cmd::Settings(p as usize)) }));
    }

    /// The settings as they are now, put to use.
    pub fn use_prefs(&mut self) {
        let of = |mine: &Option<String>, window: &Option<String>| mine.clone().or_else(|| window.clone());
        polka_core::i18n::set(of(&self.prefs.language, &self.window.language).as_deref());
        // No letters for the language: better English than question marks.
        if self.icons.missing(tr("New folder")) {
            polka_core::i18n::set(Some("en"));
        }
        self.icons.set_look(of(&self.prefs.icon_theme, &self.window.icon_theme), of(&self.prefs.folder_color, &self.window.folder_color));
    }

    // ------------------------------------------------------------ commands

    pub fn run(&mut self, cmd: Cmd) {
        let hidden = self.hidden;
        match cmd {
            Cmd::Open => self.open(),
            Cmd::OpenOutside => {
                if let Some(p) = self.current_file() {
                    self.launch(&p);
                }
            }
            Cmd::ViewText => {
                if let Some(p) = self.current_file() {
                    self.view(view::Kind::Text, &p);
                }
            }
            Cmd::Torrents | Cmd::TorrentMagnet | Cmd::TorrentToggle | Cmd::TorrentPause | Cmd::TorrentReveal | Cmd::TorrentRemove(..) => self.torrents_cmd(cmd),
            Cmd::Settings(at) => self.settings(at),
            Cmd::Choose(p) => self.choose(p),
            Cmd::Set(p, v) => {
                *self.prefs.get(p) = v;
                self.use_prefs();
                self.settings(p as usize);
            }
            Cmd::Properties => self.properties(),
            Cmd::Find => {
                if let Some(Viewer { what: What::Text(t), .. }) = &self.viewer {
                    self.overlay = Some(Overlay::Ask(Ask { title: tr("Find").into(), text: t.query.clone(), for_: AskFor::Find }));
                }
            }
            Cmd::Copy | Cmd::Cut => {
                let items = self.pane().target_locs();
                if items.is_empty() {
                    return;
                }
                let n = items.len();
                self.clip = Some((items, cmd == Cmd::Cut));
                self.say(format!("{}: {n}", if cmd == Cmd::Cut { tr("Cut") } else { tr("Copied") }), false);
            }
            Cmd::Paste => {
                let Some((items, _)) = &self.clip else { return };
                let Some(dest) = self.pane().loc.dest() else {
                    return self.say(tr("Can't put anything here"), true);
                };
                let clash = ops::conflicts(items, &dest);
                if clash.is_empty() {
                    return self.run(Cmd::PasteAs(Conflict::Rename));
                }
                let title = format!("{} {}", clash.join(", "), tr("already exists"));
                let items = vec![
                    (tr("Replace").into(), Cmd::PasteAs(Conflict::Overwrite)),
                    (tr("Skip").into(), Cmd::PasteAs(Conflict::Skip)),
                    (tr("Keep both").into(), Cmd::PasteAs(Conflict::Rename)),
                    (tr("Cancel").into(), Cmd::Cancel),
                ];
                self.overlay = Some(Overlay::Menu(Menu { title, items, cursor: 0, top: 0, back: None }));
            }
            Cmd::PasteAs(policy) => {
                let Some((sources, cut)) = self.clip.clone() else { return };
                let Some(dest) = self.pane().loc.dest() else { return };
                let op = if cut { Op::Move { sources, dest, policy } } else { Op::Copy { sources, dest, policy } };
                if cut {
                    self.clip = None;
                }
                self.start(op);
            }
            Cmd::Rename => {
                let Some(name) = self.pane().current().map(|e| e.name.clone()) else { return };
                if self.pane().loc.local_path().is_none() {
                    return self.say(tr("Can't write to this folder"), true);
                }
                self.overlay = Some(Overlay::Ask(Ask { title: tr("Rename").into(), text: name.clone(), for_: AskFor::Rename(name) }));
            }
            Cmd::NewFolder => {
                if self.pane().loc.local_path().is_none() {
                    return self.say(tr("Can't put anything here"), true);
                }
                self.overlay = Some(Overlay::Ask(Ask { title: tr("New folder").into(), text: String::new(), for_: AskFor::NewFolder }));
            }
            Cmd::Trash => {
                let paths = self.pane().target_paths();
                if !paths.is_empty() {
                    self.start(Op::Trash { paths });
                }
            }
            Cmd::Delete => {
                let n = self.pane().target_paths().len();
                if n == 0 {
                    return;
                }
                let title = format!("{} ({n})?", tr("Delete permanently"));
                let items = vec![(tr("Delete").into(), Cmd::DeleteNow), (tr("Cancel").into(), Cmd::Cancel)];
                self.overlay = Some(Overlay::Menu(Menu { title, items, cursor: 1, top: 0, back: None }));
            }
            Cmd::DeleteNow => {
                let paths = self.pane().target_paths();
                self.start(Op::Delete { paths });
            }
            Cmd::SelectAll => {
                let p = self.pane_mut();
                p.selected = p.entries.iter().map(|e| e.name.clone()).collect();
            }
            Cmd::ToggleHidden => {
                self.hidden = !self.hidden;
                let h = self.hidden;
                for t in &mut self.tabs {
                    for p in t.panes.iter_mut() {
                        p.load(h);
                    }
                }
            }
            Cmd::ToggleDual => {
                self.dual = !self.dual;
                if !self.dual {
                    self.side = 0;
                }
            }
            Cmd::ToggleTiles => self.tiles = !self.tiles,
            Cmd::IconSize(d) => {
                self.tiles = true;
                self.icon_rows = self.icon_rows.saturating_add_signed(d).clamp(2, 10);
            }
            Cmd::NewTab => {
                let loc = self.pane().loc.clone();
                let other = self.other().loc.clone();
                self.tabs.insert(self.tab + 1, Tab { panes: [Pane::new(loc, hidden), Pane::new(other, hidden)] });
                self.tab += 1;
            }
            Cmd::CloseTab => {
                if self.tabs.len() > 1 {
                    self.tabs.remove(self.tab);
                    self.tab = self.tab.min(self.tabs.len() - 1);
                }
            }
            Cmd::Refresh => {
                for p in self.tabs[self.tab].panes.iter_mut() {
                    p.load(hidden);
                }
            }
            Cmd::Cancel => {}
            Cmd::Quit => self.quit = true,
        }
    }

    /// F5 / F6: the targets into the other pane (two panes).
    fn copy_to_other(&mut self, mv: bool) {
        // One pane: the other one opens first (press again to go).
        if !self.dual {
            return self.run(Cmd::ToggleDual);
        }
        let sources = self.pane().target_locs();
        let Some(dest) = self.other().loc.dest() else {
            return self.say(tr("Can't put anything here"), true);
        };
        if sources.is_empty() {
            return;
        }
        self.clip = Some((sources, mv));
        // Asked about names already there, in the other pane.
        self.side = 1 - self.side;
        let clash = !ops::conflicts(&self.clip.as_ref().unwrap().0, &dest).is_empty();
        self.run(if clash { Cmd::Paste } else { Cmd::PasteAs(Conflict::Rename) });
        if !clash {
            self.side = 1 - self.side;
        }
    }

    /// The file under the cursor on the disk (out of its archive).
    fn current_file(&mut self) -> Option<std::path::PathBuf> {
        let p = self.pane();
        let e = p.current().filter(|e| !e.is_dir)?;
        let r = match &p.loc {
            Location::Archive { archive, inner } => {
                let inner = if inner.is_empty() { e.name.clone() } else { format!("{inner}/{}", e.name) };
                vfs::extract_to_temp(archive, &inner)
            }
            loc => return loc.entry_path(&e.name),
        };
        r.map_err(|e| self.say(e.to_string(), true)).ok()
    }

    fn open(&mut self) {
        let hidden = self.hidden;
        let Some(e) = self.pane().current().cloned() else { return };
        let loc = self.pane().loc.clone();
        if e.is_dir {
            return self.pane_mut().go(loc.join(&e.name), None, hidden);
        }
        let Some(path) = self.current_file() else { return };
        // Archives open as folders.
        if vfs::is_archive_name(&e.name) && loc.local_path().is_some() {
            return self.pane_mut().go(vfs::archive_loc(path), None, hidden);
        }
        if self.torrents.on && polka_core::torrents::is_torrent_file(&path) {
            return self.torrent_add(polka_core::torrents::Source::File(path));
        }
        match view::kind(&path, &e.name) {
            Some(k) => self.view(k, &path),
            None => self.launch(&path),
        }
    }

    fn view(&mut self, kind: view::Kind, path: &std::path::Path) {
        let p = self.pane();
        let Some(name) = p.current().map(|e| e.name.clone()) else { return };
        // The folder's other pictures (not an archive's: they're packed).
        let others = if kind == view::Kind::Image && !p.loc.is_archive() { p.entries.iter().filter(|e| !e.is_dir && polka_core::picture::is_image(&e.name)).filter_map(|e| p.loc.entry_path(&e.name)).collect() } else { Vec::new() };
        match Viewer::open(kind, path, name, others, self.wake.clone()) {
            Ok(v) => self.viewer = Some(v),
            Err(e) => self.say(e.to_string(), true),
        }
    }

    fn launch(&mut self, path: &std::path::Path) {
        // In a bare console there's no window for it to come up in.
        if !self.desktop {
            return self.say(tr("There's no desktop here to open it in"), true);
        }
        if let Err(err) = polka_core::launch::open(path) {
            self.say(err, true);
        }
    }

    fn properties(&mut self) {
        use polka_core::util::{fmt_mode, fmt_time, kind_name};
        let p = self.pane();
        let targets = p.targets();
        let mut rows: Vec<(String, String)> = Vec::new();
        match targets.as_slice() {
            [] => return,
            [e] => {
                rows.push((tr("Name").into(), e.name.clone()));
                rows.push((tr("Type").into(), kind_name(e)));
                rows.push((tr("Location").into(), p.loc.display()));
                rows.extend(e.mtime.map(|t| (tr("Modified").into(), fmt_time(t))));
                rows.push((tr("Permissions").into(), fmt_mode(e.mode)));
                rows.extend(p.loc.entry_path(&e.name).and_then(|f| std::fs::read_link(f).ok()).map(|to| ("→".into(), to.display().to_string())));
            }
            many => {
                rows.push((tr("selected").into(), many.len().to_string()));
                rows.push((tr("Location").into(), p.loc.display()));
            }
        }
        let inside = targets.len() > 1 || targets[0].is_dir;
        let what = targets.iter().map(|e| (measure::Target { path: p.loc.entry_path(&e.name), loc: Some(p.loc.join(&e.name)), size: e.size, is_dir: e.is_dir }, Arc::new(Measure::default()))).collect();
        let total = Arc::new(Measure::default());
        let w = self.wake.clone();
        measure::measure(what, total.clone(), move || w());
        self.overlay = Some(Overlay::Props(Props { rows, total, inside }));
    }

    fn answer(&mut self) {
        let Some(Overlay::Ask(a)) = self.overlay.take() else { return };
        if a.for_ == AskFor::Find {
            if let Some(Viewer { what: What::Text(t), .. }) = &mut self.viewer {
                if !t.find(&a.text) {
                    self.say(tr("No matches"), true);
                }
            }
            return;
        }
        if matches!(a.for_, AskFor::Magnet | AskFor::TorrentFolder) {
            return self.torrent_answer(a);
        }
        let name = a.text.trim().to_string();
        if name.is_empty() || name.contains('/') {
            return self.say(tr("Type a file name"), true);
        }
        let Some(dir) = self.pane().loc.local_path().map(|p| p.to_path_buf()) else { return };
        let r = match &a.for_ {
            AskFor::Rename(old) if *old == name => return,
            AskFor::Rename(old) => {
                if dir.join(&name).symlink_metadata().is_ok() {
                    return self.say(format!("{name} {}", tr("already exists")), true);
                }
                std::fs::rename(dir.join(old), dir.join(&name))
            }
            AskFor::Find | AskFor::Magnet | AskFor::TorrentFolder => return,
            AskFor::NewFolder => std::fs::create_dir(dir.join(&name)),
        };
        match r {
            Ok(()) => {
                if let (AskFor::Rename(old), Some(e)) = (&a.for_, &mut self.torrents.engine) {
                    e.moved(&[(dir.join(old), dir.join(&name))]);
                }
                let hidden = self.hidden;
                let p = self.pane_mut();
                p.load(hidden);
                if let Some(i) = p.entries.iter().position(|e| e.name == name) {
                    p.cursor = i;
                }
            }
            Err(e) => self.say(e.to_string(), true),
        }
    }

    pub fn start(&mut self, op: Op) {
        // Torrents downloading into what's moved wait for it.
        if let (Op::Move { sources, .. }, Some(e)) = (&op, &mut self.torrents.engine) {
            let paths: Vec<_> = sources.iter().filter_map(|s| s.local_path().map(|p| p.to_path_buf())).collect();
            e.before_move(&paths);
        }
        let w = self.wake.clone();
        let job = ops::spawn(op, move || w());
        self.jobs.push(job);
    }
}

/// A menu item that is on or off.
fn checked(label: &str, on: bool) -> String {
    format!("{} {label}", if on { "✓" } else { " " })
}
