//! Drag and drop with other programs on X11 (XDND): our own connection
//! and a hidden window that stands in for the real one (XdndProxy), so
//! drops coming in say where the pointer is, like on Wayland; files pulled
//! out of the window take the pointer over and talk XDND to the windows
//! under it, with a picture following along. The same events as Wayland's.

use std::collections::VecDeque;
use std::io::{Read, Write};
use std::os::fd::AsRawFd;
use std::path::PathBuf;
use std::sync::Mutex;
use std::time::{Duration, Instant};

use crossbeam_channel::{Receiver, Sender};
use x11rb::connection::{Connection, RequestConnection};
use x11rb::protocol::Event;
use x11rb::protocol::shape::{self, ConnectionExt as _};
use x11rb::protocol::xproto::*;
use x11rb::rust_connection::RustConnection;
use x11rb::wrapper::ConnectionExt as _;
use x11rb::{COPY_DEPTH_FROM_PARENT, CURRENT_TIME, NONE};

use crate::dnd::{Ev, Icon};

x11rb::atom_manager! {
    Atoms: AtomsCookie {
        XdndAware,
        XdndProxy,
        XdndEnter,
        XdndPosition,
        XdndStatus,
        XdndLeave,
        XdndDrop,
        XdndFinished,
        XdndSelection,
        XdndTypeList,
        XdndActionCopy,
        TARGETS,
        UTF8_STRING,
        POLKA_DROP,
        URIS: b"text/uri-list",
        PLAIN_UTF8: b"text/plain;charset=utf-8",
        PLAIN: b"text/plain",
        PORTAL1: b"application/vnd.portal.filetransfer",
        PORTAL2: b"application/vnd.portal.files",
    }
}

/// The newest XDND we speak.
const VERSION: u32 = 5;

/// Starting a drag, from the window's thread.
pub struct Hook {
    tx: Sender<(Vec<PathBuf>, Option<Icon>, bool)>,
    pipe: Mutex<std::io::PipeWriter>,
    /// The window's own Xlib connection, whose hold on the pointer (the
    /// button is down on it) must go before ours can take it.
    xlib: Option<(x11_dl::xlib::Xlib, usize)>,
}

impl Hook {
    pub fn start(&self, files: Vec<PathBuf>, icon: Option<Icon>, over_us: bool) {
        if let Some((x, d)) = &self.xlib {
            unsafe {
                (x.XUngrabPointer)(*d as *mut _, 0);
                (x.XFlush)(*d as *mut _);
            }
        }
        if self.tx.send((files, icon, over_us)).is_ok() {
            if let Ok(mut p) = self.pipe.lock() {
                let _ = p.write_all(b"x");
            }
        }
    }
}

/// Hook into the window `win` (its Xlib display, for letting the pointer
/// go): the events, and the way to start drags.
pub fn new(display: *mut std::ffi::c_void, win: u32, ctx: egui::Context) -> Option<(Receiver<Ev>, Hook)> {
    let (conn, screen) = RustConnection::connect(None).ok()?;
    let root = conn.setup().roots.get(screen)?.root;
    let atoms = Atoms::new(&conn).ok()?.reply().ok()?;
    let me = conn.generate_id().ok()?;
    conn.create_window(COPY_DEPTH_FROM_PARENT, me, root, -10, -10, 1, 1, 0, WindowClass::INPUT_ONLY, x11rb::COPY_FROM_PARENT, &CreateWindowAux::new()).ok()?;
    // Drops onto the window come to ours.
    conn.change_property32(PropMode::REPLACE, me, atoms.XdndProxy, AtomEnum::WINDOW, &[me]).ok()?;
    conn.change_property32(PropMode::REPLACE, me, atoms.XdndAware, AtomEnum::ATOM, &[VERSION]).ok()?;
    conn.change_property32(PropMode::REPLACE, win, atoms.XdndProxy, AtomEnum::WINDOW, &[me]).ok()?;
    conn.flush().ok()?;
    let argb = argb_visual(&conn, screen);
    let shape = conn.extension_information(shape::X11_EXTENSION_NAME).ok().flatten().is_some();
    let (ev_tx, events) = crossbeam_channel::unbounded();
    let (tx, rx) = crossbeam_channel::unbounded();
    let (wake_r, wake_w) = std::io::pipe().ok()?;
    let xlib = x11_dl::xlib::Xlib::open().ok().map(|x| (x, display as usize));
    let st = X {
        conn,
        root,
        win,
        me,
        a: atoms,
        ev: ev_tx,
        ctx,
        argb,
        shape,
        queue: VecDeque::new(),
        out: None,
        served: Vec::new(),
        inc: None,
        esc: None,
    };
    std::thread::Builder::new().name("polka-dnd-x11".into()).spawn(move || st.run(rx, wake_r)).ok()?;
    Some((events, Hook { tx, pipe: Mutex::new(wake_w), xlib }))
}

