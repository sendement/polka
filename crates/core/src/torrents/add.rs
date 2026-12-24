//! A torrent being added: which of its files, and where they go.

use std::path::PathBuf;

use super::{Engine, Peek};
use crate::i18n::tr;

/// Adding a torrent: its files to choose, where it goes.
pub struct AddDlg {
    /// The engine's look inside it.
    pub peek: u64,
    /// What it came from (a file's name, "Magnet link").
    pub title: String,
    pub magnet: bool,
    /// Once looked inside.
    pub name: String,
    pub files: Vec<(String, u64, bool)>,
    pub bytes: Vec<u8>,
    pub error: Option<String>,
    /// 0: where it goes; then the files.
    pub cursor: usize,
    /// Places it can go (the downloads folder, the one the panes show, one
    /// typed), and the one chosen.
    pub dests: Vec<PathBuf>,
    pub dest: usize,
    pub scrolled: Option<usize>,
    /// Tiles a line (as last drawn), for ↑ ↓.
    pub per_line: usize,
    /// The folder of the torrent shown ("": its top).
    pub dir: String,
}

/// A tile of the add window: up a level, a folder of the torrent (its
/// path in it, and name), a file (its number).
#[derive(Clone, Debug, PartialEq)]
pub enum Node {
    Up,
    Dir(String, String),
    File(usize),
}

/// How much of a folder is chosen.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Ticked {
    All,
    Some,
    None,
}

impl AddDlg {
    /// Before the look inside (`peek`) is over. `dests`: at least one.
    pub fn new(peek: u64, title: String, magnet: bool, dests: Vec<PathBuf>) -> AddDlg {
        AddDlg { peek, title, magnet, name: String::new(), files: Vec::new(), bytes: Vec::new(), error: None, cursor: 0, dests, dest: 0, scrolled: None, per_line: 1, dir: String::new() }
    }

    /// Takes what the engine found inside; true while it's still looking.
    pub fn look(&mut self, e: &Engine) -> bool {
        if self.ready() || self.error.is_some() {
            return false;
        }
        // (The client didn't start: nothing will come.)
        let failed = e.snap.lock().ok().and_then(|s| s.error.clone());
        match e.peek_state(self.peek) {
            _ if failed.is_some() => self.error = failed.map(|f| format!("{}: {f}", tr("The torrent client couldn't start"))),
            Some(Peek::Ready { name, files, bytes }) => {
                self.name = name;
                self.files = files.into_iter().map(|(p, l)| (p, l, true)).collect();
                self.bytes = bytes;
                e.forget_peek(self.peek);
            }
            Some(Peek::Failed(err)) => {
                self.error = Some(match err.strip_prefix("already:") {
                    Some(name) => format!("{}: {name}", tr("Already in the list")),
                    None => err,
                });
                e.forget_peek(self.peek);
            }
            _ => return true,
        }
        false
    }

    /// Downloads what's chosen to where it's chosen to go.
    pub fn download(self, e: &Engine) {
        let folder = super::target_folder(self.dest_folder(), &self.name, self.files.len());
        let only = (!self.files.iter().all(|f| f.2)).then(|| self.files.iter().enumerate().filter(|(_, f)| f.2).map(|(i, _)| i).collect());
        e.add(self.bytes, folder, only);
    }

    pub fn dest_folder(&self) -> &std::path::Path {
        &self.dests[self.dest.min(self.dests.len() - 1)]
    }

    /// A place typed: chosen (offered from then on).
    pub fn set_dest(&mut self, p: PathBuf) {
        match self.dests.iter().position(|d| *d == p) {
            Some(i) => self.dest = i,
            None => {
                self.dests.push(p);
                self.dest = self.dests.len() - 1;
            }
        }
    }

    pub fn ready(&self) -> bool {
        !self.bytes.is_empty()
    }

    pub fn chosen(&self) -> (usize, u64) {
        self.files.iter().filter(|f| f.2).fold((0, 0), |(n, s), f| (n + 1, s + f.1))
    }

    pub fn toggle(&mut self, i: usize) {
        if let Some(f) = self.files.get_mut(i) {
            f.2 = !f.2;
        }
    }

    /// The files within folder `dir` of the torrent ("": all of them).
    pub fn under(&self, dir: &str) -> Vec<usize> {
        (0..self.files.len()).filter(|&i| dir.is_empty() || self.files[i].0.strip_prefix(dir).is_some_and(|r| r.starts_with('/'))).collect()
    }

