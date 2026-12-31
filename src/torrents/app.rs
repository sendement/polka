//! The torrents page in the app: starting the engine, the page's pad and
//! menu, adding a torrent (its files chosen, where it goes).

use std::path::PathBuf;

use super::{AddDlg, Engine, Node, Settings, Source, State};
use crate::app::{App, Cmd, Focus, Menu, MenuItem, Osk, OskPurpose, Overlay, item};
use crate::i18n::tr;
use crate::input::Action;
use crate::vfs::Location;

/// What a click on the add window asks.
pub enum AddEv {
    Toggle(usize),
    /// All of the folder shown chosen, or none.
    All,
    /// A folder's tick: all of it, or none.
    ToggleDir(String),
    /// Into a folder; up out of one.
    Open(String),
    Up,
    /// The next place offered (or the one before).
    Dest,
    DestBack,
    /// A folder to type.
    Other,
    Download,
    Cancel,
}

impl App {
    fn torrent_settings(&self) -> Settings {
        self.cfg.torrent.settings()
    }

    /// The engine, started if need be.
    pub fn torrent_engine(&mut self) -> &mut Engine {
        if self.torrents.is_none() {
            let set = self.torrent_settings();
            self.torrents = Some(Engine::start(set, self.wake()));
        }
        self.torrents.as_mut().expect("started")
    }

    /// Torrents left from last time go on as Polka starts (if set so).
    pub fn torrents_autostart(&mut self) {
        let t = &self.cfg.torrent;
        if t.enabled && t.autostart && super::any_remembered(&self.torrent_settings().data) {
            self.torrent_engine();
        }
    }

    /// The page is what the current tab shows.
    pub fn torrents_shown(&self) -> bool {
        let t = self.cur_tab();
        t.viewer.is_none() && t.torrents
    }

    /// The page in a tab of its own.
    pub fn open_torrents(&mut self) {
        self.tab_for_page(|t| t.torrents);
        let t = &mut self.tabs[self.tab];
        t.hide_pages();
        t.torrents = true;
        self.torrent_engine();
        self.focus = Focus::Panes;
        self.range = None;
    }

    /// A torrent file or magnet link to download: its files to choose
    /// first (a file opens elsewhere when the client is off).
    pub fn torrent_add(&mut self, src: Source) {
        if !self.cfg.torrent.enabled {
            let r = match &src {
                Source::File(p) => crate::launch::open(p),
                Source::Magnet(m) => crate::launch::open(std::path::Path::new(m)),
                Source::Bytes(_) => return,
            };
            if let Err(e) = r {
                self.toast(format!("{}: {e}", tr("Failed")), true);
            }
            return;
        }
        let (title, magnet) = match &src {
            Source::File(p) => (p.file_name().map_or_else(|| p.display().to_string(), |n| n.to_string_lossy().into_owned()), false),
            Source::Magnet(_) => (tr("Magnet link").to_string(), true),
            Source::Bytes(_) => (tr("Torrent").to_string(), false),
        };
        let mut dests = vec![self.cfg.torrent.folder()];
        if let Some(here) = self.pane().loc.local_path().map(|p| p.to_path_buf()).filter(|p| !dests.contains(p)) {
            dests.push(here);
        }
        let peek = self.torrent_engine().peek(src);
        self.overlay = Some(Overlay::TorrentAdd(Box::new(AddDlg::new(peek, title, magnet, dests))));
    }