/// A depth-32 visual for the drag's picture (and a colormap for it).
fn argb_visual(conn: &RustConnection, screen: usize) -> Option<(Visualid, Colormap)> {
    let s = conn.setup().roots.get(screen)?;
    let v = s.allowed_depths.iter().filter(|d| d.depth == 32).flat_map(|d| d.visuals.iter()).find(|v| v.class == VisualClass::TRUE_COLOR)?.visual_id;
    let cmap = conn.generate_id().ok()?;
    conn.create_colormap(ColormapAlloc::NONE, cmap, s.root, v).ok()?;
    Some((v, cmap))
}

/// The picture's mostly opaque pixels, as runs along each row.
fn opaque_runs(pixels: &[u8], w: u16, h: u16) -> Vec<Rectangle> {
    let mut out = Vec::new();
    for y in 0..h as usize {
        let row = &pixels[y * w as usize * 4..(y + 1) * w as usize * 4];
        let mut x = 0;
        while x < w as usize {
            if row[x * 4 + 3] < 128 {
                x += 1;
                continue;
            }
            let from = x;
            while x < w as usize && row[x * 4 + 3] >= 128 {
                x += 1;
            }
            out.push(Rectangle { x: from as i16, y: y as i16, width: (x - from) as u16, height: 1 });
        }
    }
    out
}

/// A window that takes XDND.
#[derive(Clone, Copy, PartialEq)]
struct Target {
    win: Window,
    /// Where the messages go (the window itself, or its proxy).
    to: Window,
    version: u32,
}

/// Our drag out.
struct Out {
    files: Vec<PathBuf>,
    types: Vec<Atom>,
    target: Option<Target>,
    /// Over our own window (the window draws its own stack then).
    over_us: bool,
    /// A position sent, its status not back yet; the newest one held.
    waiting: bool,
    held: Option<(i16, i16, u32)>,
    accepted: bool,
    /// Let go: drop once the status is back (if it comes in time).
    released: Option<Instant>,
    /// Dropped onto another window, till it's finished with it.
    dropped: Option<Instant>,
    icon: Option<Pic>,
}

/// The picture under the pointer.
struct Pic {
    win: Window,
    gc: Gcontext,
    w: u16,
    h: u16,
    pixels: Vec<u8>,
    shown: bool,
}

/// Another program's drag over our window.
struct In {
    source: Window,
    uris: bool,
    /// The files, once asked for (at the first position).
    files: Option<Vec<PathBuf>>,
}

struct X {
    conn: RustConnection,
    root: Window,
    win: Window,
    me: Window,
    a: Atoms,
    ev: Sender<Ev>,
    ctx: egui::Context,
    argb: Option<(Visualid, Colormap)>,
    shape: bool,
    /// Events put aside while waiting for an answer.
    queue: VecDeque<Event>,
    out: Option<Out>,
    /// The files of the last drag, for a late asker.
    served: Vec<PathBuf>,
    inc: Option<In>,
    esc: Option<u8>,
}

impl X {
    fn send(&self, e: Ev) {
        let _ = self.ev.send(e);
        self.ctx.request_repaint();
    }