    /// What the folder shown holds: up a level (inside one), its folders
    /// (by name), its files (in the torrent's order).
    pub fn listing(&self) -> Vec<Node> {
        let mut dirs: Vec<String> = Vec::new();
        let mut files = Vec::new();
        for i in self.under(&self.dir) {
            let rest = if self.dir.is_empty() { self.files[i].0.as_str() } else { &self.files[i].0[self.dir.len() + 1..] };
            match rest.split_once('/') {
                Some((d, _)) if !dirs.iter().any(|x| x == d) => dirs.push(d.to_string()),
                Some(_) => {}
                None => files.push(Node::File(i)),
            }
        }
        dirs.sort_by_key(|d| d.to_lowercase());
        let mut v = Vec::new();
        if !self.dir.is_empty() {
            v.push(Node::Up);
        }
        v.extend(dirs.into_iter().map(|d| Node::Dir(if self.dir.is_empty() { d.clone() } else { format!("{}/{d}", self.dir) }, d)));
        v.extend(files);
        v
    }

    /// How much of a folder is chosen; its files' count and size.
    pub fn dir_state(&self, dir: &str) -> (Ticked, usize, u64) {
        let idx = self.under(dir);
        let on = idx.iter().filter(|&&i| self.files[i].2).count();
        let size = idx.iter().map(|&i| self.files[i].1).sum();
        let t = if on == 0 { Ticked::None } else if on == idx.len() { Ticked::All } else { Ticked::Some };
        (t, idx.len(), size)
    }

    /// A folder's files all chosen, or none if all were (`""`: the
    /// whole torrent).
    pub fn toggle_dir(&mut self, dir: &str) {
        let all = self.dir_state(dir).0 == Ticked::All;
        for i in self.under(dir) {
            self.files[i].2 = !all;
        }
    }

    /// Into a folder (or up out of one).
    pub fn open(&mut self, dir: String) {
        self.dir = dir;
        self.cursor = 1;
        self.scrolled = None;
    }

    pub fn up(&mut self) {
        let was = self.dir.clone();
        self.dir = self.dir.rsplit_once('/').map_or(String::new(), |(p, _)| p.to_string());
        // Back on the folder come out of.
        let at = self.listing().iter().position(|n| matches!(n, Node::Dir(p, _) if *p == was));
        self.cursor = at.map_or(1, |i| i + 1);
        self.scrolled = None;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dlg(files: &[&str]) -> AddDlg {
        AddDlg {
            peek: 0,
            title: String::new(),
            magnet: false,
            name: "T".into(),
            files: files.iter().map(|f| (f.to_string(), 10, true)).collect(),
            bytes: vec![1],
            error: None,
            cursor: 0,
            dests: vec!["/d".into()],
            dest: 0,
            scrolled: None,
            per_line: 3,
            dir: String::new(),
        }
    }

    #[test]
    fn folders_list_tick_and_open() {
        let mut d = dlg(&["a.txt", "CD2/x.mp3", "CD1/y.mp3", "CD1/deep/z.mp3", "b.txt"]);
        // Folders first (by name), then the files in the torrent's order.
        assert_eq!(d.listing(), vec![Node::Dir("CD1".into(), "CD1".into()), Node::Dir("CD2".into(), "CD2".into()), Node::File(0), Node::File(4)]);
        assert_eq!(d.dir_state("CD1"), (Ticked::All, 2, 20));
        // A folder's tick: all of it out (the deeper one too), then in.
        d.toggle_dir("CD1");
        assert_eq!(d.dir_state("CD1").0, Ticked::None);
        assert_eq!(d.dir_state("CD1/deep").0, Ticked::None);
        assert_eq!(d.dir_state("").0, Ticked::Some);
        assert!(d.files[1].2, "another folder's file went");
        d.toggle(3);
        assert_eq!(d.dir_state("CD1").0, Ticked::Some);
        d.toggle_dir("CD1");
        assert_eq!(d.dir_state("CD1").0, Ticked::All);
        // Inside: up first, its folder, its file; up again lands on it.
        d.open("CD1".into());
        assert_eq!(d.listing(), vec![Node::Up, Node::Dir("CD1/deep".into(), "deep".into()), Node::File(2)]);
        d.open("CD1/deep".into());
        assert_eq!(d.listing(), vec![Node::Up, Node::File(3)]);
        d.up();
        assert_eq!((d.dir.as_str(), d.cursor), ("CD1", 2));
        d.up();
        assert_eq!((d.dir.as_str(), d.cursor), ("", 1));
        // ("CD" isn't within "CD1".)
        let d = dlg(&["CD1/a", "CD/b"]);
        assert_eq!(d.under("CD"), vec![1]);
    }
}