    /// Each frame: what the engine found, finished, or failed.
    pub fn tick_torrents(&mut self) {
        let set = self.torrent_settings();
        let Some(e) = self.torrents.as_mut() else { return };
        e.set(set);
        // The look inside a torrent being added.
        if let Some(Overlay::TorrentAdd(d)) = self.overlay.as_mut() {
            if d.look(e) {
                self.ctx.request_repaint_after(std::time::Duration::from_millis(200));
            }
        }
        // A move that ended without them (cancelled, failed): on again.
        if !self.jobs.iter().any(|j| j.finished_at.lock().unwrap().is_none()) {
            e.moves_over();
        }
        // What isn't here whole yet, and how much of it is: the panes show
        // it on the files.
        let mut progress = std::collections::HashMap::new();
        for t in e.items().iter().filter(|t| !t.finished() && !matches!(t.state, State::Error(_) | State::Away)) {
            progress.insert(t.root(), t.fraction());
            if t.files.len() > 1 {
                for f in t.files.iter().filter(|f| f.wanted && f.done < f.len) {
                    progress.insert(t.folder.join(&f.path), if f.len == 0 { 1.0 } else { f.done as f32 / f.len as f32 });
                }
            }
        }
        let progress = std::sync::Arc::new(progress);
        self.ctx.data_mut(|d| d.insert_temp(egui::Id::new("torrent-progress"), progress));
        let (finished, failed) = e.take_news();
        for n in finished {
            self.toast(format!("{}: {n}", tr("Downloaded")), false);
        }
        for f in failed {
            self.toast(format!("{}: {f}", tr("Failed")), true);
        }
        if self.torrents_shown() {
            self.ctx.request_repaint_after(std::time::Duration::from_millis(500));
        }
    }

    /// Files about to be moved: the torrents downloading into them pause.
    pub fn torrents_before_move(&mut self, paths: &[PathBuf]) {
        if let Some(e) = self.torrents.as_mut() {
            e.before_move(paths);
        }
    }

    /// Files moved (`from` → `to`): torrents downloading into them go on
    /// from the new place.
    pub fn torrents_moved(&mut self, moved: &[(PathBuf, PathBuf)]) {
        if let Some(e) = self.torrents.as_mut() {
            e.moved(moved);
        }
    }

    pub fn torrent_items(&self) -> Vec<super::Item> {
        self.torrents.as_ref().map(|e| e.items()).unwrap_or_default()
    }

    pub fn torrents_input(&mut self, a: Action) {
        let n = self.torrent_items().len();
        let c = &mut self.torrent_cursor;
        match a {
            Action::Up => *c = c.saturating_sub(1),
            Action::Down => *c = (*c + 1).min(n.saturating_sub(1)),
            Action::Home => *c = 0,
            Action::End => *c = n.saturating_sub(1),
            Action::Accept => {
                let c = *c;
                self.run(Cmd::TorrentToggle(c));
            }
            Action::Select => self.run(Cmd::TorrentMagnet),
            Action::Actions => self.torrents_menu(),
            Action::Left => self.focus_sidebar(),
            Action::Back => self.run(Cmd::TorrentsClose),
            Action::Menu => self.open_app_menu(),
            _ => {}
        }
    }

    /// △ on the page: the torrent under the cursor, and the page's own.
    pub fn torrents_menu(&mut self) {
        let items_now = self.torrent_items();
        let i = self.torrent_cursor.min(items_now.len().saturating_sub(1));
        let mut items: Vec<MenuItem> = Vec::new();
        let title = items_now.get(i).map_or_else(|| tr("Torrents").to_string(), |t| t.name.clone());
        if let Some(t) = items_now.get(i) {
            items.push(item(t.button(), Cmd::TorrentToggle(i)));
            if t.state == State::Queued {
                items.push(item(tr("Pause"), Cmd::TorrentPause(i)));
            }
            items.push(item(tr("Show in folder"), Cmd::TorrentReveal(i)));
            items.push(item(tr("Remove from the list"), Cmd::TorrentRemove(i, false)));
            // (Its disk away: its files can't be reached.)
            if t.state != State::Away {
                items.push(item(tr("Remove with its files"), Cmd::TorrentRemove(i, true)));
            }
        }
        items.push(item(tr("Add a magnet link…"), Cmd::TorrentMagnet));
        items.push(item(tr("Close"), Cmd::TorrentsClose));
        self.overlay = Some(Overlay::Menu(Menu::new(title, items)));
    }