    fn run(mut self, starts: Receiver<(Vec<PathBuf>, Option<Icon>, bool)>, mut wake: std::io::PipeReader) {
        loop {
            let mut batch: Vec<Event> = self.queue.drain(..).collect();
            loop {
                match self.conn.poll_for_event() {
                    Ok(Some(e)) => batch.push(e),
                    Ok(None) => break,
                    Err(_) => return,
                }
            }
            // Only the newest of the pointer moves in a row.
            let n = batch.len();
            for i in 0..n {
                let e = std::mem::replace(&mut batch[i], Event::Unknown(Vec::new()));
                if matches!(e, Event::MotionNotify(_)) && batch[i + 1..].iter().any(|e| matches!(e, Event::MotionNotify(_))) {
                    continue;
                }
                self.event(e);
            }
            while let Ok((files, icon, _)) = starts.try_recv() {
                self.start(files, icon);
            }
            // A drop the other side never finished, or never answered.
            if let Some(o) = &self.out {
                if o.dropped.is_some_and(|t| t.elapsed() > Duration::from_secs(5)) {
                    self.end();
                } else if o.dropped.is_none() && o.released.is_some_and(|t| t.elapsed() > Duration::from_secs(2)) {
                    self.cancel();
                }
            }
            if self.conn.flush().is_err() {
                return;
            }
            if !self.queue.is_empty() {
                continue;
            }
            let mut p = [libc::pollfd { fd: self.conn.stream().as_raw_fd(), events: libc::POLLIN, revents: 0 }, libc::pollfd { fd: wake.as_raw_fd(), events: libc::POLLIN, revents: 0 }];
            let n = unsafe { libc::poll(p.as_mut_ptr(), 2, 500) };
            if n > 0 && p[1].revents != 0 {
                let mut b = [0u8; 64];
                let _ = wake.read(&mut b);
            }
        }
    }

    fn event(&mut self, e: Event) {
        match e {
            Event::MotionNotify(m) => self.motion(m.root_x, m.root_y, m.time),
            Event::ButtonRelease(b) if self.out.is_some() => {
                self.motion(b.root_x, b.root_y, b.time);
                self.release();
            }
            Event::KeyPress(k) if self.out.is_some() && Some(k.detail) == self.esc => self.cancel(),
            Event::Expose(x) => {
                if self.out.as_ref().and_then(|o| o.icon.as_ref()).is_some_and(|p| p.win == x.window) {
                    self.paint_icon();
                }
            }
            Event::ClientMessage(m) => self.message(m),
            Event::SelectionRequest(r) => self.serve(r),
            _ => {}
        }
    }

    // --- Our drag out ---

