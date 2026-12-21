//! The desktop portal's file chooser (org.freedesktop.impl.portal.
//! FileChooser): programs asking for a file, a folder or a place to save
//! get Polka instead of the toolkit's window. `polka --portal` (started by
//! D-Bus) answers the calls and draws nothing itself: every request opens a
//! window of its own, `polka --pick`, that gets the question on its stdin
//! and prints the answer. A window closed, or gone wrong, is a "cancelled".

use std::collections::HashMap;
use std::io::{Read, Write};
use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};
use zbus::zvariant::{DeserializeDict, ObjectPath, OwnedObjectPath, Type, Value};

pub const NAME: &str = "org.freedesktop.impl.portal.desktop.polka";
const PATH: &str = "/org/freedesktop/portal/desktop";
/// Before the answer on the window's stdout (libraries print there too).
const MARK: &str = "POLKA-PICK ";

/// A filter's name and its patterns: (0, "*.png") or (1, "image/png").
pub type Filter = (String, Vec<(u32, String)>);
/// Something else to choose: id, label, its options (none: a check box),
/// the one chosen.
pub type Choice = (String, String, Vec<(String, String)>, String);

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Kind {
    #[default]
    Open,
    /// Folders, not files.
    Folder,
    /// One file, under a name.
    Save,
    /// A folder for several files (`files`).
    SaveMany,
}

/// What a program asks for.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Ask {
    pub kind: Kind,
    pub title: String,
    /// The button's text, if the program gave one.
    pub accept: String,
    pub multiple: bool,
    pub filters: Vec<Filter>,
    pub filter: Option<usize>,
    pub choices: Vec<Choice>,
    /// Where to start (a URI), the file there to begin with, and the
    /// name offered when saving.
    pub folder: Option<String>,
    pub file: Option<String>,
    pub name: String,
    pub files: Vec<String>,
    /// The program's window (xdg-foreign), to belong to.
    pub parent: Option<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Answer {
    pub uris: Vec<String>,
    pub filter: Option<usize>,
    pub choices: Vec<(String, String)>,
}

/// The question, in the window's process.
pub fn read_ask() -> Ask {
    let mut s = String::new();
    let _ = std::io::stdin().read_to_string(&mut s);
    serde_json::from_str(&s).unwrap_or_else(|e| {
        crate::log::line(format!("file chooser: bad question: {e}"));
        Ask::default()
    })
}

pub fn print_answer(a: &Answer) {
    let mut out = std::io::stdout().lock();
    let _ = writeln!(out, "\n{MARK}{}", serde_json::to_string(a).unwrap_or_default());
    let _ = out.flush();
}

fn parse_answer(out: &str) -> Option<Answer> {
    out.lines().rev().find_map(|l| serde_json::from_str(l.strip_prefix(MARK)?).ok())
}

// ---------------------------------------------------------------- D-Bus

/// The options of all three calls (each has some of them).
#[derive(DeserializeDict, Type, Default)]
#[zvariant(signature = "dict")]
struct Options {
    accept_label: Option<String>,
    multiple: Option<bool>,
    directory: Option<bool>,
    filters: Option<Vec<Filter>>,
    current_filter: Option<Filter>,
    choices: Option<Vec<Choice>>,
    current_folder: Option<Vec<u8>>,
    current_file: Option<Vec<u8>>,
    current_name: Option<String>,
    files: Option<Vec<Vec<u8>>>,
}

/// A path as the portal sends it: bytes, with a NUL at the end.
fn path_of(bytes: &[u8]) -> PathBuf {
    use std::os::unix::ffi::OsStrExt;
    let end = bytes.iter().position(|&b| b == 0).unwrap_or(bytes.len());
    PathBuf::from(std::ffi::OsStr::from_bytes(&bytes[..end]))
}

fn uri_of(bytes: &[u8]) -> Option<String> {
    let p = path_of(bytes);
    p.is_absolute().then(|| crate::thumbs::file_uri(&p))
}

fn ask_of(kind: Kind, title: String, parent: String, o: Options) -> Ask {
    let mut filters = o.filters.unwrap_or_default();
    let filter = match o.current_filter {
        Some(f) => Some(filters.iter().position(|x| *x == f).unwrap_or_else(|| {
            filters.push(f);
            filters.len() - 1
        })),
        None => (!filters.is_empty()).then_some(0),
    };
    Ask {
        kind: if kind == Kind::Open && o.directory == Some(true) { Kind::Folder } else { kind },
        title,
        // GTK marks the letter for Alt with an underline ("__" is one).
        accept: o.accept_label.unwrap_or_default().replace("__", "\0").replace('_', "").replace('\0', "_"),
        multiple: o.multiple.unwrap_or(false),
        filters,
        filter,
        choices: o.choices.unwrap_or_default(),
        folder: o.current_folder.and_then(|b| uri_of(&b)),
        file: o.current_file.and_then(|b| uri_of(&b)),
        name: o.current_name.unwrap_or_default(),
        files: o.files.unwrap_or_default().iter().map(|b| path_of(b).to_string_lossy().into_owned()).collect(),
        parent: parent.strip_prefix("wayland:").filter(|h| !h.is_empty()).map(str::to_string),
    }
}

