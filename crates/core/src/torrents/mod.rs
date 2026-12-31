//! The torrent client: librqbit's session on a thread of its own (with a
//! tokio runtime), told what to do over a channel; what it's doing put in
//! a shared snapshot the page reads every frame.

mod add;

pub use add::{AddDlg, Node, Ticked};

use std::collections::HashMap;
use std::num::NonZeroU32;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use crossbeam_channel::{Receiver, Sender};

use crate::i18n::tr;
use crate::util::human_size;

/// Where a torrent comes from.
#[derive(Clone, Debug)]
pub enum Source {
    File(PathBuf),
    Magnet(String),
    #[cfg_attr(not(test), allow(dead_code))]
    Bytes(Vec<u8>),
}

impl Source {
    /// A path or a magnet link as given (on the command line, pasted).
    pub fn parse(s: &str) -> Option<Source> {
        let s = s.trim();
        if s.starts_with("magnet:") {
            Some(Source::Magnet(s.to_string()))
        } else if s.len() == 40 && s.chars().all(|c| c.is_ascii_hexdigit()) {
            // A bare info hash.
            Some(Source::Magnet(format!("magnet:?xt=urn:btih:{s}")))
        } else if is_torrent_file(Path::new(s)) {
            Some(Source::File(PathBuf::from(s)))
        } else {
            None
        }
    }
}

pub fn is_torrent_file(p: &Path) -> bool {
    p.extension().is_some_and(|e| e.eq_ignore_ascii_case("torrent"))
}

/// The torrent client.
#[derive(Clone, Debug, serde::Serialize, serde::Deserialize, PartialEq)]
#[serde(default)]
pub struct TorrentPrefs {
    /// Torrents and magnet links open in Polka (else in another app).
    pub enabled: bool,
    /// Where downloads go (None: the Downloads folder).
    pub folder: Option<std::path::PathBuf>,
    /// KiB a second (0: no limit).
    pub down: u32,
    pub up: u32,
    /// Torrents working at a time (0: all of them); the others wait.
    pub at_once: u32,
    /// Connections a torrent may have, those being made counted too.
    pub connections: u32,
    /// Go on sharing what's downloaded.
    pub seed: bool,
    /// Torrents left unfinished go on as Polka starts.
    pub autostart: bool,
}

impl Default for TorrentPrefs {
    fn default() -> Self {
        TorrentPrefs { enabled: true, folder: None, down: 0, up: 0, at_once: 3, connections: 40, seed: true, autostart: true }
    }
}

impl TorrentPrefs {
    /// Where downloads go (by default: Downloads/torrents).
    pub fn folder(&self) -> std::path::PathBuf {
        self.folder.clone().unwrap_or_else(|| dirs::download_dir().unwrap_or_else(|| dirs::home_dir().unwrap_or_else(|| "/".into()).join("Downloads")).join("torrents"))
    }

    /// The engine's settings by these.
    pub fn settings(&self) -> Settings {
        let env = |k: &str| std::env::var_os(k);
        Settings {
            folder: self.folder(),
            down: self.down,
            up: self.up,
            at_once: self.at_once,
            connections: self.connections,
            seed: self.seed,
            // (Tests: their own place, no internet.)
            data: env("POLKA_TORRENT_DATA").map_or_else(data_dir, PathBuf::from),
            local_only: env("POLKA_TORRENT_LOCAL").is_some(),
            peers: env("POLKA_TORRENT_PEERS").map(|s| s.to_string_lossy().split(',').filter_map(|a| a.parse().ok()).collect()).unwrap_or_default(),
        }
    }
}

/// What the engine is set to.
#[derive(Clone, Debug, PartialEq)]
pub struct Settings {
    /// Downloads go here unless chosen otherwise.
    pub folder: PathBuf,
    /// KiB a second (0: as fast as it goes).
    pub down: u32,
    pub up: u32,
    /// Torrents working at a time (0: all).
    pub at_once: u32,
    /// Connections of each.
    pub connections: u32,
    /// Go on sharing what's downloaded.
    pub seed: bool,
    /// Where the torrents are remembered between starts.
    pub data: PathBuf,
    /// No DHT, trackers, local discovery or port forwarding: peers only as
    /// given (tests).
    pub local_only: bool,
    /// Peers every torrent starts with (tests).
    pub peers: Vec<std::net::SocketAddr>,
}

/// What a torrent is doing.
#[derive(Clone, Debug, PartialEq)]
pub enum State {
    /// Checking what's there already, or finding peers for a magnet.
    Starting,
    Downloading,
    /// Done, and sharing it.
    Seeding,
    /// Done, not shared.
    Done,
    Paused,
    /// Not done, and waiting till fewer others work (`Settings::at_once`).
    Queued,
    Error(String),
    /// Its folder isn't there (its disk not plugged in): kept aside,
    /// stopped, till it is.
    Away,
}

#[derive(Clone, Debug, PartialEq)]
pub struct FileRow {
    pub path: String,
    pub len: u64,
    pub done: u64,
    /// Being downloaded (chosen).
    pub wanted: bool,
}

/// A torrent, as the page shows it.
#[derive(Clone, Debug, PartialEq)]
pub struct Item {
    pub id: usize,
    pub name: String,
    /// Where its files are (a folder of its own for many files).
    pub folder: PathBuf,
    /// Bytes chosen to download, and of them done.
    pub total: u64,
    pub done: u64,
    pub uploaded: u64,
    /// Bytes a second.
    pub down: f64,
    pub up: f64,
    pub peers: u32,
    pub seeders: u32,
    /// Seconds to go.
    pub eta: Option<u64>,
    pub state: State,
    pub files: Vec<FileRow>,
}

impl Item {
    pub fn fraction(&self) -> f32 {
        if self.total == 0 { 0.0 } else { (self.done as f64 / self.total as f64) as f32 }
    }

    /// Resumed by the button, not paused.
    pub fn stopped(&self) -> bool {
        matches!(self.state, State::Paused | State::Queued | State::Done | State::Error(_) | State::Away)
    }

    /// What the button does, in words.
    pub fn button(&self) -> &'static str {
        match self.state {
            State::Queued => tr("Start now"),
            _ if self.stopped() => tr("Resume"),
            _ => tr("Pause"),
        }
    }

    pub fn finished(&self) -> bool {
        matches!(self.state, State::Seeding | State::Done)
    }

    /// What it downloads into: the folder of many files, or the one file.
    pub fn root(&self) -> PathBuf {
        match &self.files[..] {
            [one] => self.folder.join(&one.path),
            _ => self.folder.clone(),
        }
    }

    /// Where its files go when `root` has been moved to `to`.
    pub fn folder_for(&self, to: &Path) -> PathBuf {
        if self.files.len() == 1 { to.parent().map_or_else(|| to.to_path_buf(), Path::to_path_buf) } else { to.to_path_buf() }
    }

    /// Where its files are seen in the panes: the folder of many files, or
    /// the folder holding a single one (and its name).
    pub fn reveal(&self) -> (PathBuf, Option<String>) {
        if self.files.len() == 1 {
            let p = self.folder.join(&self.files[0].path);
            let name = p.file_name().map(|n| n.to_string_lossy().into_owned());
            (p.parent().map_or_else(|| self.folder.clone(), Path::to_path_buf), name)
        } else {
            (self.folder.clone(), None)
        }
    }
}

/// A torrent's contents, looked at before it's added.
#[derive(Clone, Debug, PartialEq)]
pub enum Peek {
    /// Reading it; a magnet: finding peers that have its list.
    Waiting,
    Ready { name: String, files: Vec<(String, u64)>, bytes: Vec<u8> },
    Failed(String),
}

/// What the page reads.
#[derive(Clone, Debug, Default)]
pub struct Snapshot {
    /// The session is up.
    pub ready: bool,
    /// Another Polka has the torrents: waiting till it's closed.
    pub busy: bool,
    /// It couldn't start.
    pub error: Option<String>,
    pub items: Vec<Item>,
    pub peeks: HashMap<u64, Peek>,
    /// Torrents that finished downloading since last asked (their names).
    pub finished: Vec<String>,
    /// Something asked for went wrong (to be said once).
    pub failed: Vec<String>,
}

