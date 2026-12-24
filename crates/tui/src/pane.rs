//! One pane: a place, what's in it, the cursor and the chosen items.

use std::collections::BTreeSet;
use std::path::PathBuf;

use polka_core::util::natural_cmp;
use polka_core::vfs::{self, Entry, Location};

pub struct Pane {
    pub loc: Location,
    pub entries: Vec<Entry>,
    pub cursor: usize,
    /// First row shown.
    pub top: usize,
    /// Chosen by name.
    pub selected: BTreeSet<String>,
    pub error: Option<String>,
    /// Rows the list had room for when last drawn (paging, the mouse).
    pub rows: usize,
    /// The folder's time when listed (a local one is listed again when it changes).
    stamp: Option<std::time::SystemTime>,
}

impl Pane {
    pub fn new(loc: Location, hidden: bool) -> Self {
        let mut p = Pane { loc, entries: Vec::new(), cursor: 0, top: 0, selected: BTreeSet::new(), error: None, rows: 20, stamp: None };
        p.load(hidden);
        p
    }

    fn folder_time(&self) -> Option<std::time::SystemTime> {
        self.loc.local_path().and_then(|p| p.metadata().ok()).and_then(|m| m.modified().ok())
    }

    /// List the place again, keeping the cursor on the same name.
    pub fn load(&mut self, hidden: bool) {
        let keep = self.current().map(|e| e.name.clone());
        self.stamp = self.folder_time();
        match vfs::list(&self.loc) {
            Ok(mut v) => {
                if !hidden {
                    v.retain(|e| !e.hidden());
                }
                v.sort_by(|a, b| b.is_dir.cmp(&a.is_dir).then_with(|| natural_cmp(&a.name, &b.name)));
                self.entries = v;
                self.error = None;
            }
            Err(e) => {
                self.entries.clear();
                self.error = Some(e.to_string());
            }
        }
        let names: BTreeSet<&str> = self.entries.iter().map(|e| e.name.as_str()).collect();
        self.selected.retain(|n| names.contains(n.as_str()));
        match keep.and_then(|k| self.entries.iter().position(|e| e.name == k)) {
            Some(i) => self.cursor = i,
            None => self.cursor = self.cursor.min(self.entries.len().saturating_sub(1)),
        }
    }

    /// Listed again if the folder changed on disk.
    pub fn refresh_if_changed(&mut self, hidden: bool) -> bool {
        if self.loc.local_path().is_some() && self.folder_time() != self.stamp {
            self.load(hidden);
            return true;
        }
        false
    }

    pub fn current(&self) -> Option<&Entry> {
        self.entries.get(self.cursor)
    }

    /// Go somewhere, the cursor on `focus` if it's there.
    pub fn go(&mut self, loc: Location, focus: Option<&str>, hidden: bool) {
        self.loc = loc;
        self.selected.clear();
        self.cursor = 0;
        self.top = 0;
        self.load(hidden);
        if let Some(i) = focus.and_then(|f| self.entries.iter().position(|e| e.name == f)) {
            self.cursor = i;
        }
    }

    /// Up a level, the cursor on where we came from.
    pub fn up(&mut self, hidden: bool) -> bool {
        let Some((parent, name)) = self.loc.parent() else { return false };
        self.go(parent, Some(&name), hidden);
        true
    }

    pub fn move_cursor(&mut self, d: isize) {
        if self.entries.is_empty() {
            return;
        }
        let n = self.entries.len() as isize;
        self.cursor = (self.cursor as isize + d).clamp(0, n - 1) as usize;
    }

    /// Keep the cursor row in view (`rows` tall).
    pub fn scroll(&mut self, rows: usize) {
        self.rows = rows.max(1);
        if self.cursor < self.top {
            self.top = self.cursor;
        } else if self.cursor >= self.top + self.rows {
            self.top = self.cursor + 1 - self.rows;
        }
        self.top = self.top.min(self.entries.len().saturating_sub(self.rows));
    }

    pub fn toggle(&mut self, name: &str) {
        if !self.selected.remove(name) {
            self.selected.insert(name.to_string());
        }
    }

    /// What an action works on: the chosen ones, else the one under the cursor.
    pub fn targets(&self) -> Vec<&Entry> {
        if self.selected.is_empty() {
            self.current().into_iter().collect()
        } else {
            self.entries.iter().filter(|e| self.selected.contains(&e.name)).collect()
        }
    }

    pub fn target_locs(&self) -> Vec<Location> {
        self.targets().iter().map(|e| self.loc.join(&e.name)).collect()
    }

    pub fn target_paths(&self) -> Vec<PathBuf> {
        self.targets().iter().filter_map(|e| self.loc.entry_path(&e.name)).collect()
    }
}