    pub fn torrents_cmd(&mut self, cmd: Cmd) {
        let items = self.torrent_items();
        let id = |i: usize| items.get(i).map(|t| t.id);
        match cmd {
            Cmd::TorrentsOpen => self.open_torrents(),
            Cmd::TorrentsClose if self.tabs[self.tab].own && self.tabs[self.tab].viewer.is_none() => {
                let i = self.tab;
                self.close_beside(i);
            }
            Cmd::TorrentsClose => self.tabs[self.tab].torrents = false,
            Cmd::TorrentMagnet => {
                // (A link copied lately goes in ready.)
                let clip = self.text_clip.clone().filter(|c| c.trim_start().starts_with("magnet:")).unwrap_or_default();
                let mut k = Osk::new(tr("Magnet link"), clip.trim(), OskPurpose::TorrentMagnet);
                k.select_all = true;
                self.overlay = Some(Overlay::Osk(k));
            }
            Cmd::TorrentToggle(i) => {
                self.torrent_cursor = i;
                let (Some(t), Some(e)) = (items.get(i), self.torrents.as_ref()) else { return };
                e.toggle(t);
            }
            Cmd::TorrentPause(i) => {
                if let (Some(id), Some(e)) = (id(i), self.torrents.as_ref()) {
                    e.pause(id);
                }
            }
            Cmd::TorrentReveal(i) => {
                let Some(t) = items.get(i) else { return };
                let (dir, focus) = t.reveal();
                if !dir.exists() {
                    return self.toast(format!("{}: {}", tr("Not found"), dir.display()), true);
                }
                let cfg = self.cfg.clone();
                self.tabs[self.tab].hide_pages();
                self.pane_mut().navigate(Location::Local(dir), focus, &cfg);
                self.focus = Focus::Panes;
            }
            Cmd::TorrentRemove(i, files) => {
                if let (Some(id), Some(e)) = (id(i), self.torrents.as_ref()) {
                    e.remove(id, files);
                }
                self.torrent_cursor = self.torrent_cursor.min(items.len().saturating_sub(2));
            }
            _ => {}
        }
    }

    /// A folder typed for the add window: chosen there (made if need be).
    pub fn torrent_dest_typed(&mut self, mut dlg: Box<AddDlg>, text: &str) {
        let p = crate::app::expand_tilde(text.trim());
        if !text.trim().is_empty() {
            if p.is_absolute() && std::fs::create_dir_all(&p).is_ok() {
                dlg.set_dest(p);
            } else {
                self.toast(format!("{}: {}", tr("Not a folder"), text.trim()), true);
            }
        }
        dlg.cursor = 0;
        self.overlay = Some(Overlay::TorrentAdd(dlg));
    }

    /// A magnet link typed or pasted.
    pub fn torrent_magnet_typed(&mut self, text: &str) {
        match Source::parse(text) {
            Some(src) => self.torrent_add(src),
            None if text.trim().is_empty() => {}
            None => self.toast(tr("That's not a magnet link"), true),
        }
    }