enum Req {
    Peek(u64, Source),
    Add { bytes: Vec<u8>, folder: PathBuf, only: Option<Vec<usize>> },
    Pause(usize),
    /// (By hand: ahead of the others.)
    Resume(usize, bool),
    Remove(usize, bool),
    /// Its files moved: on from `folder` (paused still, or not).
    Relocate(usize, PathBuf, bool),
    Set(Settings),
    Stop,
}

pub struct Engine {
    tx: Sender<Req>,
    pub snap: Arc<Mutex<Snapshot>>,
    pub settings: Settings,
    next_peek: u64,
    /// Paused while their files are moved (and whether they were already).
    moving: HashMap<usize, bool>,
}

impl Engine {
    /// The session started on a thread of its own; `wake` repaints.
    pub fn start(settings: Settings, wake: impl Fn() + Send + 'static) -> Engine {
        let (tx, rx) = crossbeam_channel::unbounded();
        let snap = Arc::new(Mutex::new(Snapshot::default()));
        let s2 = snap.clone();
        let set = settings.clone();
        std::thread::Builder::new()
            .name("torrents".into())
            .spawn(move || {
                let rt = match tokio::runtime::Builder::new_multi_thread().worker_threads(2).enable_all().thread_name("torrents-rt").build() {
                    Ok(rt) => rt,
                    Err(e) => {
                        s2.lock().unwrap().error = Some(e.to_string());
                        return wake();
                    }
                };
                rt.block_on(run(set, rx, s2, wake));
            })
            .expect("a thread");
        Engine { tx, snap, settings, next_peek: 1, moving: HashMap::new() }
    }

    /// Look inside a torrent (its name and files); its number.
    pub fn peek(&mut self, src: Source) -> u64 {
        let id = self.next_peek;
        self.next_peek += 1;
        self.snap.lock().unwrap().peeks.insert(id, Peek::Waiting);
        let _ = self.tx.send(Req::Peek(id, src));
        id
    }

    /// A look no longer needed.
    pub fn forget_peek(&self, id: u64) {
        self.snap.lock().unwrap().peeks.remove(&id);
    }

    pub fn peek_state(&self, id: u64) -> Option<Peek> {
        self.snap.lock().unwrap().peeks.get(&id).cloned()
    }

    /// Download a torrent looked at into `folder` (its own folder there
    /// for many files); `only`: the files chosen (None: all).
    pub fn add(&self, bytes: Vec<u8>, folder: PathBuf, only: Option<Vec<usize>>) {
        let _ = self.tx.send(Req::Add { bytes, folder, only });
    }

    pub fn pause(&self, id: usize) {
        let _ = self.tx.send(Req::Pause(id));
    }

    pub fn resume(&self, id: usize) {
        let _ = self.tx.send(Req::Resume(id, true));
    }

    /// Paused, or on again.
    pub fn toggle(&self, t: &Item) {
        if t.stopped() { self.resume(t.id) } else { self.pause(t.id) }
    }

    /// Off the list; with `files`, what it downloaded goes too.
    pub fn remove(&self, id: usize, files: bool) {
        let _ = self.tx.send(Req::Remove(id, files));
    }

    /// Its files were moved to `folder`: it goes on there (or stays
    /// paused).
    pub fn relocate(&self, id: usize, folder: PathBuf, paused: bool) {
        let _ = self.tx.send(Req::Relocate(id, folder, paused));
    }

    pub fn set(&mut self, s: Settings) {
        if s != self.settings {
            self.settings = s.clone();
            let _ = self.tx.send(Req::Set(s));
        }
    }

    pub fn items(&self) -> Vec<Item> {
        self.snap.lock().unwrap().items.clone()
    }

    /// Why there's no list, in words.
    pub fn trouble(&self) -> Option<String> {
        let s = self.snap.lock().unwrap();
        if s.busy {
            return Some(busy_text());
        }
        s.error.as_ref().map(|e| format!("{}: {e}", tr("The torrent client couldn't start")))
    }

    /// Files about to be moved: the torrents downloading into them pause.
    pub fn before_move(&mut self, paths: &[PathBuf]) {
        for t in self.items() {
            let root = t.root();
            if paths.iter().any(|p| root.starts_with(p)) && !self.moving.contains_key(&t.id) {
                let paused = matches!(t.state, State::Paused | State::Done);
                if !paused {
                    self.pause(t.id);
                }
                self.moving.insert(t.id, paused);
            }
        }
    }

    /// Files moved (`from` → `to`): torrents downloading into them go on
    /// from the new place.
    pub fn moved(&mut self, moved: &[(PathBuf, PathBuf)]) {
        if moved.is_empty() {
            return;
        }
        for t in self.items() {
            let root = t.root();
            let Some(to) = moved.iter().find_map(|(from, to)| root.strip_prefix(from).ok().map(|rest| if rest.as_os_str().is_empty() { to.clone() } else { to.join(rest) })) else { continue };
            let was_paused = self.moving.remove(&t.id).unwrap_or(matches!(t.state, State::Paused | State::Done));
            self.relocate(t.id, t.folder_for(&to), was_paused);
        }
    }

    /// No move goes on any more: those whose files stayed (it was
    /// cancelled, or failed) are on again.
    pub fn moves_over(&mut self) {
        for (id, paused) in std::mem::take(&mut self.moving) {
            if !paused {
                let _ = self.tx.send(Req::Resume(id, false));
            }
        }
    }

    /// Finished and failed since last asked.
    pub fn take_news(&self) -> (Vec<String>, Vec<String>) {
        let mut s = self.snap.lock().unwrap();
        (std::mem::take(&mut s.finished), std::mem::take(&mut s.failed))
    }
}

impl Drop for Engine {
    fn drop(&mut self) {
        let _ = self.tx.send(Req::Stop);
    }
}

fn limit(kib: u32) -> Option<NonZeroU32> {
    NonZeroU32::new(kib.saturating_mul(1024))
}

/// Where a torrent's files go: `folder`, or a folder named after it there
/// when it has many.
pub fn target_folder(folder: &Path, name: &str, files: usize) -> PathBuf {
    if files > 1 { folder.join(sanitize(name)) } else { folder.to_path_buf() }
}

/// A name made safe as one folder's.
fn sanitize(name: &str) -> String {
    let s: String = name.chars().map(|c| if c == '/' || c == '\0' { '_' } else { c }).collect();
    let s = s.trim().trim_matches('.').to_string();
    if s.is_empty() { "torrent".into() } else { s }
}

fn busy_text() -> String {
    tr("Another Polka has the torrents. They go on here once it's closed.").to_string()
}

/// The list is one Polka's at a time (the window's, the terminal's): two
/// sessions would write over each other's. None: another one has it. The
/// system lets go of the lock when the program ends, however it ends.
fn take(data: &Path) -> Option<Option<std::fs::File>> {
    let file = std::fs::OpenOptions::new().create(true).truncate(false).write(true).open(data.join("lock"));
    match file.map(|f| (f.try_lock(), f)) {
        Ok((Ok(()), f)) => Some(Some(f)),
        Ok((Err(std::fs::TryLockError::WouldBlock), _)) => None,
        // (A file system without locks: as it was before there were any.)
        Ok((Err(std::fs::TryLockError::Error(e)), _)) | Err(e) => {
            crate::log::line(format!("torrents: no lock: {e}"));
            Some(None)
        }
    }
}

