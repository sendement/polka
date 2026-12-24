//! What files and folders take, counted on a thread (the Properties).

use std::collections::HashSet;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering::Relaxed};

use crate::i18n::trn;
use crate::util::human_size;

/// What's counted so far (it grows while the thread walks).
#[derive(Default)]
pub struct Measure {
    pub size: AtomicU64,
    pub disk: AtomicU64,
    pub files: AtomicU64,
    pub dirs: AtomicU64,
    pub done: AtomicBool,
    /// The space on the disk is known (not inside an archive).
    pub on_disk: AtomicBool,
}

impl Measure {
    fn add(&self, size: u64, disk: u64, dir: bool) {
        self.size.fetch_add(size, Relaxed);
        self.disk.fetch_add(disk, Relaxed);
        if dir {
            self.dirs.fetch_add(1, Relaxed);
        } else {
            self.files.fetch_add(1, Relaxed);
        }
    }

    pub fn done(&self) -> bool {
        self.done.load(Relaxed)
    }
}

/// What to measure: a path on the disk, or (inside an archive) the size
/// as listed.
pub struct Target {
    pub path: Option<PathBuf>,
    /// Where it's listed (a folder inside an archive is counted by that).
    pub loc: Option<crate::vfs::Location>,
    pub size: u64,
    pub is_dir: bool,
}

/// Counts each target into its own measure and all into `total`, on a
/// thread; stops when the window's gone.
pub fn measure(targets: Vec<(Target, Arc<Measure>)>, total: Arc<Measure>, wake: impl Fn() + Send + 'static) {
    std::thread::spawn(move || {
        let mut seen = HashSet::new();
        let mut last = std::time::Instant::now();
        for (t, m) in &targets {
            match &t.path {
                Some(p) => {
                    m.on_disk.store(true, Relaxed);
                    total.on_disk.store(true, Relaxed);
                    walk(p, m, &total, &mut seen, &mut last, &wake, true);
                }
                None if t.is_dir && t.loc.is_some() => listed(t.loc.as_ref().unwrap(), m, &total, 0),
                None => {
                    m.size.store(t.size, Relaxed);
                    total.size.fetch_add(t.size, Relaxed);
                    let c = if t.is_dir { &total.dirs } else { &total.files };
                    c.fetch_add(1, Relaxed);
                }
            }
            m.done.store(true, Relaxed);
            // (The window's closed: nobody's looking.)
            if Arc::strong_count(&total) == 1 {
                return;
            }
        }
        total.done.store(true, Relaxed);
        wake();
    });
}

/// A file counts once however many hard links it has; links aren't
/// followed. The top itself isn't counted among a folder's contents.
fn walk(p: &Path, m: &Measure, total: &Arc<Measure>, seen: &mut HashSet<(u64, u64)>, last: &mut std::time::Instant, wake: &dyn Fn(), top: bool) {
    let Ok(md) = std::fs::symlink_metadata(p) else { return };
    let dir = md.is_dir();
    if !(md.nlink() > 1 && !dir && !seen.insert((md.dev(), md.ino()))) {
        let (size, disk) = (if dir { 0 } else { md.len() }, md.blocks() * 512);
        if top && dir {
            // Its own blocks count, not as one of its folders.
            m.disk.fetch_add(disk, Relaxed);
            total.disk.fetch_add(disk, Relaxed);
        } else {
            m.add(size, disk, dir);
            total.add(size, disk, dir);
        }
    }
    if last.elapsed().as_millis() > 100 {
        *last = std::time::Instant::now();
        wake();
    }
    if dir {
        let Ok(rd) = std::fs::read_dir(p) else { return };
        for e in rd.flatten() {
            // (The window's closed: nobody's looking.)
            if Arc::strong_count(total) == 1 {
                return;
            }
            walk(&e.path(), m, total, seen, last, wake, false);
        }
    }
}

/// A folder inside an archive, by its listing (sizes as listed).
fn listed(loc: &crate::vfs::Location, m: &Measure, total: &Arc<Measure>, depth: usize) {
    let crate::vfs::Location::Archive { archive, inner } = loc else { return };
    let Ok(es) = crate::vfs::list(loc) else { return };
    for e in es {
        if Arc::strong_count(total) == 1 || depth > 64 {
            return;
        }
        m.add(e.size, 0, e.is_dir);
        total.add(e.size, 0, e.is_dir);
        if e.is_dir {
            let inner = if inner.is_empty() { e.name.clone() } else { format!("{inner}/{}", e.name) };
            listed(&crate::vfs::Location::Archive { archive: archive.clone(), inner }, m, total, depth + 1);
        }
    }
}

/// "12 files · 3 folders".
pub fn contents(m: &Measure) -> String {
    let (f, d) = (m.files.load(Relaxed) as usize, m.dirs.load(Relaxed) as usize);
    format!("{} · {}", trn("%n files", f), trn("%n folders", d))
}

/// "1.2 GiB (1 234 567 B)", with … while still counting.
pub fn size_text(m: &Measure, bytes: bool) -> String {
    let s = m.size.load(Relaxed);
    let more = if m.done() { "" } else { " …" };
    if bytes { format!("{} ({s} B){more}", human_size(s)) } else { format!("{}{more}", human_size(s)) }
}

pub fn disk_text(m: &Measure) -> Option<String> {
    m.on_disk.load(Relaxed).then(|| format!("{}{}", human_size(m.disk.load(Relaxed)), if m.done() { "" } else { " …" }))
}