    /// The pad in the add window.
    pub fn torrent_add_input(&mut self, a: Action) {
        let Some(Overlay::TorrentAdd(d)) = self.overlay.as_mut() else { return };
        let list = d.listing();
        let n = list.len();
        let line = d.per_line.max(1);
        // 0 is where it goes; the tiles, a grid below it.
        let c = d.cursor;
        let here = c.checked_sub(1).and_then(|i| list.get(i).cloned());
        match a {
            Action::Left if c == 0 => self.torrent_add_ev(AddEv::DestBack),
            Action::Right if c == 0 => self.torrent_add_ev(AddEv::Dest),
            Action::Accept if c == 0 => self.torrent_add_ev(AddEv::Other),
            Action::Down if c == 0 => d.cursor = usize::from(n > 0),
            Action::Up if c <= line => d.cursor = 0,
            Action::Up => d.cursor = c - line,
            Action::Down => d.cursor = (c + line).min(n),
            Action::Left => d.cursor = (c - 1).max(1),
            Action::Right => d.cursor = (c + 1).min(n),
            Action::Home => d.cursor = 0,
            Action::End => d.cursor = n,
            // ✕: a file ticked, a folder opened; □: the tick of what's
            // under the cursor; △: all of the folder shown.
            Action::Accept | Action::Select => match here {
                Some(Node::File(i)) => self.torrent_add_ev(AddEv::Toggle(i)),
                Some(Node::Dir(p, _)) if a == Action::Accept => self.torrent_add_ev(AddEv::Open(p)),
                Some(Node::Dir(p, _)) => self.torrent_add_ev(AddEv::ToggleDir(p)),
                Some(Node::Up) => self.torrent_add_ev(AddEv::Up),
                None => {}
            },
            Action::Actions => self.torrent_add_ev(AddEv::All),
            Action::Menu => self.torrent_add_ev(AddEv::Download),
            // ○ inside a folder: up out of it; at the top: no torrent.
            Action::Back if !d.dir.is_empty() => self.torrent_add_ev(AddEv::Up),
            Action::Back => self.torrent_add_ev(AddEv::Cancel),
            _ => {}
        }
    }

    pub fn torrent_add_ev(&mut self, ev: AddEv) {
        let Some(Overlay::TorrentAdd(d)) = self.overlay.as_mut() else { return };
        match ev {
            AddEv::Toggle(i) => {
                if let Some(k) = d.listing().iter().position(|n| *n == Node::File(i)) {
                    d.cursor = k + 1;
                }
                d.toggle(i);
            }
            AddEv::All => {
                let dir = d.dir.clone();
                d.toggle_dir(&dir);
            }
            AddEv::ToggleDir(p) => {
                if let Some(k) = d.listing().iter().position(|n| matches!(n, Node::Dir(x, _) if *x == p)) {
                    d.cursor = k + 1;
                }
                d.toggle_dir(&p);
            }
            AddEv::Open(p) => d.open(p),
            AddEv::Up => d.up(),
            AddEv::Dest | AddEv::DestBack => {
                d.cursor = 0;
                let k = d.dests.len();
                d.dest = if matches!(ev, AddEv::Dest) { (d.dest + 1) % k } else { (d.dest + k - 1) % k };
            }
            AddEv::Other => {
                let Some(Overlay::TorrentAdd(d)) = self.overlay.take() else { return };
                let now = d.dest_folder().display().to_string();
                let mut k = Osk::new(tr("Save to"), &now, OskPurpose::TorrentDest { dlg: d });
                k.select_all = true;
                self.overlay = Some(Overlay::Osk(k));
            }
            AddEv::Cancel => {
                let peek = d.peek;
                if let Some(e) = self.torrents.as_ref() {
                    e.forget_peek(peek);
                }
                self.overlay = None;
            }
            AddEv::Download => {
                if !d.ready() || d.chosen().0 == 0 {
                    return;
                }
                let Some(Overlay::TorrentAdd(d)) = self.overlay.take() else { return };
                d.download(self.torrent_engine());
                // The page shows it coming.
                if !self.torrents_shown() {
                    self.open_torrents();
                }
                self.torrent_cursor = self.torrent_items().len();
            }
        }
    }

    pub fn torrents_hints(&self) -> Vec<(Action, &'static str)> {
        let mut v = Vec::new();
        if !self.torrent_items().is_empty() {
            v.push((Action::Up, tr("Choose")));
            v.push((Action::Accept, tr("Pause / resume")));
            v.push((Action::Actions, tr("Actions")));
        }
        v.push((Action::Select, tr("Magnet link")));
        v.push((Action::Back, tr("Close")));
        v
    }
}
