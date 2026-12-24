//! One pane: a place, what's in it, the cursor and the chosen items.

use std::collections::BTreeSet;
use std::path::PathBuf;

use polka_core::util::natural_cmp;
use polka_core::vfs::{self, Entry, Location};
use ratatui::layout::Rect;

pub struct Pane {
    pub loc: Location,
    pub entries: Vec<Entry>,
    pub cursor: usize,
    /// First row shown.
    pub top: usize,
    /// Chosen by name.
    pub selected: BTreeSet<String>,
    pub error: Option<String>,
    /// Rows (of tiles or lines) there was room for when last drawn.
    pub rows: usize,
    /// Tiles in a row, 1 in a list.
    pub cols: usize,
    /// A tile's size in characters.
    pub tile: (u16, u16),
    /// The folder's time when listed (a local one is listed again when it changes).
    stamp: Option<std::time::SystemTime>,
}

impl Pane {
    pub fn new(loc: Location, hidden: bool) -> Self {
        let mut p = Pane { loc, entries: Vec::new(), cursor: 0, top: 0, selected: BTreeSet::new(), error: None, rows: 20, cols: 1, tile: (1, 1), stamp: None };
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

    /// A row up or down; in the last, shorter row of tiles the last one.
    pub fn move_row(&mut self, d: isize) {
        let cols = self.cols as isize;
        let to = self.cursor as isize + d * cols;
        let last = self.entries.len() as isize - 1;
        if to < 0 || (to > last && self.cursor as isize / cols == last / cols) {
            // Lines stop at the ends, tiles stay in their column.
            if self.cols == 1 {
                self.move_cursor(d);
            }
            return;
        }
        self.cursor = to.clamp(0, last.max(0)) as usize;
    }

    /// Keep the cursor in view: `rows` of `cols` each fit. `top` always
    /// starts a row.
    pub fn scroll(&mut self, rows: usize, cols: usize, tile: (u16, u16)) {
        (self.rows, self.cols, self.tile) = (rows.max(1), cols.max(1), tile);
        let (at, all) = (self.cursor / self.cols, self.entries.len().div_ceil(self.cols));
        let mut top = self.top / self.cols;
        if at < top {
            top = at;
        } else if at >= top + self.rows {
            top = at + 1 - self.rows;
        }
        self.top = top.min(all.saturating_sub(self.rows)) * self.cols;
    }

    /// Where an entry's tile (or line) is in the list's area, if shown.
    pub fn spot(&self, i: usize, r: Rect) -> Option<Rect> {
        let n = i.checked_sub(self.top)?;
        let (row, col) = ((n / self.cols) as u16, (n % self.cols) as u16);
        if row as usize >= self.rows || i >= self.entries.len() {
            return None;
        }
        let (w, h) = if self.cols == 1 && self.tile.1 == 1 { (r.width, 1) } else { self.tile };
        Some(Rect::new(r.x + col * w, r.y + row * h, w, h).intersection(r))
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