    fn start(&mut self, files: Vec<PathBuf>, icon: Option<Icon>) {
        if self.out.is_some() || files.is_empty() {
            return;
        }
        let mask = EventMask::BUTTON_RELEASE | EventMask::POINTER_MOTION;
        // (The window's own hold may take a moment to go.)
        let mut grabbed = false;
        for _ in 0..30 {
            let r = self.conn.grab_pointer(false, self.root, mask, GrabMode::ASYNC, GrabMode::ASYNC, NONE, NONE, CURRENT_TIME).ok().and_then(|c| c.reply().ok());
            if r.is_some_and(|r| r.status == GrabStatus::SUCCESS) {
                grabbed = true;
                break;
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        if !grabbed {
            crate::log::line("drag out (X11): the pointer couldn't be taken");
            self.send(Ev::OutEnded);
            return;
        }
        let _ = self.conn.grab_keyboard(false, self.root, CURRENT_TIME, GrabMode::ASYNC, GrabMode::ASYNC);
        if self.esc.is_none() {
            self.esc = self.keycode(0xff1b);
        }
        let mut types = vec![self.a.URIS];
        if crate::dnd::portal::works() {
            types.extend([self.a.PORTAL1, self.a.PORTAL2]);
        }
        types.extend([self.a.PLAIN_UTF8, self.a.UTF8_STRING]);
        let _ = self.conn.change_property32(PropMode::REPLACE, self.me, self.a.XdndTypeList, AtomEnum::ATOM, &types);
        let _ = self.conn.set_selection_owner(self.me, self.a.XdndSelection, CURRENT_TIME);
        let icon = icon.and_then(|i| self.make_icon(i));
        self.served = files.clone();
        self.out = Some(Out { files, types, target: None, over_us: false, waiting: false, held: None, accepted: false, released: None, dropped: None, icon });
        // Where it is now (and whether the button is still down at all).
        match self.conn.query_pointer(self.root).ok().and_then(|c| c.reply().ok()) {
            Some(p) => {
                self.motion(p.root_x, p.root_y, CURRENT_TIME);
                if !p.mask.contains(KeyButMask::BUTTON1) {
                    self.release();
                }
            }
            None => self.cancel(),
        }
    }

    fn keycode(&self, sym: u32) -> Option<u8> {
        let s = self.conn.setup();
        let (min, max) = (s.min_keycode, s.max_keycode);
        let m = self.conn.get_keyboard_mapping(min, max - min + 1).ok()?.reply().ok()?;
        let per = m.keysyms_per_keycode as usize;
        m.keysyms.chunks(per.max(1)).position(|c| c.contains(&sym)).map(|i| min + i as u8)
    }

    fn make_icon(&self, i: Icon) -> Option<Pic> {
        let (visual, cmap) = self.argb?;
        let (w, h) = (u16::try_from(i.w).ok()?, u16::try_from(i.h).ok()?);
        let win = self.conn.generate_id().ok()?;
        let aux = CreateWindowAux::new().override_redirect(1).border_pixel(0).background_pixel(0).colormap(cmap).event_mask(EventMask::EXPOSURE);
        self.conn.create_window(32, win, self.root, 0, 0, w, h, 0, WindowClass::INPUT_OUTPUT, visual, &aux).ok()?;
        // The pointer goes through it to the windows below.
        if self.shape {
            let _ = self.conn.shape_rectangles(shape::SO::SET, shape::SK::INPUT, ClipOrdering::UNSORTED, win, 0, 0, &[]);
            // No compositor to blend it: cut along its edges instead.
            if !self.composited() {
                let rects = opaque_runs(&i.pixels, w, h);
                let _ = self.conn.shape_rectangles(shape::SO::SET, shape::SK::BOUNDING, ClipOrdering::Y_SORTED, win, 0, 0, &rects);
            }
        }
        let gc = self.conn.generate_id().ok()?;
        self.conn.create_gc(gc, win, &CreateGCAux::new()).ok()?;
        Some(Pic { win, gc, w, h, pixels: i.pixels, shown: false })
    }

    /// Whether a compositor runs (it blends the picture's soft edges).
    fn composited(&self) -> bool {
        let screen = self.conn.setup().roots.iter().position(|s| s.root == self.root).unwrap_or(0);
        let Ok(c) = self.conn.intern_atom(true, format!("_NET_WM_CM_S{screen}").as_bytes()) else { return false };
        let Some(atom) = c.reply().ok().map(|r| r.atom).filter(|&a| a != NONE) else { return false };
        self.conn.get_selection_owner(atom).ok().and_then(|c| c.reply().ok()).is_some_and(|r| r.owner != NONE)
    }

    fn paint_icon(&self) {
        let Some(p) = self.out.as_ref().and_then(|o| o.icon.as_ref()) else { return };
        // In strips that fit a request.
        let row = p.w as usize * 4;
        let room = self.conn.maximum_request_bytes().saturating_sub(64);
        let rows = (room / row.max(1)).clamp(1, p.h as usize);
        let mut y = 0;
        while y < p.h as usize {
            let n = rows.min(p.h as usize - y);
            let _ = self.conn.put_image(ImageFormat::Z_PIXMAP, p.win, p.gc, p.w, n as u16, 0, y as i16, 0, 32, &p.pixels[y * row..(y + n) * row]);
            y += n;
        }
    }

    fn show_icon(&mut self, on: bool, x: i16, y: i16) {
        let Some(p) = self.out.as_mut().and_then(|o| o.icon.as_mut()) else { return };
        let win = p.win;
        if on {
            let _ = self.conn.configure_window(win, &ConfigureWindowAux::new().x(x as i32 + 2).y(y as i32 + 2).stack_mode(StackMode::ABOVE));
            if !p.shown {
                p.shown = true;
                let _ = self.conn.map_window(win);
                self.paint_icon();
            }
        } else if p.shown {
            p.shown = false;
            let _ = self.conn.unmap_window(win);
        }
    }

    /// The window under the pointer that takes XDND (the top-level one).
    fn target_at(&self, x: i16, y: i16) -> Option<Target> {
        let mut w = self.root;
        for _ in 0..16 {
            let child = self.conn.translate_coordinates(self.root, w, x, y).ok()?.reply().ok()?.child;
            if child == NONE {
                return None;
            }
            w = child;
            let aware = self.conn.get_property(false, w, self.a.XdndAware, AtomEnum::ATOM, 0, 1).ok()?.reply().ok()?;
            if let Some(v) = aware.value32().and_then(|mut v| v.next()) {
                let proxy = self.conn.get_property(false, w, self.a.XdndProxy, AtomEnum::WINDOW, 0, 1).ok()?.reply().ok()?.value32().and_then(|mut v| v.next());
                // A proxy counts only if it names itself.
                let to = proxy
                    .filter(|&p| {
                        self.conn.get_property(false, p, self.a.XdndProxy, AtomEnum::WINDOW, 0, 1).ok().and_then(|c| c.reply().ok()).and_then(|r| r.value32().and_then(|mut v| v.next())) == Some(p)
                    })
                    .unwrap_or(w);
                return Some(Target { win: w, to, version: v.min(VERSION) });
            }
        }
        None
    }

    fn post(&self, to: Window, win: Window, kind: Atom, data: [u32; 5]) {
        let m = ClientMessageEvent::new(32, win, kind, data);
        let _ = self.conn.send_event(false, to, EventMask::NO_EVENT, m);
    }

    /// Pointer coordinates in the window, in egui's points.
    fn local(&self, x: i16, y: i16) -> (f32, f32) {
        let r = self.conn.translate_coordinates(self.root, self.win, x, y).ok().and_then(|c| c.reply().ok());
        let (lx, ly) = r.map_or((0, 0), |r| (r.dst_x, r.dst_y));
        let ppp = self.ctx.native_pixels_per_point().unwrap_or(1.0).max(0.1);
        (lx as f32 / ppp, ly as f32 / ppp)
    }

    fn motion(&mut self, x: i16, y: i16, time: u32) {
        if self.out.is_none() {
            return;
        }
        let t = self.target_at(x, y);
        let ours = t.is_some_and(|t| t.win == self.win);
        let Some(o) = self.out.as_mut() else { return };
        let was_ours = o.over_us;
        let old = o.target;
        let new = if ours { None } else { t };
        if old != new {
            if let Some(old) = old {
                self.post(old.to, old.win, self.a.XdndLeave, [self.me, 0, 0, 0, 0]);
            }
            let o = self.out.as_mut().unwrap();
            o.target = new;
            o.waiting = false;
            o.held = None;
            o.accepted = false;
            if let Some(n) = new {
                let more = (o.types.len() > 3) as u32;
                let mut d = [self.me, (n.version << 24) | more, 0, 0, 0];
                for (i, &a) in o.types.iter().take(3).enumerate() {
                    d[2 + i] = a;
                }
                self.post(n.to, n.win, self.a.XdndEnter, d);
            }
        }
        // Ours: the window draws its own stack and takes the pointer's moves.
        if ours {
            let (lx, ly) = self.local(x, y);
            self.out.as_mut().unwrap().over_us = true;
            self.show_icon(false, x, y);
            self.send(if was_ours { Ev::Motion { x: lx, y: ly } } else { Ev::Enter { x: lx, y: ly, files: None } });
            return;
        }
        if was_ours {
            self.out.as_mut().unwrap().over_us = false;
            self.send(Ev::Leave);
        }
        self.show_icon(true, x, y);
        let o = self.out.as_mut().unwrap();
        if let Some(n) = o.target {
            if o.waiting {
                o.held = Some((x, y, time));
            } else {
                o.waiting = true;
                self.position(n, x, y, time);
            }
        }
    }

    fn position(&self, t: Target, x: i16, y: i16, time: u32) {
        let at = ((x as u16 as u32) << 16) | y as u16 as u32;
        self.post(t.to, t.win, self.a.XdndPosition, [self.me, 0, at, time, self.a.XdndActionCopy]);
    }

    fn release(&mut self) {
        let Some(o) = self.out.as_mut() else { return };
        o.released = Some(Instant::now());
        let _ = self.conn.ungrab_pointer(CURRENT_TIME);
        let _ = self.conn.ungrab_keyboard(CURRENT_TIME);
        self.show_icon(false, 0, 0);
        let o = self.out.as_mut().unwrap();
        if o.over_us {
            self.send(Ev::Drop);
            self.end();
        } else if o.target.is_none() {
            self.end();
        } else if !o.waiting {
            self.drop_now();
        }
        // (Else at the status.)
    }

    /// Let go over another window, its last status in.
    fn drop_now(&mut self) {
        let Some(o) = self.out.as_mut() else { return };
        let Some(t) = o.target else { return self.end() };
        if o.accepted {
            o.dropped = Some(Instant::now());
            self.post(t.to, t.win, self.a.XdndDrop, [self.me, 0, CURRENT_TIME, 0, 0]);
        } else {
            self.post(t.to, t.win, self.a.XdndLeave, [self.me, 0, 0, 0, 0]);
            self.end();
        }
    }

    fn cancel(&mut self) {
        if let Some(t) = self.out.as_ref().and_then(|o| o.target) {
            self.post(t.to, t.win, self.a.XdndLeave, [self.me, 0, 0, 0, 0]);
        }
        if self.out.as_ref().is_some_and(|o| o.over_us) {
            self.send(Ev::Leave);
        }
        self.end();
    }

    fn end(&mut self) {
        let Some(o) = self.out.take() else { return };
        let _ = self.conn.ungrab_pointer(CURRENT_TIME);
        let _ = self.conn.ungrab_keyboard(CURRENT_TIME);
        if let Some(p) = o.icon {
            let _ = self.conn.free_gc(p.gc);
            let _ = self.conn.destroy_window(p.win);
        }
        self.send(Ev::OutEnded);
    }

    /// Someone asks for the dragged files (ours own XdndSelection).
    fn serve(&mut self, r: SelectionRequestEvent) {
        let prop = if r.property == NONE { r.target } else { r.property };
        let a = &self.a;
        let files = self.out.as_ref().map_or(&self.served, |o| &o.files);
        let ok = if r.selection != a.XdndSelection {
            false
        } else if r.target == a.TARGETS {
            let mut types = vec![a.TARGETS, a.URIS, a.PLAIN_UTF8, a.UTF8_STRING, a.PLAIN];
            if crate::dnd::portal::works() {
                types.extend([a.PORTAL1, a.PORTAL2]);
            }
            self.conn.change_property32(PropMode::REPLACE, r.requestor, prop, AtomEnum::ATOM, &types).is_ok()
        } else {
            let text = if r.target == a.URIS {
                Some(crate::dnd::uri_list(files))
            } else if r.target == a.PORTAL1 || r.target == a.PORTAL2 {
                crate::dnd::portal::export(files)
            } else if [a.PLAIN_UTF8, a.UTF8_STRING, a.PLAIN].contains(&r.target) {
                Some(files.iter().map(|p| p.display().to_string()).collect::<Vec<_>>().join("\n"))
            } else {
                None
            };
            text.is_some_and(|t| self.conn.change_property8(PropMode::REPLACE, r.requestor, prop, r.target, t.as_bytes()).is_ok())
        };
        let n = SelectionNotifyEvent { response_type: SELECTION_NOTIFY_EVENT, sequence: 0, time: r.time, requestor: r.requestor, selection: r.selection, target: r.target, property: if ok { prop } else { NONE } };
        let _ = self.conn.send_event(false, r.requestor, EventMask::NO_EVENT, n);
    }

    fn message(&mut self, m: ClientMessageEvent) {
        let d = m.data.as_data32();
        let a = &self.a;
        let kind = m.type_;
        if kind == a.XdndStatus {
            let Some(o) = self.out.as_mut() else { return };
            if o.target.is_none_or(|t| t.win != d[0]) {
                return;
            }
            o.waiting = false;
            o.accepted = d[1] & 1 != 0;
            if o.released.is_some() {
                self.drop_now();
            } else if let (Some(t), Some((x, y, time))) = (o.target, o.held.take()) {
                o.waiting = true;
                self.position(t, x, y, time);
            }
        } else if kind == a.XdndFinished {
            if self.out.as_ref().is_some_and(|o| o.dropped.is_some()) {
                self.end();
            }
        } else if kind == a.XdndEnter {
            self.enter(d);
        } else if kind == a.XdndPosition {
            self.over(d);
        } else if kind == a.XdndLeave {
            if let Some(i) = self.inc.take() {
                if i.files.is_some() {
                    self.send(Ev::Leave);
                }
            }
        } else if kind == a.XdndDrop {
            let Some(i) = self.inc.take() else { return };
            let took = i.files.is_some();
            if took {
                self.send(Ev::Drop);
            }
            let action = if took { self.a.XdndActionCopy } else { NONE };
            self.post(i.source, i.source, self.a.XdndFinished, [self.win, took as u32, action, 0, 0]);
        }
    }

    // --- Others' drags over us ---

    fn enter(&mut self, d: [u32; 5]) {
        let source = d[0];
        let types: Vec<Atom> = if d[1] & 1 != 0 {
            self.conn.get_property(false, source, self.a.XdndTypeList, AtomEnum::ATOM, 0, 4096).ok().and_then(|c| c.reply().ok()).and_then(|r| r.value32().map(|v| v.collect())).unwrap_or_default()
        } else {
            d[2..].iter().copied().filter(|&a| a != NONE).collect()
        };
        self.inc = Some(In { source, uris: types.contains(&self.a.URIS), files: None });
    }

    fn over(&mut self, d: [u32; 5]) {
        let Some(i) = &self.inc else { return };
        let (source, uris, asked) = (i.source, i.uris, i.files.is_some());
        let (x, y) = ((d[2] >> 16) as i16, (d[2] & 0xffff) as i16);
        let (lx, ly) = self.local(x, y);
        if uris && !asked {
            let files = self.fetch(d[3]).filter(|f| !f.is_empty());
            if let (Some(f), Some(i)) = (&files, &mut self.inc) {
                i.files = Some(f.clone());
            }
            if let Some(f) = files {
                self.send(Ev::Enter { x: lx, y: ly, files: Some(f) });
            }
        } else if asked {
            self.send(Ev::Motion { x: lx, y: ly });
        }
        let took = self.inc.as_ref().is_some_and(|i| i.files.is_some());
        // Took: keep the positions coming (bit 2), whatever the spot.
        let action = if took { self.a.XdndActionCopy } else { NONE };
        self.post(source, source, self.a.XdndStatus, [self.win, if took { 3 } else { 0 }, 0, 0, action]);
    }

    /// The files dragged over us, as a uri-list (a slow giver gets 2 s).
    fn fetch(&mut self, time: u32) -> Option<Vec<PathBuf>> {
        self.conn.convert_selection(self.me, self.a.XdndSelection, self.a.URIS, self.a.POLKA_DROP, time).ok()?;
        self.conn.flush().ok()?;
        let until = Instant::now() + Duration::from_secs(2);
        loop {
            match self.conn.poll_for_event().ok()? {
                Some(Event::SelectionNotify(n)) if n.requestor == self.me => {
                    if n.property == NONE {
                        return None;
                    }
                    let r = self.conn.get_property(true, self.me, self.a.POLKA_DROP, AtomEnum::ANY, 0, u32::MAX / 4).ok()?.reply().ok()?;
                    return Some(crate::dnd::parse_uris(&String::from_utf8_lossy(&r.value)));
                }
                Some(e) => self.queue.push_back(e),
                None => {
                    let left = until.saturating_duration_since(Instant::now());
                    if left.is_zero() {
                        return None;
                    }
                    let mut p = [libc::pollfd { fd: self.conn.stream().as_raw_fd(), events: libc::POLLIN, revents: 0 }];
                    unsafe { libc::poll(p.as_mut_ptr(), 1, left.as_millis().min(100) as i32) };
                }
            }
        }
    }
}