/// How many windows are open, and since when none is.
struct Busy {
    open: AtomicUsize,
    idle: Mutex<Instant>,
}

/// Counts as busy while it lives.
struct Open(Arc<Busy>);

impl Open {
    fn new(b: &Arc<Busy>) -> Self {
        b.open.fetch_add(1, Ordering::SeqCst);
        Self(b.clone())
    }
}

impl Drop for Open {
    fn drop(&mut self) {
        *self.0.idle.lock().unwrap_or_else(|e| e.into_inner()) = Instant::now();
        self.0.open.fetch_sub(1, Ordering::SeqCst);
    }
}

type Reply = (u32, HashMap<&'static str, Value<'static>>);

struct Chooser {
    busy: Arc<Busy>,
}

/// The program's side of a request: it can call it off.
struct Request {
    child: Arc<Mutex<std::process::Child>>,
}

#[zbus::interface(name = "org.freedesktop.impl.portal.Request")]
impl Request {
    fn close(&self) {
        let _ = self.child.lock().unwrap_or_else(|e| e.into_inner()).kill();
    }
}

impl Chooser {
    async fn ask(&self, server: &zbus::ObjectServer, handle: OwnedObjectPath, app: String, ask: Ask) -> Reply {
        let _open = Open::new(&self.busy);
        crate::log::line(format!("file chooser: {:?} for {}", ask.kind, if app.is_empty() { "a program" } else { &app }));
        match window(server, &handle.as_ref(), &ask).await {
            Ok(Some(a)) => (0, results(&ask, a)),
            Ok(None) => (1, HashMap::new()),
            Err(e) => {
                crate::log::line(format!("file chooser: {e}"));
                (2, HashMap::new())
            }
        }
    }
}

/// Opens the window and waits for what it says (None: cancelled).
async fn window(server: &zbus::ObjectServer, handle: &ObjectPath<'_>, ask: &Ask) -> Result<Option<Answer>, String> {
    use std::process::{Command, Stdio};
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    let mut child = Command::new(exe).arg("--pick").stdin(Stdio::piped()).stdout(Stdio::piped()).spawn().map_err(|e| e.to_string())?;
    let question = serde_json::to_string(ask).map_err(|e| e.to_string())?;
    let (stdin, stdout) = (child.stdin.take(), child.stdout.take());
    let child = Arc::new(Mutex::new(child));
    let _ = server.at(handle, Request { child: child.clone() }).await;
    let (done, wait) = once();
    let waiter = std::thread::Builder::new().name("polka-pick".into()).spawn(move || {
        if let Some(mut i) = stdin {
            let _ = i.write_all(question.as_bytes());
        }
        // Read to its end: the window has closed.
        let mut out = Vec::new();
        if let Some(mut o) = stdout {
            let _ = o.read_to_end(&mut out);
        }
        let status = child.lock().unwrap_or_else(|e| e.into_inner()).wait();
        let answer = parse_answer(&String::from_utf8_lossy(&out));
        done(match (answer, status) {
            (Some(a), _) => Ok(Some(a)),
            // (Killed: the program called it off.)
            (None, Ok(s)) if s.success() || s.code().is_none() => Ok(None),
            (None, Ok(s)) => Err(format!("the window ended with {s}")),
            (None, Err(e)) => Err(e.to_string()),
        });
    });
    let r = match waiter {
        Ok(_) => wait.await,
        Err(e) => Err(e.to_string()),
    };
    let _ = server.remove::<Request, _>(handle).await;
    r
}

fn results(ask: &Ask, a: Answer) -> HashMap<&'static str, Value<'static>> {
    let mut m = HashMap::new();
    m.insert("uris", Value::from(a.uris));
    if ask.kind == Kind::Open {
        m.insert("writable", Value::from(true));
    }
    if !a.choices.is_empty() {
        m.insert("choices", Value::from(a.choices));
    }
    if let Some(f) = a.filter.and_then(|i| ask.filters.get(i)) {
        m.insert("current_filter", Value::from(f.clone()));
    }
    m
}