async fn run(mut set: Settings, rx: Receiver<Req>, snap: Arc<Mutex<Snapshot>>, wake: impl Fn() + Send + 'static) {
    let _ = std::fs::create_dir_all(&set.data);
    let _ = std::fs::create_dir_all(&set.folder);
    // Held till the end; waited for while another Polka has it.
    let _lock = loop {
        if let Some(l) = take(&set.data) {
            break l;
        }
        if !std::mem::replace(&mut snap.lock().unwrap().busy, true) {
            wake();
        }
        for _ in 0..4 {
            tokio::time::sleep(Duration::from_millis(125)).await;
            while let Ok(r) = rx.try_recv() {
                match r {
                    Req::Stop => return,
                    Req::Set(s) => set = s,
                    Req::Peek(id, _) => {
                        snap.lock().unwrap().peeks.insert(id, Peek::Failed(busy_text()));
                        wake();
                    }
                    Req::Add { .. } => {
                        snap.lock().unwrap().failed.push(busy_text());
                        wake();
                    }
                    // (Nothing's listed.)
                    Req::Pause(_) | Req::Resume(..) | Req::Remove(..) | Req::Relocate(..) => {}
                }
            }
        }
    };
    snap.lock().unwrap().busy = false;
    while let Some(s) = session(set, &rx, &snap, &wake).await {
        set = s;
    }
}