/// A value handed from a thread to an async call, once.
fn once<T: Send + 'static>() -> (impl FnOnce(T) + Send, impl Future<Output = T> + Send) {
    type Slot<T> = Mutex<(Option<T>, Option<std::task::Waker>)>;
    let slot: Arc<Slot<T>> = Arc::new(Mutex::new((None, None)));
    let put = slot.clone();
    let done = move |v| {
        let mut s = put.lock().unwrap_or_else(|e| e.into_inner());
        s.0 = Some(v);
        if let Some(w) = s.1.take() {
            w.wake();
        }
    };
    let wait = std::future::poll_fn(move |cx| {
        let mut s = slot.lock().unwrap_or_else(|e| e.into_inner());
        match s.0.take() {
            Some(v) => std::task::Poll::Ready(v),
            None => {
                s.1 = Some(cx.waker().clone());
                std::task::Poll::Pending
            }
        }
    });
    (done, wait)
}

#[zbus::interface(name = "org.freedesktop.impl.portal.FileChooser")]
impl Chooser {
    async fn open_file(&self, #[zbus(object_server)] server: &zbus::ObjectServer, handle: OwnedObjectPath, app_id: String, parent_window: String, title: String, options: Options) -> Reply {
        self.ask(server, handle, app_id, ask_of(Kind::Open, title, parent_window, options)).await
    }

    async fn save_file(&self, #[zbus(object_server)] server: &zbus::ObjectServer, handle: OwnedObjectPath, app_id: String, parent_window: String, title: String, options: Options) -> Reply {
        self.ask(server, handle, app_id, ask_of(Kind::Save, title, parent_window, options)).await
    }

    async fn save_files(&self, #[zbus(object_server)] server: &zbus::ObjectServer, handle: OwnedObjectPath, app_id: String, parent_window: String, title: String, options: Options) -> Reply {
        self.ask(server, handle, app_id, ask_of(Kind::SaveMany, title, parent_window, options)).await
    }
}

/// `polka --portal`: answers till nothing was asked for a while (D-Bus
/// starts it again; the next one sees the session as it is then).
pub fn run() -> Result<(), String> {
    let busy = Arc::new(Busy { open: AtomicUsize::new(0), idle: Mutex::new(Instant::now()) });
    let conn = zbus::blocking::connection::Builder::session()
        .and_then(|b| b.serve_at(PATH, Chooser { busy: busy.clone() }))
        .and_then(|b| b.name(NAME))
        .and_then(|b| b.build())
        .map_err(|e| e.to_string())?;
    let rest = Duration::from_secs(std::env::var("POLKA_PORTAL_IDLE").ok().and_then(|v| v.parse().ok()).unwrap_or(300));
    loop {
        std::thread::sleep(rest.min(Duration::from_secs(5)));
        let idle = busy.idle.lock().unwrap_or_else(|e| e.into_inner()).elapsed();
        if busy.open.load(Ordering::SeqCst) == 0 && idle > rest {
            break;
        }
        // The session's bus is gone, and so is the session.
        if conn.inner().is_closed() {
            break;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn questions() {
        let png: Filter = ("PNG".into(), vec![(0, "*.png".into())]);
        let all: Filter = ("All".into(), vec![(0, "*".into())]);
        let o = Options {
            accept_label: Some("_Open__it".into()),
            directory: Some(false),
            filters: Some(vec![all.clone(), png.clone()]),
            current_filter: Some(png.clone()),
            current_folder: Some(b"/tmp/a b\0".to_vec()),
            ..Default::default()
        };
        let a = ask_of(Kind::Open, "T".into(), "wayland:abc".into(), o);
        assert_eq!((a.kind, a.accept.as_str(), a.filter), (Kind::Open, "Open_it", Some(1)));
        assert_eq!(a.folder.as_deref(), Some("file:///tmp/a%20b"));
        assert_eq!(a.parent.as_deref(), Some("abc"));
        // A filter not in the list joins it; folders; an X11 window isn't ours.
        let a = ask_of(Kind::Open, String::new(), "x11:1".into(), Options { directory: Some(true), current_filter: Some(png), ..Default::default() });
        assert_eq!((a.kind, a.filter, a.filters.len(), a.parent), (Kind::Folder, Some(0), 1, None));
        // It goes over to the window as it is.
        let a = Ask { folder: None, ..ask_of(Kind::Save, "Ж".into(), String::new(), Options { current_name: Some("a.txt".into()), ..Default::default() }) };
        assert_eq!(serde_json::from_str::<Ask>(&serde_json::to_string(&a).unwrap()).unwrap(), a);
    }

    #[test]
    fn answers() {
        let a = Answer { uris: vec!["file:///x".into()], filter: Some(0), choices: vec![("e".into(), "utf8".into())] };
        let out = format!("noise\n{MARK}{}\nmore\n", serde_json::to_string(&a).unwrap());
        assert_eq!(parse_answer(&out), Some(a));
        assert_eq!(parse_answer("noise\n"), None);
    }
}