/// One session, till it's stopped, or to be started anew with the settings
/// returned (the connections a torrent may have are fixed as it's made).
async fn session(mut set: Settings, rx: &Receiver<Req>, snap: &Arc<Mutex<Snapshot>>, wake: &(impl Fn() + Send + 'static)) -> Option<Settings> {
    use librqbit::{AddTorrent, AddTorrentOptions, AddTorrentResponse, Session, SessionOptions, SessionPersistenceConfig};
    let mut away = set_aside(&set.data);
    let data = set.data.clone();
    let away_items = |away: &[Away]| away.iter().enumerate().map(|(k, a)| away_item(&data, k, a)).collect::<Vec<_>>();
    let mut shown_away = away_items(&away);
    let mut opts = SessionOptions {
        fastresume: true,
        persistence: Some(SessionPersistenceConfig::Json { folder: Some(set.data.clone()) }),
        ratelimits: librqbit::limits::LimitsConfig { download_bps: limit(set.down), upload_bps: limit(set.up) },
        listen: Some(librqbit::ListenerOptions { enable_upnp_port_forwarding: !set.local_only, ..Default::default() }),
        peer_limit: Some(set.connections.clamp(5, 1000) as usize),
        client_name_and_version: Some(format!("Polka {}", env!("CARGO_PKG_VERSION"))),
        ..Default::default()
    };
    if set.local_only {
        opts.dht = None;
        opts.disable_trackers = true;
        opts.disable_local_service_discovery = true;
        opts.listen = Some(librqbit::ListenerOptions { listen_addr: ([127, 0, 0, 1], 0).into(), enable_upnp_port_forwarding: false, ..Default::default() });
    }
    let session = match Session::new_with_opts(set.folder.clone(), opts).await {
        Ok(s) => s,
        Err(e) => {
            snap.lock().unwrap().error = Some(format!("{e:#}"));
            wake();
            return None;
        }
    };
    snap.lock().unwrap().ready = true;
    wake();
    let peers = set.peers.clone();
    // Done downloading before: (said, stopped for not seeding).
    let mut was_done: HashMap<usize, bool> = HashMap::new();
    let mut first = true;
    // There at the start, or back from aside: not news when found done.
    let mut back: std::collections::HashSet<usize> = session.with_torrents(|it| it.map(|(id, _)| id).collect());
    // Stopped till it's their turn (by hash: they're remembered), and those
    // started by hand, which go first.
    let mut waiting = load_waiting(&set.data);
    let mut by_hand: Vec<usize> = Vec::new();
    let hash = |id: usize| session.get(id.into()).map(|h| h.info_hash().as_string());
    // Put on the list paused, and their files being checked: started before
    // that's over, the session would leave them stopped for good.
    let mut checked: std::collections::HashSet<usize> = session.with_torrents(|it| it.filter(|(_, h)| h.is_paused()).map(|(id, _)| id).collect());
    // Held by what's being looked at: it needs this session.
    let at_work = Arc::new(());
    let mut anew: Option<std::time::Instant> = None;
    let mut ticks = 0u32;
    let mut tick = tokio::time::interval(Duration::from_millis(250));
    let mut last_items: Vec<Item> = Vec::new();
    loop {
        tick.tick().await;
        // What's asked.
        let mut stop = false;
        while let Ok(r) = rx.try_recv() {
            match r {
                Req::Stop => stop = true,
                Req::Peek(id, src) => {
                    let (s, snap, at_work) = (session.clone(), snap.clone(), at_work.clone());
                    tokio::spawn(async move {
                        let _at_work = at_work;
                        let add = match &src {
                            Source::File(p) => match std::fs::read(p) {
                                Ok(b) => AddTorrent::from_bytes(b),
                                Err(e) => {
                                    snap.lock().unwrap().peeks.insert(id, Peek::Failed(e.to_string()));
                                    return;
                                }
                            },
                            Source::Bytes(b) => AddTorrent::from_bytes(b.clone()),
                            Source::Magnet(m) => AddTorrent::from_url(m.clone()),
                        };
                        let res = s.add_torrent(add, Some(AddTorrentOptions { list_only: true, ..Default::default() })).await;
                        let peek = match res {
                            // (Only looking, the session doesn't say it has it.)
                            Ok(AddTorrentResponse::ListOnly(l)) if s.get(l.info_hash.into()).is_some() => {
                                Peek::Failed(format!("already:{}", l.info.name().map(|n| n.into_owned()).unwrap_or_default()))
                            }
                            Ok(AddTorrentResponse::ListOnly(l)) => {
                                let name = l.info.name().map(|n| n.into_owned()).unwrap_or_else(|| "torrent".into());
                                let files = l.info.iter_file_details().map(|f| (f.filename.to_string(), f.len)).collect();
                                Peek::Ready { name, files, bytes: l.torrent_bytes.to_vec() }
                            }
                            Ok(AddTorrentResponse::AlreadyManaged(_, h)) => Peek::Failed(format!("already:{}", h.name().unwrap_or_default())),
                            Ok(AddTorrentResponse::Added(..)) => Peek::Failed("added".into()),
                            Err(e) => Peek::Failed(format!("{e:#}")),
                        };
                        // (Forgotten meanwhile: no longer wanted.)
                        let mut g = snap.lock().unwrap();
                        if g.peeks.contains_key(&id) {
                            g.peeks.insert(id, peek);
                        }
                    });
                }
                // (One after another: the session gives two added at once the
                // same number, and one of them is lost.)
                Req::Add { bytes, folder, only } => {
                    let initial_peers = (!peers.is_empty()).then(|| peers.clone());
                    let opts = AddTorrentOptions { output_folder: Some(folder.to_string_lossy().into_owned()), only_files: only, overwrite: true, paused: true, initial_peers, ..Default::default() };
                    // (Waiting for its turn at first, which may be at once.)
                    match session.add_torrent(AddTorrent::from_bytes(bytes), Some(opts)).await {
                        Ok(AddTorrentResponse::Added(id, h)) => {
                            checked.insert(id);
                            waiting.insert(h.info_hash().as_string());
                            save_waiting(&set.data, &waiting);
                        }
                        Ok(_) => {}
                        Err(e) => snap.lock().unwrap().failed.push(format!("{e:#}")),
                    }
                }
                // (Set aside: nothing running to pause or move on.)
                Req::Pause(id) | Req::Relocate(id, ..) if id >= AWAY => {}
                Req::Pause(id) => {
                    by_hand.retain(|h| *h != id);
                    if hash(id).is_some_and(|h| waiting.remove(&h)) {
                        save_waiting(&set.data, &waiting);
                    }
                    if let Some(h) = session.get(id.into()).filter(|h| !h.is_paused()) {
                        let _ = session.pause(&h).await;
                    }
                }
                Req::Resume(id, _) if id >= AWAY => {
                    let Some(a) = away.get(id - AWAY).cloned() else { continue };
                    // Its disk here, the folder alone gone: downloaded anew.
                    if !a.folder.exists() && !a.folder.parent().is_some_and(Path::exists) {
                        snap.lock().unwrap().failed.push(format!("{}: {}", tr("Its disk isn't connected"), a.folder.display()));
                        continue;
                    }
                    if let Some(id) = bring_back(&session, &set.data, &a, false, &peers, snap).await {
                        back.insert(id);
                        away.retain(|o| o.hash != a.hash);
                        save_away(&set.data, &away);
                        shown_away = away_items(&away);
                    }
                }
                Req::Resume(id, first) => {
                    if let Some(h) = session.get(id.into()) {
                        // Resumed by hand: shared again, if done.
                        was_done.insert(id, true);
                        if first {
                            by_hand.retain(|h| *h != id);
                            by_hand.insert(0, id);
                        }
                        // (Its turn comes below, at once if there's room.)
                        if h.is_paused() {
                            waiting.insert(h.info_hash().as_string());
                        } else if let Err(e) = session.unpause(&h).await {
                            snap.lock().unwrap().failed.push(format!("{e:#}"));
                        }
                    }
                }
                Req::Relocate(id, folder, paused) => {
                    // Off the list (its files stay), on again from the new
                    // place: what's there is checked, the rest comes.
                    let Some(h) = session.get(id.into()) else { continue };
                    let Ok(bytes) = h.with_metadata(|m| m.torrent_bytes.clone()) else { continue };
                    let only = h.only_files();
                    let done = was_done.remove(&id);
                    if let Err(e) = session.delete(id.into(), false).await {
                        snap.lock().unwrap().failed.push(format!("{e:#}"));
                        continue;
                    }
                    let initial_peers = (!peers.is_empty()).then(|| peers.clone());
                    let opts = AddTorrentOptions { output_folder: Some(folder.to_string_lossy().into_owned()), only_files: only, overwrite: true, paused, initial_peers, ..Default::default() };
                    match session.add_torrent(AddTorrent::from_bytes(bytes), Some(opts)).await {
                        // (Done already: not news again.)
                        Ok(r) => {
                            if let Some(h) = r.into_handle() {
                                if paused {
                                    checked.insert(h.id());
                                }
                                if let Some(d) = done {
                                    was_done.insert(h.id(), d);
                                }
                                by_hand.iter_mut().filter(|b| **b == id).for_each(|b| *b = h.id());
                            }
                        }
                        Err(e) => snap.lock().unwrap().failed.push(format!("{e:#}")),
                    }
                }
                Req::Remove(id, _) if id >= AWAY => {
                    if id - AWAY < away.len() {
                        let a = away.remove(id - AWAY);
                        for ext in ["torrent", "bitv"] {
                            let _ = std::fs::remove_file(set.data.join(format!("{}.{ext}", a.hash)));
                        }
                        save_away(&set.data, &away);
                        shown_away = away_items(&away);
                        if waiting.remove(&a.hash) {
                            save_waiting(&set.data, &waiting);
                        }
                    }
                }
                Req::Remove(id, files) => {
                    by_hand.retain(|h| *h != id);
                    if hash(id).is_some_and(|h| waiting.remove(&h)) {
                        save_waiting(&set.data, &waiting);
                    }
                    if let Err(e) = session.delete(id.into(), files).await {
                        snap.lock().unwrap().failed.push(format!("{e:#}"));
                    }
                    was_done.remove(&id);
                }
                Req::Set(s) => {
                    session.ratelimits.set_download_bps(limit(s.down));
                    session.ratelimits.set_upload_bps(limit(s.up));
                    // (Not at each step on the way to the number wanted.)
                    if s.connections != set.connections {
                        anew = Some(std::time::Instant::now() + Duration::from_millis(1500));
                    }
                    set = s;
                }
            }
        }
        if stop {
            session.stop().await;
            return None;
        }
        if anew.is_some_and(|t| std::time::Instant::now() >= t) && Arc::strong_count(&at_work) == 1 {
            session.stop().await;
            return Some(set);
        }
        // Set aside, their disk plugged in again: on as they were.
        ticks += 1;
        if ticks % 8 == 0 && away.iter().any(|a| a.folder.exists()) {
            for a in away.clone().into_iter().filter(|a| a.folder.exists()) {
                if let Some(id) = bring_back(&session, &set.data, &a, a.paused, &peers, &snap).await {
                    back.insert(id);
                    if a.paused {
                        checked.insert(id);
                    }
                    away.retain(|o| o.hash != a.hash);
                }
            }
            save_away(&set.data, &away);
            shown_away = away_items(&away);
        }
        // What the torrents are doing.
        let mut to_pause = Vec::new();
        let mut finished = Vec::new();
        let mut items: Vec<Item> = session.with_torrents(|it| it.map(|(id, h)| item(id, h)).collect());
        for i in &items {
            let done = i.total > 0 && i.done >= i.total && !matches!(i.state, State::Starting | State::Error(_));
            if back.contains(&i.id) {
                if i.state == State::Starting {
                    continue;
                }
                back.remove(&i.id);
                if done {
                    was_done.insert(i.id, false);
                }
            }
            match was_done.get(&i.id) {
                None => {
                    // (Known already at the start: not news.)
                    if done && !first {
                        finished.push(i.name.clone());
                    }
                    if done && !set.seed && i.state == State::Seeding && !first {
                        to_pause.push(i.id);
                    }
                    if done {
                        was_done.insert(i.id, false);
                    }
                }
                Some(_) => {}
            }
            if !done {
                was_done.remove(&i.id);
            }
        }
        for id in &to_pause {
            if let Some(h) = session.get((*id).into()) {
                let _ = session.pause(&h).await;
            }
        }
        checked.retain(|id| items.iter().any(|i| i.id == *id && i.state == State::Starting));
        // Whose turn it is: started by hand, then those with something to
        // download, then those sharing; the older first.
        let before = waiting.clone();
        let mut turns: Vec<(usize, bool, usize, bool)> = Vec::new();
        for i in &items {
            let Some(h) = session.get(i.id.into()) else { continue };
            let (key, paused) = (h.info_hash().as_string(), h.is_paused());
            let done = i.total > 0 && i.done >= i.total;
            if matches!(i.state, State::Error(_)) && !paused {
                waiting.remove(&key);
            } else if to_pause.contains(&i.id) || (paused && done && !set.seed && was_done.get(&i.id) != Some(&true)) {
                // Downloaded, and not to be shared.
                waiting.remove(&key);
            } else if !paused || waiting.contains(&key) {
                turns.push((by_hand.iter().position(|b| *b == i.id).unwrap_or(usize::MAX), done, i.id, paused));
            }
        }
        turns.sort();
        let room = if set.at_once == 0 { usize::MAX } else { set.at_once as usize };
        let (go, wait) = turns.split_at(room.min(turns.len()));
        for (.., id, paused) in wait {
            if let Some(h) = session.get((*id).into()) {
                waiting.insert(h.info_hash().as_string());
                if !paused {
                    let _ = session.pause(&h).await;
                }
            }
        }
        let mut starting = Vec::new();
        for (.., id, paused) in go {
            if *paused {
                starting.push(*id);
            }
            if let Some(h) = session.get((*id).into()).filter(|_| !checked.contains(id)) {
                waiting.remove(&h.info_hash().as_string());
                if *paused {
                    if let Err(e) = session.unpause(&h).await {
                        snap.lock().unwrap().failed.push(format!("{e:#}"));
                    }
                }
            }
        }
        if waiting != before {
            save_waiting(&set.data, &waiting);
        }
        for i in &mut items {
            if starting.contains(&i.id) {
                i.state = State::Starting;
            } else if matches!(i.state, State::Starting | State::Downloading | State::Paused) && hash(i.id).is_some_and(|h| waiting.contains(&h)) {
                i.state = State::Queued;
            }
        }
        first = false;
        items.extend(shown_away.iter().cloned());
        let changed = items != last_items;
        {
            let mut g = snap.lock().unwrap();
            g.items = items.clone();
            g.finished.extend(finished.iter().cloned());
        }
        if changed || !finished.is_empty() || snap.lock().unwrap().peeks.values().any(|p| *p != Peek::Waiting) {
            wake();
        }
        last_items = items;
    }
}

fn away_fallback(k: usize, a: &Away, name: String) -> Item {
    Item { id: AWAY + k, name, folder: a.folder.clone(), total: 0, done: 0, uploaded: 0, down: 0.0, up: 0.0, peers: 0, seeders: 0, eta: None, state: State::Away, files: Vec::new() }
}

/// A torrent set aside, on the session's list again. Its id there.
async fn bring_back(session: &std::sync::Arc<librqbit::Session>, data: &Path, a: &Away, paused: bool, peers: &[std::net::SocketAddr], snap: &Arc<Mutex<Snapshot>>) -> Option<usize> {
    use librqbit::{AddTorrent, AddTorrentOptions};
    let bytes = match std::fs::read(data.join(format!("{}.torrent", a.hash))) {
        Ok(b) => b,
        Err(e) => {
            snap.lock().unwrap().failed.push(format!("{e:#}"));
            return None;
        }
    };
    let initial_peers = (!peers.is_empty()).then(|| peers.to_vec());
    let opts = AddTorrentOptions { output_folder: Some(a.folder.to_string_lossy().into_owned()), only_files: a.only.clone(), overwrite: true, paused, initial_peers, ..Default::default() };
    match session.add_torrent(AddTorrent::from_bytes(bytes), Some(opts)).await {
        Ok(r) => r.into_handle().map(|h| h.id()),
        Err(e) => {
            snap.lock().unwrap().failed.push(format!("{e:#}"));
            None
        }
    }
}

/// A torrent as the page shows it.
fn item(id: usize, h: &librqbit::ManagedTorrent) -> Item {
    use librqbit::TorrentStatsState as S;
    let st = h.stats();
    let only = h.only_files();
    let mut files = Vec::new();
    let _ = h.with_metadata(|m| {
        files = m
            .file_infos
            .iter()
            .enumerate()
            .filter(|(_, f)| !f.attrs.padding)
            .map(|(i, f)| FileRow {
                path: f.relative_filename.to_string_lossy().into_owned(),
                len: f.len,
                done: st.file_progress.get(i).copied().unwrap_or(0),
                wanted: only.as_ref().is_none_or(|o| o.contains(&i)),
            })
            .collect();
    });
    let name = h.name().unwrap_or_else(|| tr_fallback(&h.info_hash().as_string()));
    let live = st.live.as_ref();
    // What's chosen: its size and how much of it is here.
    let (total, done) = if files.is_empty() {
        (st.total_bytes, st.progress_bytes)
    } else {
        files.iter().filter(|f| f.wanted).fold((0, 0), |(t, d), f| (t + f.len, d + f.done.min(f.len)))
    };
    let finished = st.finished || (total > 0 && done >= total);
    let state = match st.state {
        S::Initializing { .. } => State::Starting,
        S::Paused => State::Paused,
        S::Error => State::Error(st.error.clone().unwrap_or_default()),
        S::Live if finished => State::Seeding,
        S::Live => State::Downloading,
    };
    let state = if state == State::Paused && finished { State::Done } else { state };
    Item {
        id,
        name,
        folder: h.output_folder().to_path_buf(),
        total,
        done,
        uploaded: st.uploaded_bytes,
        down: live.map_or(0.0, |l| l.download_speed.mbps * 1024.0 * 1024.0),
        up: live.map_or(0.0, |l| l.upload_speed.mbps * 1024.0 * 1024.0),
        peers: live.map_or(0, |l| l.snapshot.peer_stats.live),
        seeders: live.map_or(0, |l| l.snapshot.peer_stats.live_seeders),
        eta: None,
        state,
        files,
    }
    .with_eta()
}

fn tr_fallback(hash: &str) -> String {
    hash.chars().take(12).collect()
}

impl Item {
    /// Time to go from what's left and the speed.
    fn with_eta(mut self) -> Item {
        self.eta = (self.state == State::Downloading && self.down > 1.0).then(|| ((self.total.saturating_sub(self.done)) as f64 / self.down) as u64);
        self
    }
}

/// How a torrent is doing, in words.
pub fn state_line(t: &Item) -> String {
    let size = if t.finished() { human_size(t.total) } else { format!("{} / {}", human_size(t.done), human_size(t.total)) };
    let pct = format!("{:.0}%", t.fraction() * 100.0);
    match &t.state {
        State::Starting => format!("{} · {}", tr("Starting…"), size),
        State::Paused => format!("{} · {pct} · {size}", tr("Paused")),
        State::Queued => format!("{} · {pct} · {size}", tr("Waiting for its turn")),
        State::Done => format!("{} · {size}", tr("Downloaded")),
        State::Error(e) => format!("{}: {e}", tr("Error")),
        State::Away => format!("{} · {pct} · {size} · {}", tr("Stopped: its disk isn't connected"), t.folder.display()),
        State::Seeding => format!("{} · {size} · ↑ {} · {} {}", tr("Sharing"), speed(t.up), tr("peers:"), t.peers),
        State::Downloading => {
            let mut s = format!("{pct} · {size} · ↓ {} ↑ {} · {} {}", speed(t.down), speed(t.up), tr("peers:"), t.peers);
            if let Some(e) = t.eta {
                s.push_str(&format!(" · {} {}", eta(e), tr("left")));
            }
            s
        }
    }
}

/// "1.5 MB/s".
pub fn speed(bps: f64) -> String {
    format!("{}/s", human_size(bps.max(0.0) as u64))
}

/// "2 h 5 min", "4 min", "30 s".
pub fn eta(secs: u64) -> String {
    let (h, m, s) = (secs / 3600, secs / 60 % 60, secs % 60);
    if h > 99 {
        "∞".into()
    } else if h > 0 {
        format!("{h} {} {m} {}", tr("h"), tr("min"))
    } else if m > 0 {
        format!("{m} {}", tr("min"))
    } else {
        format!("{s} {}", tr("s"))
    }
}

/// The speed limits offered (KiB a second; 0: none).
pub const LIMITS: [u32; 10] = [0, 128, 256, 512, 1024, 2048, 5120, 10240, 20480, 51200];

/// A limit's name.
pub fn limit_name(kib: u32) -> String {
    if kib == 0 { tr("No limit").to_string() } else { speed(kib as f64 * 1024.0) }
}

/// The next limit up or down from `kib`.
pub fn step_limit(kib: u32, d: isize) -> u32 {
    step_in(&LIMITS, kib, d)
}

/// How many torrents at a time are offered (0: all), and how many
/// connections for each. All of them together are what a home router has to
/// bear: some stop taking new ones at a few hundred.
pub const AT_ONCE: [u32; 9] = [0, 1, 2, 3, 4, 5, 8, 12, 20];
pub const CONNECTIONS: [u32; 8] = [10, 20, 40, 60, 80, 128, 200, 400];

pub fn step_in(offered: &[u32], now: u32, d: isize) -> u32 {
    let i = offered.iter().position(|l| *l >= now).unwrap_or(offered.len() - 1) as isize;
    offered[(i + d).rem_euclid(offered.len() as isize) as usize]
}

/// Where the session remembers its torrents.
pub fn data_dir() -> PathBuf {
    dirs::data_dir().unwrap_or_else(|| PathBuf::from("/tmp")).join("polka").join("torrents")
}

/// Torrents remembered from before (worth starting the session for).
pub fn any_remembered(data: &Path) -> bool {
    std::fs::read_to_string(data.join("session.json")).is_ok_and(|s| s.contains("info_hash")) || !load_away(data).is_empty()
}

// ------------------------------------------------------------ set aside

/// Ids from here on are torrents set aside (`State::Away`).
const AWAY: usize = 1 << 40;

/// A torrent whose folder was missing at the start (its disk not plugged
/// in). Off the session's list, as the session can't start it and would
/// lose it; its .torrent and what's downloaded (.bitv) stay beside.
#[derive(serde::Serialize, serde::Deserialize, Clone, Debug, PartialEq)]
struct Away {
    hash: String,
    folder: PathBuf,
    only: Option<Vec<usize>>,
    paused: bool,
}

/// The torrents waiting for their turn (by hash). The session remembers
/// them as paused: this tells them from those paused by hand.
fn load_waiting(data: &Path) -> std::collections::BTreeSet<String> {
    std::fs::read_to_string(data.join("waiting.json")).ok().and_then(|s| serde_json::from_str(&s).ok()).unwrap_or_default()
}

fn save_waiting(data: &Path, waiting: &std::collections::BTreeSet<String>) {
    let (path, tmp) = (data.join("waiting.json"), data.join("waiting.json.tmp"));
    if waiting.is_empty() {
        let _ = std::fs::remove_file(path);
    } else if serde_json::to_string(waiting).is_ok_and(|t| std::fs::write(&tmp, t).is_ok()) {
        let _ = std::fs::rename(tmp, path);
    }
}

fn load_away(data: &Path) -> Vec<Away> {
    std::fs::read_to_string(data.join("away.json")).ok().and_then(|s| serde_json::from_str(&s).ok()).unwrap_or_default()
}

fn save_away(data: &Path, away: &[Away]) {
    let path = data.join("away.json");
    if away.is_empty() {
        let _ = std::fs::remove_file(path);
        return;
    }
    if let Ok(text) = serde_json::to_string_pretty(away) {
        let tmp = data.join("away.json.tmp");
        if std::fs::write(&tmp, text).is_ok() {
            let _ = std::fs::rename(tmp, path);
        }
    }
}

/// Before the session starts: the torrents whose folder is gone taken off
/// its list into away.json (with those set aside before).
fn set_aside(data: &Path) -> Vec<Away> {
    let mut away = load_away(data);
    let path = data.join("session.json");
    let Some(mut v) = std::fs::read_to_string(&path).ok().and_then(|t| serde_json::from_str::<serde_json::Value>(&t).ok()) else { return away };
    let Some(map) = v.get_mut("torrents").and_then(|t| t.as_object_mut()) else { return away };
    let gone: Vec<String> = map.iter().filter(|(_, t)| t["output_folder"].as_str().is_some_and(|f| !Path::new(f).exists())).map(|(k, _)| k.clone()).collect();
    if gone.is_empty() {
        return away;
    }
    for k in gone {
        let Some(t) = map.remove(&k) else { continue };
        let Some(hash) = t["info_hash"].as_str() else { continue };
        let only = t["only_files"].as_array().map(|a| a.iter().filter_map(|n| n.as_u64().map(|n| n as usize)).collect());
        let a = Away { hash: hash.to_string(), folder: PathBuf::from(t["output_folder"].as_str().unwrap_or_default()), only, paused: t["is_paused"].as_bool().unwrap_or(false) };
        away.retain(|o| o.hash != a.hash);
        away.push(a);
    }
    // The list without them first: losing that is worse than a double.
    save_away(data, &away);
    if let Ok(text) = serde_json::to_string(&v) {
        let tmp = data.join("session.json.polka-tmp");
        if std::fs::write(&tmp, text).is_ok() {
            let _ = std::fs::rename(tmp, &path);
        }
    }
    away
}

/// A torrent set aside, as the page shows it (from its .torrent, and what
/// its .bitv says is downloaded).
fn away_item(data: &Path, k: usize, a: &Away) -> Item {
    let bytes = std::fs::read(data.join(format!("{}.torrent", a.hash))).unwrap_or_default();
    let mut name = tr_fallback(&a.hash);
    let mut files = Vec::new();
    let mut piece = 0u64;
    if let Ok(t) = librqbit::torrent_from_bytes(&bytes) {
        piece = t.info.data.piece_length as u64;
        let Ok(info) = t.info.data.validate() else { return away_fallback(k, a, name) };
        if let Some(n) = info.name() {
            name = n.into_owned();
        }
        files = info
            .iter_file_details()
            .enumerate()
            .filter(|(_, f)| !f.attrs().padding)
            .map(|(i, f)| FileRow { path: f.filename.to_string(), len: f.len, done: 0, wanted: a.only.as_ref().is_none_or(|o| o.contains(&i)) })
            .collect();
    }
    let total: u64 = files.iter().filter(|f| f.wanted).map(|f| f.len).sum();
    let pieces: u64 = std::fs::read(data.join(format!("{}.bitv", a.hash))).map(|b| b.iter().map(|x| x.count_ones() as u64).sum()).unwrap_or(0);
    Item {
        id: AWAY + k,
        name,
        folder: a.folder.clone(),
        total,
        done: (pieces * piece).min(total),
        uploaded: 0,
        down: 0.0,
        up: 0.0,
        peers: 0,
        seeders: 0,
        eta: None,
        state: State::Away,
        files,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sources_and_folders() {
        assert!(matches!(Source::parse(" magnet:?xt=urn:btih:abc "), Some(Source::Magnet(m)) if m == "magnet:?xt=urn:btih:abc"));
        let hash = "0123456789abcdef0123456789abcdef01234567";
        assert!(matches!(Source::parse(hash), Some(Source::Magnet(m)) if m.ends_with(hash)));
        assert!(matches!(Source::parse("/x/a.TORRENT"), Some(Source::File(_))));
        assert!(Source::parse("/x/a.txt").is_none());
        assert_eq!(target_folder(Path::new("/d"), "Big / set", 3), PathBuf::from("/d/Big _ set"));
        assert_eq!(target_folder(Path::new("/d"), "one.iso", 1), PathBuf::from("/d"));
        assert_eq!(target_folder(Path::new("/d"), "..", 2), PathBuf::from("/d/torrent"));
    }

    #[test]
    fn limits_step_round() {
        assert_eq!(step_limit(0, 1), 128);
        assert_eq!(step_limit(0, -1), 51200);
        assert_eq!(step_limit(51200, 1), 0);
        assert_eq!(step_limit(300, 1), 1024);
        assert_eq!(step_limit(512, -1), 256);
    }

    /// A file shared by one session, downloaded by the engine over
    /// localhost, chosen files only.
    #[test]
    fn downloads_from_a_peer() {
        let base = std::env::temp_dir().join(format!("polka-torrent-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        let src = base.join("src/set");
        std::fs::create_dir_all(&src).unwrap();
        let a: Vec<u8> = (0..300_000u32).map(|i| (i * 7 % 251) as u8).collect();
        std::fs::write(src.join("a.bin"), &a).unwrap();
        std::fs::write(src.join("b.txt"), b"not wanted").unwrap();
        // The other side: shares it.
        let rt = tokio::runtime::Runtime::new().unwrap();
        let (seeder, bytes, addr) = rt.block_on(async {
            let opts = librqbit::SessionOptions {
                dht: None,
                disable_trackers: true,
                disable_local_service_discovery: true,
                persistence: None,
                listen: Some(librqbit::ListenerOptions { listen_addr: ([127, 0, 0, 1], 0).into(), enable_upnp_port_forwarding: false, ..Default::default() }),
                ..Default::default()
            };
            let s = librqbit::Session::new_with_opts(base.join("src"), opts).await.unwrap();
            let (t, h) = s.create_and_serve_torrent(&src, librqbit::CreateTorrentOptions { name: None, trackers: vec![], piece_length: Some(16384) }).await.unwrap();
            h.wait_until_initialized().await.unwrap();
            let addr = s.listen_addr().unwrap();
            (s, t.as_bytes().unwrap().to_vec(), addr)
        });
        let set = Settings { folder: base.join("dl"), down: 0, up: 0, at_once: 0, connections: 40, seed: false, data: base.join("data"), local_only: true, peers: vec![addr] };
        let mut e = Engine::start(set, || {});
        let id = e.peek(Source::Bytes(bytes));
        let mut peek = None;
        for _ in 0..200 {
            if let Some(p @ Peek::Ready { .. }) = e.peek_state(id) {
                peek = Some(p);
                break;
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        let Some(Peek::Ready { name, files, bytes }) = peek else { panic!("no look inside: {:?}", e.peek_state(id)) };
        assert_eq!(name, "set");
        let mut names: Vec<&str> = files.iter().map(|f| f.0.as_str()).collect();
        names.sort();
        assert_eq!(names, ["a.bin", "b.txt"]);
        let want = files.iter().position(|f| f.0 == "a.bin").unwrap();
        let folder = target_folder(&base.join("dl"), &name, files.len());
        // (The other side, as a peer: no DHT nor trackers here.)
        e.add(bytes, folder.clone(), Some(vec![want]));
        let mut got = None;
        for _ in 0..400 {
            if let Some(it) = e.items().into_iter().next() {
                if it.finished() {
                    got = Some(it);
                    break;
                }
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        drop(seeder);
        let it = got.unwrap_or_else(|| panic!("not downloaded: {:?}", e.items()));
        assert_eq!(it.folder, folder);
        assert_eq!(std::fs::read(folder.join("a.bin")).unwrap(), a);
        // (b.txt shares a.bin's last piece: written all the same, as
        // torrents do; it's just not asked for.)
        let rows: Vec<(String, bool)> = it.files.iter().map(|f| (f.path.clone(), f.wanted)).collect();
        assert!(rows.contains(&("a.bin".into(), true)) && rows.contains(&("b.txt".into(), false)), "{rows:?}");
        assert_eq!(it.total, a.len() as u64, "counted what wasn't chosen");
        let (fin, _) = e.take_news();
        assert_eq!(fin, vec!["set".to_string()]);
        // Not seeding: stopped once done.
        std::thread::sleep(Duration::from_millis(800));
        assert!(matches!(e.items()[0].state, State::Done), "{:?}", e.items()[0].state);
        // Gone, with its files.
        e.remove(it.id, true);
        std::thread::sleep(Duration::from_millis(800));
        assert!(e.items().is_empty());
        assert!(!folder.join("a.bin").exists());
        drop(e);
        let _ = std::fs::remove_dir_all(&base);
    }
}


#[cfg(test)]
mod lock_tests {
    use super::*;

    /// The second engine on the same list waits, and takes over.
    #[test]
    fn one_polka_at_a_time() {
        let base = std::env::temp_dir().join(format!("polka-torrent-lock-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        let set = Settings { folder: base.join("dl"), down: 0, up: 0, at_once: 0, connections: 40, seed: false, data: base.join("data"), local_only: true, peers: vec![] };
        let until = |what: &str, ok: &dyn Fn() -> bool| {
            for _ in 0..400 {
                if ok() {
                    return;
                }
                std::thread::sleep(Duration::from_millis(25));
            }
            panic!("{what}");
        };
        let state = |e: &Engine| {
            let s = e.snap.lock().unwrap();
            (s.ready, s.busy)
        };
        let first = Engine::start(set.clone(), || {});
        until("the first starts", &|| state(&first) == (true, false));
        let mut second = Engine::start(set.clone(), || {});
        until("the second waits", &|| state(&second) == (false, true));
        assert!(second.trouble().unwrap().contains("Another Polka"));
        let id = second.peek(Source::Magnet("magnet:?xt=urn:btih:0123456789abcdef0123456789abcdef01234567".into()));
        let mut d = AddDlg::new(id, String::new(), true, vec![base.clone()]);
        until("an answer to adding", &|| matches!(second.peek_state(id), Some(Peek::Failed(_))));
        assert!(!d.look(&second) && d.error.is_some());
        // Closed while waiting: the first one goes on.
        drop(Engine::start(set, || {}));
        assert_eq!(state(&first), (true, false));
        drop(first);
        until("the second takes over", &|| state(&second) == (true, false));
        assert!(second.trouble().is_none());
        drop(second);
        std::thread::sleep(Duration::from_millis(400));
        let _ = std::fs::remove_dir_all(&base);
    }
}

#[cfg(test)]
mod away_tests {
    use super::*;

    fn wait<T>(secs: u64, mut f: impl FnMut() -> Option<T>) -> Option<T> {
        for _ in 0..secs * 20 {
            if let Some(v) = f() {
                return Some(v);
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        None
    }

    /// Downloaded onto a "disk", started again without it: kept, stopped,
    /// and on again by itself once it's back.
    #[test]
    fn kept_while_its_disk_is_away() {
        let base = std::env::temp_dir().join(format!("polka-away-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        let src = base.join("src/set");
        std::fs::create_dir_all(&src).unwrap();
        let a: Vec<u8> = (0..200_000u32).map(|i| (i * 13 % 251) as u8).collect();
        std::fs::write(src.join("a.bin"), &a).unwrap();
        std::fs::write(src.join("b.bin"), &a[..50_000]).unwrap();
        let rt = tokio::runtime::Runtime::new().unwrap();
        let (seeder, bytes, addr) = rt.block_on(async {
            let opts = librqbit::SessionOptions {
                dht: None,
                disable_trackers: true,
                disable_local_service_discovery: true,
                persistence: None,
                listen: Some(librqbit::ListenerOptions { listen_addr: ([127, 0, 0, 1], 0).into(), enable_upnp_port_forwarding: false, ..Default::default() }),
                ..Default::default()
            };
            let s = librqbit::Session::new_with_opts(base.join("src"), opts).await.unwrap();
            let (t, h) = s.create_and_serve_torrent(&src, librqbit::CreateTorrentOptions { name: None, trackers: vec![], piece_length: Some(16384) }).await.unwrap();
            h.wait_until_initialized().await.unwrap();
            let addr = s.listen_addr().unwrap();
            (s, t.as_bytes().unwrap().to_vec(), addr)
        });
        let (mnt, disk) = (base.join("mnt"), base.join("mnt/disk"));
        std::fs::create_dir_all(&disk).unwrap();
        let set = Settings { folder: base.join("dl"), down: 0, up: 0, at_once: 0, connections: 40, seed: false, data: base.join("data"), local_only: true, peers: vec![addr] };
        let folder = disk.join("set");
        let e = Engine::start(set.clone(), || {});
        e.add(bytes, folder.clone(), None);
        let it = wait(20, || e.items().into_iter().find(|i| i.state == State::Done)).unwrap_or_else(|| panic!("not downloaded: {:?}", e.items()));
        let total = it.total;
        drop(e);
        drop(seeder);
        std::thread::sleep(Duration::from_millis(500));

        // Unplugged: the mount point empty, not to be written into.
        let off = base.join("disk-off");
        std::fs::rename(&disk, &off).unwrap();
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&mnt, std::fs::Permissions::from_mode(0o555)).unwrap();
        assert!(any_remembered(&set.data));
        let e = Engine::start(set.clone(), || {});
        let it = wait(10, || e.items().into_iter().next()).expect("kept on the list");
        assert_eq!(it.state, State::Away);
        assert_eq!((it.name.as_str(), it.folder.clone(), it.total, it.done), ("set", folder.clone(), total, total));
        assert!(!std::fs::read_to_string(set.data.join("session.json")).unwrap().contains("info_hash"), "off the session's own list");
        // Resumed by hand while away: said why not.
        e.resume(it.id);
        let (_, failed) = wait(5, || Some(e.take_news()).filter(|n| !n.1.is_empty())).expect("a word on it");
        assert!(failed[0].contains("disk"), "{failed:?}");
        assert_eq!(e.items()[0].state, State::Away);

        // Plugged in again: on by itself, what's there kept.
        std::fs::set_permissions(&mnt, std::fs::Permissions::from_mode(0o755)).unwrap();
        std::fs::rename(&off, &disk).unwrap();
        let it = wait(10, || e.items().into_iter().find(|i| i.state == State::Done)).unwrap_or_else(|| panic!("not back: {:?}", e.items()));
        assert_eq!(it.done, total);
        assert!(!set.data.join("away.json").exists());
        let (fin, _) = e.take_news();
        assert!(fin.is_empty(), "not news again: {fin:?}");
        drop(e);
        let _ = std::fs::remove_dir_all(&base);
    }
}

#[cfg(test)]
mod queue_tests {
    use super::State::*;
    use super::*;

    fn wait<T>(what: &str, e: &Engine, mut f: impl FnMut(&[Item]) -> Option<T>) -> T {
        for _ in 0..600 {
            if let Some(v) = f(&e.items()) {
                return v;
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        panic!("{what}: {:?}", e.items().iter().map(|i| (i.name.clone(), i.state.clone(), i.done, i.total)).collect::<Vec<_>>());
    }

    fn states(items: &[Item]) -> Vec<(&str, State)> {
        let mut v: Vec<_> = items.iter().map(|i| (i.name.as_str(), i.state.clone())).collect();
        v.sort_by_key(|s| s.0);
        v
    }

    /// One at a time: the others wait, one started by hand goes first, who
    /// waits is known after a restart, and all are done in the end.
    #[test]
    fn a_few_at_a_time() {
        let base = std::env::temp_dir().join(format!("polka-queue-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        std::fs::create_dir_all(base.join("src")).unwrap();
        let rt = tokio::runtime::Runtime::new().unwrap();
        let (seeder, torrents, addr) = rt.block_on(async {
            let opts = librqbit::SessionOptions {
                dht: None,
                disable_trackers: true,
                disable_local_service_discovery: true,
                persistence: None,
                listen: Some(librqbit::ListenerOptions { listen_addr: ([127, 0, 0, 1], 0).into(), enable_upnp_port_forwarding: false, ..Default::default() }),
                ..Default::default()
            };
            let s = librqbit::Session::new_with_opts(base.join("src"), opts).await.unwrap();
            let mut all = Vec::new();
            for (k, name) in ["a", "b", "c"].into_iter().enumerate() {
                let file = base.join("src").join(name);
                std::fs::write(&file, (0..600_000usize).map(|i| (i * (7 + k) % 251) as u8).collect::<Vec<_>>()).unwrap();
                let (t, h) = s.create_and_serve_torrent(&file, librqbit::CreateTorrentOptions { name: None, trackers: vec![], piece_length: Some(16384) }).await.unwrap();
                h.wait_until_initialized().await.unwrap();
                all.push(t.as_bytes().unwrap().to_vec());
            }
            let addr = s.listen_addr().unwrap();
            (s, all, addr)
        });
        // (Slow enough to be seen under way.)
        let set = Settings { folder: base.join("dl"), down: 32, up: 0, at_once: 1, connections: 40, seed: true, data: base.join("data"), local_only: true, peers: vec![addr] };
        let mut e = Engine::start(set.clone(), || {});
        for (k, t) in torrents.iter().enumerate() {
            e.add(t.clone(), base.join("dl"), None);
            wait("added", &e, |i| (i.len() > k).then_some(()));
        }
        wait("one works", &e, |i| (states(i) == [("a", Downloading), ("b", Queued), ("c", Queued)]).then_some(()));
        let id = |e: &Engine, n: &str| e.items().iter().find(|i| i.name == n).unwrap().id;
        // Started by hand: ahead of the others. Paused: out of the queue.
        e.resume(id(&e, "c"));
        wait("c by hand", &e, |i| (states(i) == [("a", Queued), ("b", Queued), ("c", Downloading)]).then_some(()));
        e.pause(id(&e, "a"));
        wait("a paused", &e, |i| (states(i) == [("a", Paused), ("b", Queued), ("c", Downloading)]).then_some(()));
        e.pause(id(&e, "c"));
        wait("b's turn", &e, |i| (states(i) == [("a", Paused), ("b", Downloading), ("c", Paused)]).then_some(()));
        e.resume(id(&e, "a"));
        wait("b waits", &e, |i| (states(i) == [("a", Downloading), ("b", Queued), ("c", Paused)]).then_some(()));
        // The connections changed: a session anew, the list as it was.
        let kept = |i: &[Item]| states(i).iter().map(|s| s.0.to_string()).collect::<Vec<_>>() == ["a", "b", "c"] && matches!(states(i)[2].1, Paused) && states(i).iter().filter(|s| s.1 == Downloading).count() <= 1;
        let mut quick = Settings { connections: 20, ..set.clone() };
        e.set(quick.clone());
        for _ in 0..80 {
            let i = e.items();
            assert!(kept(&i), "{:?}", states(&i));
            std::thread::sleep(Duration::from_millis(50));
        }
        // Closed and opened again.
        drop(e);
        std::thread::sleep(Duration::from_millis(300));
        assert!(load_waiting(&set.data).len() == 1);
        quick.at_once = 1;
        let mut e = Engine::start(quick.clone(), || {});
        wait("as before", &e, |i| {
            let s = states(i);
            (s.len() == 3 && s.iter().filter(|s| s.1 == Queued).count() == 1 && s[2].1 == Paused).then_some(())
        });
        // (Peers aren't remembered: given again, as trackers would.)
        for n in ["a", "b", "c"] {
            e.remove(id(&e, n), false);
        }
        wait("removed", &e, |i| i.is_empty().then_some(()));
        assert!(load_waiting(&set.data).is_empty());
        // To the end: all three, one after another, then shared by turns.
        quick.down = 0;
        e.set(quick.clone());
        for t in &torrents {
            e.add(t.clone(), base.join("dl"), None);
        }
        wait("all done", &e, |i| {
            assert!(i.iter().filter(|i| matches!(i.state, Downloading | Seeding)).count() <= 1, "{:?}", states(i));
            (i.len() == 3 && i.iter().all(|i| i.finished())).then_some(())
        });
        wait("one shares", &e, |i| (i.iter().filter(|i| i.state == Seeding).count() == 1).then_some(()));
        // No limit: all share.
        e.set(Settings { at_once: 0, ..quick.clone() });
        wait("all share", &e, |i| i.iter().all(|i| i.state == Seeding).then_some(()));
        let _ = e.take_news();
        // A session anew: what's done isn't news.
        e.set(Settings { at_once: 0, connections: 10, ..quick.clone() });
        std::thread::sleep(Duration::from_secs(4));
        wait("still share", &e, |i| (i.len() == 3 && i.iter().all(|i| i.state == Seeding)).then_some(()));
        let (fin, failed) = e.take_news();
        assert!(fin.is_empty() && failed.is_empty(), "{fin:?} {failed:?}");
        drop(e);
        drop(seeder);
        let _ = std::fs::remove_dir_all(&base);
    }

    /// Hundreds of peers that never answer: no more connections than set,
    /// those being made and all torrents counted.
    #[test]
    fn no_more_connections_than_set() {
        let base = std::env::temp_dir().join(format!("polka-conn-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        std::fs::create_dir_all(base.join("src")).unwrap();
        let silent = std::net::TcpListener::bind("0.0.0.0:0").unwrap();
        let port = silent.local_addr().unwrap().port();
        let peers = (1..=200u8).map(|n| std::net::SocketAddr::from(([127, 0, 1, n], port))).collect();
        let open = Arc::new(Mutex::new(Vec::new()));
        let o2 = open.clone();
        std::thread::spawn(move || silent.incoming().flatten().for_each(|c| o2.lock().unwrap().push(c)));
        let rt = tokio::runtime::Runtime::new().unwrap();
        let set = Settings { folder: base.join("dl"), down: 0, up: 0, at_once: 2, connections: 10, seed: true, data: base.join("data"), local_only: true, peers };
        let e = Engine::start(set, || {});
        for name in ["a", "b", "c"] {
            let file = base.join("src").join(name);
            std::fs::write(&file, name.repeat(50_000)).unwrap();
            let t = rt.block_on(async { librqbit::create_torrent(&file, Default::default(), &librqbit::spawn_utils::BlockingSpawner::new(1)).await }).unwrap();
            e.add(t.as_bytes().unwrap().to_vec(), base.join("dl"), None);
        }
        wait("two work", &e, |i| (i.iter().filter(|i| i.state == Downloading).count() == 2).then_some(()));
        // (Given up on after ten seconds: till then none is closed.)
        std::thread::sleep(Duration::from_secs(4));
        assert_eq!(open.lock().unwrap().len(), 20);
        drop(e);
        let _ = std::fs::remove_dir_all(&base);
    }
}
