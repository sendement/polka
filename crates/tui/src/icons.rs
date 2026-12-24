//! Icons of the desktop's theme in the terminal, the best way it can:
//! pictures (kitty, Sixel), the console's own font, or a mosaic of blocks.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use polka_core::icontheme as theme;
use polka_core::vfs::Entry;
use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use ratatui::style::{Color, Modifier, Style};

use crate::art::{self, MCell, Oct, Palette, Pic, Tile};
use crate::vt;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
    /// Plain marks.
    Off,
    /// Block characters; in any colour, or the 256 standard ones.
    Mosaic { truecolor: bool },
    Kitty,
    Sixel,
    /// Tiles in the Linux console's font.
    Console,
}

/// A picture over many cells, turned into what the terminal takes.
pub enum Ready {
    /// For kitty (empty once sent) or Sixel.
    Escapes(Vec<u8>),
    Mosaic(Vec<Vec<MCell>>),
    Console(Vec<Vec<Oct>>, Palette),
}

/// The console's font being made up.
pub struct Tty {
    pub console: Option<vt::Console>,
    pub text: vt::Font,
    pub slots: vt::Slots,
    /// The icons' colours, the ones wanted now (a big picture has its own),
    /// and those the console has.
    pub palette: Palette,
    want: Palette,
    set: Option<Palette>,
}

type Key = (PathBuf, u16, u16);
/// Drawn already, by picture and size in cells; None: it can't be.
type Kept<T> = HashMap<Key, Option<T>>;
/// A file's own icon, found on a thread: a picture, or a name in the theme.
type Own = Arc<Mutex<HashMap<PathBuf, Option<Option<String>>>>>;

pub struct Icons {
    pub mode: Mode,
    /// A cell in pixels.
    pub cell: (u16, u16),
    pub back: [u8; 3],
    theme: String,
    color: Option<String>,
    text: [u8; 3],
    names: HashMap<String, Option<PathBuf>>,
    own: Own,
    wake: Arc<dyn Fn() + Send + Sync>,
    pub tty: Option<Tty>,
    mosaics: Kept<Vec<Vec<MCell>>>,
    tiles: Kept<Vec<Vec<Tile>>>,
    /// Pictures the terminal has (kitty), by number.
    sent: Kept<u32>,
    sixels: Kept<Vec<u8>>,
    /// Sixel pictures of this frame, and of the one on screen.
    placed: Vec<(Rect, PathBuf)>,
    shown: Option<Vec<(Rect, PathBuf)>>,
    /// Escapes to go out before the frame.
    out: Vec<u8>,
    /// No room was left in the console's font.
    full: bool,
    /// The big picture the terminal has, and if this frame shows one.
    big: Option<u64>,
    big_now: bool,
    /// The console got other colours: what it has drawn keeps the old ones.
    recoloured: bool,
}

/// How many pictures are kept before starting over.
const KEEP: usize = 600;

impl Icons {
    pub fn new(mode: Mode, cell: (u16, u16), back: [u8; 3], wanted: Option<String>, color: Option<String>, wake: Arc<dyn Fn() + Send + Sync>) -> Self {
        let mut icons = Icons {
            mode,
            cell: (cell.0.max(1), cell.1.max(1)),
            back,
            theme: String::new(),
            color,
            text: if dark(back) { [220; 3] } else { [40; 3] },
            names: HashMap::new(),
            own: Default::default(),
            wake,
            tty: None,
            mosaics: HashMap::new(),
            tiles: HashMap::new(),
            sent: HashMap::new(),
            sixels: HashMap::new(),
            placed: Vec::new(),
            shown: None,
            out: Vec::new(),
            full: false,
            big: None,
            big_now: false,
            recoloured: false,
        };
        icons.theme = icons.themed(wanted);
        icons
    }

    /// The Linux console: its font read, its colours picked from the theme.
    pub fn use_console(&mut self, console: Option<vt::Console>, old: &vt::Font) {
        let text = vt::text_font(old, &vt::system_fonts(old.w, old.h));
        self.cell = (old.w as u16, old.h as u16);
        self.mode = Mode::Console;
        let palette = self.palette();
        self.tty = Some(Tty { console, slots: vt::Slots::new(&text), text, palette, want: palette, set: None });
    }

    /// The console's colours for this theme.
    fn palette(&mut self) -> Palette {
        let common = [("folder", 6.0), ("text-x-generic", 1.0), ("image-x-generic", 1.0), ("audio-x-generic", 1.0), ("video-x-generic", 1.0), ("package-x-generic", 1.0), ("application-pdf", 1.0), ("text-html", 1.0), ("application-x-executable", 1.0)];
        let pics: Vec<(Pic, f32)> = common.iter().filter_map(|(n, w)| Some((Pic::load(&self.find(&[n])?, 48, 48, 1.0)?, *w))).collect();
        art::palette_for(&pics)
    }

    /// The theme's own name (None in the settings: the desktop's).
    pub fn theme(&self) -> &str {
        &self.theme
    }

    /// Another icon theme or colour of folders.
    pub fn set_look(&mut self, wanted: Option<String>, color: Option<String>) {
        let theme = self.themed(wanted);
        if (&theme, &color) == (&self.theme, &self.color) {
            return;
        }
        (self.theme, self.color) = (theme, color);
        self.names.clear();
        self.mosaics.clear();
        self.tiles.clear();
        self.sixels.clear();
        let gone = self.forget();
        self.out.extend(gone);
        self.shown = None;
        if self.tty.is_some() {
            let palette = self.palette();
            let t = self.tty.as_mut().unwrap();
            (t.palette, t.want) = (palette, palette);
            t.slots.clear();
        }
    }

    fn themed(&self, wanted: Option<String>) -> String {
        if self.mode == Mode::Off {
            return String::new();
        }
        theme::variant(&wanted.or_else(theme::detect_theme).unwrap_or_else(|| "hicolor".into()), dark(self.back))
    }

    /// Small icons in rows of a list make sense (a mosaic of 2×1
    /// characters shows nothing).
    pub fn in_rows(&self) -> bool {
        matches!(self.mode, Mode::Kitty | Mode::Sixel | Mode::Console)
    }

    /// Columns a picture `rows` high takes, to look square.
    pub fn cols(&self, rows: u16) -> u16 {
        ((rows as f32 * self.cell.1 as f32 / self.cell.0 as f32).round() as u16).max(1)
    }

    fn find(&mut self, names: &[&str]) -> Option<PathBuf> {
        let key = names.join("|");
        if let Some(f) = self.names.get(&key) {
            return f.clone();
        }
        let f = theme::find(&self.theme, names, 64, self.color.as_deref(), self.text);
        self.names.insert(key, f.clone());
        f
    }

    /// A picture for these names, instead of the theme's.
    #[cfg(test)]
    pub fn put(&mut self, names: &[&str], file: &Path) {
        self.names.insert(names.join("|"), Some(file.into()));
    }

    /// The picture file for an entry; `path` is where it is on the disk.
    fn picture(&mut self, e: &Entry, path: Option<&Path>) -> Option<PathBuf> {
        if e.is_dir {
            if let Some((exe, img)) = path.and_then(polka_core::steam::icon) {
                if let Some(p) = exe.and_then(|e| self.own(&e)).or(img) {
                    return Some(p);
                }
            }
            return self.find(&theme::folder_icon_names(path));
        }
        let lower = e.name.to_lowercase();
        if [".desktop", ".exe", ".dll"].iter().any(|x| lower.ends_with(x)) {
            if let Some(p) = path.and_then(|p| self.own(p)) {
                return Some(p);
            }
        }
        let names = theme::file_icon_names(e);
        self.find(&names.iter().map(String::as_str).collect::<Vec<_>>())
    }

    /// The icon a program or launcher carries; None till it's found.
    fn own(&mut self, path: &Path) -> Option<PathBuf> {
        let known = self.own.lock().unwrap().get(path).cloned();
        match known {
            Some(found) => {
                let s = found??;
                match s.strip_prefix("file://") {
                    Some(p) => Some(p.into()),
                    None => self.find(&[&s]),
                }
            }
            None => {
                self.own.lock().unwrap().insert(path.into(), None);
                let (path, own, wake) = (path.to_path_buf(), self.own.clone(), self.wake.clone());
                std::thread::spawn(move || {
                    let r = if path.to_string_lossy().to_lowercase().ends_with(".desktop") { theme::desktop_icon(&path) } else { theme::exe_icon(&path).map(|p| theme::uri(&p)) };
                    own.lock().unwrap().insert(path, Some(r));
                    wake();
                });
                None
            }
        }
    }

    /// The entry's icon into `r`; false if there's none to show.
    pub fn draw(&mut self, buf: &mut Buffer, r: Rect, e: &Entry, path: Option<&Path>) -> bool {
        if self.mode == Mode::Off || r.is_empty() {
            return false;
        }
        let Some(file) = self.picture(e, path) else { return false };
        let key = (file, r.width, r.height);
        let (pw, ph) = ((r.width * self.cell.0) as usize, (r.height * self.cell.1) as usize);
        match self.mode {
            Mode::Off => false,
            Mode::Mosaic { truecolor } => self.mosaic(buf, r, key, truecolor),
            Mode::Kitty => {
                if self.sent.len() > KEEP {
                    // Forgotten by the terminal too, then sent anew.
                    let gone = self.forget();
                    self.out.extend(gone);
                }
                let next = self.sent.len() as u32 + 1;
                let id = match self.sent.get(&key) {
                    Some(id) => *id,
                    None => {
                        let id = Pic::load(&key.0, pw, ph, 1.0).map(|p| {
                            // (Not a number another program might have used.)
                            let id = 0x50_0000 + next;
                            self.out.extend(art::kitty_send(&p, id, r.width, r.height));
                            id
                        });
                        self.sent.insert(key, id);
                        id
                    }
                };
                let Some(id) = id else { return false };
                kitty_cells(buf, r, id);
                true
            }
            Mode::Sixel => {
                if self.sixels.len() > KEEP {
                    self.sixels.clear();
                }
                let back = self.back;
                let ok = self.sixels.entry(key.clone()).or_insert_with(|| Pic::load(&key.0, pw, ph, 1.0).map(|p| art::sixel(&p, back))).is_some();
                if ok {
                    self.placed.push((r, key.0));
                }
                ok
            }
            Mode::Console => {
                let Some(tty) = &mut self.tty else { return false };
                let (w, h, pal) = (self.cell.0 as usize, self.cell.1 as usize, tty.palette);
                let tiles = self.tiles.entry(key.clone()).or_insert_with(|| Pic::load(&key.0, pw, ph, 1.0).map(|p| art::tiles(&p, w, h, &pal)));
                let Some(tiles) = tiles else { return false };
                let shapes: Vec<&Vec<u8>> = tiles.iter().flatten().map(|t| &t.bits).collect();
                let Some(chars) = tty.slots.place(&shapes) else {
                    self.full = true;
                    // The colours alone say what it is, till there's room.
                    return r.height > 1 && self.mosaic(buf, r, key, false);
                };
                let mut chars = chars.into_iter();
                for (y, row) in tiles.iter().enumerate() {
                    for (x, t) in row.iter().enumerate() {
                        let c = &mut buf[(r.x + x as u16, r.y + y as u16)];
                        c.set_char(chars.next().unwrap()).set_style(Style::new().fg(Color::Indexed(t.fg)).bg(Color::Indexed(t.bg)));
                    }
                }
                true
            }
        }
    }

    fn mosaic(&mut self, buf: &mut Buffer, r: Rect, key: Key, truecolor: bool) -> bool {
        let (w, h) = (r.width as usize * art::CW, r.height as usize * art::CH);
        let stretch = (self.cell.0 as f32 / art::CW as f32) / (self.cell.1 as f32 / art::CH as f32);
        let cells = self.mosaics.entry(key).or_insert_with_key(|k| Pic::load(&k.0, w, h, stretch).map(|p| art::mosaic(&p)));
        let Some(cells) = cells else { return false };
        put_mosaic(buf, r, cells, truecolor);
        true
    }

    /// Before a frame is drawn.
    pub fn begin(&mut self) {
        self.placed.clear();
        self.full = false;
        self.big_now = false;
        if let Some(t) = &mut self.tty {
            t.want = t.palette;
        }
    }

    /// The frame is in `buf`. True: it has to be drawn once more (the
    /// console's font was full, icons gone from the screen left it).
    pub fn end(&mut self, buf: &mut Buffer, over: Option<Rect>) -> bool {
        if !self.big_now {
            self.drop_big();
        }
        if let Some(r) = over {
            // A menu lies over them.
            self.placed.retain(|p| !p.0.intersects(r));
        }
        if self.mode != Mode::Console {
            return false;
        }
        // Bold is "a brighter colour" there, and those are the icons'.
        // (It also stays bright after a bright one till a colour is named.)
        for c in &mut buf.content {
            c.modifier.remove(Modifier::BOLD);
            match c.fg {
                Color::Reset | Color::Magenta | Color::LightMagenta | Color::LightGreen => c.fg = Color::Gray,
                _ => {}
            }
        }
        if let Some(t) = self.tty.as_mut().filter(|_| self.full) {
            t.slots.clear();
        }
        self.full
    }

    /// What goes to the terminal ahead of the frame (and the font into the
    /// console).
    pub fn before(&mut self) -> Vec<u8> {
        if let Some(Tty { console: Some(c), text, slots, .. }) = &mut self.tty {
            if slots.changed {
                if let Err(e) = c.show(text, slots) {
                    polka_core::log::line(format!("console font: {e}"));
                    self.mode = Mode::Off;
                }
            }
        }
        if let Some(t) = self.tty.as_mut().filter(|t| t.set != Some(t.want)) {
            for (i, c) in t.want.iter().enumerate() {
                self.out.extend_from_slice(format!("\x1b]P{i:x}{:02x}{:02x}{:02x}", c[0], c[1], c[2]).as_bytes());
            }
            // (The first time nothing is drawn yet.)
            self.recoloured |= t.set.is_some();
            t.set = Some(t.want);
        }
        std::mem::take(&mut self.out)
    }

    /// kitty's number for the big picture `n` (icons have others).
    pub fn big_id(n: u64) -> u32 {
        0x40_0000 + (n & 0xF_FFFF) as u32
    }

    fn big_key(n: u64, r: Rect) -> Key {
        (PathBuf::from(format!("big:{n}")), r.width, r.height)
    }

    /// The big picture is gone from the screen: from the terminal too.
    fn drop_big(&mut self) {
        let Some(n) = self.big.take() else { return };
        if self.mode == Mode::Kitty {
            self.out.extend_from_slice(format!("\x1b_Ga=d,d=I,i={},q=2\x1b\\", Self::big_id(n)).as_bytes());
        }
        let name = Self::big_key(n, Rect::ZERO).0;
        self.sixels.retain(|k, _| k.0 != name);
    }

    /// A picture made for `r`, the `n`th of all.
    pub fn draw_big(&mut self, buf: &mut Buffer, r: Rect, n: u64, what: &mut Ready) {
        let new = self.big != Some(n);
        self.big_now = true;
        match what {
            Ready::Escapes(e) if self.mode == Mode::Kitty => {
                if new {
                    let gone = self.big.take();
                    self.out.append(e);
                    if let Some(g) = gone {
                        self.out.extend_from_slice(format!("\x1b_Ga=d,d=I,i={},q=2\x1b\\", Self::big_id(g)).as_bytes());
                    }
                }
                kitty_cells(buf, r, Self::big_id(n));
            }
            Ready::Escapes(e) if self.mode == Mode::Sixel => {
                let key = Self::big_key(n, r);
                if new {
                    self.drop_big();
                    self.sixels.insert(key.clone(), Some(std::mem::take(e)));
                }
                self.placed.push((r, key.0));
            }
            Ready::Mosaic(cells) => put_mosaic(buf, r, cells, self.mode == Mode::Mosaic { truecolor: true }),
            Ready::Console(cells, palette) => {
                let Some(tty) = &mut self.tty else { return };
                tty.want = *palette;
                let mut used: Vec<u8> = cells.iter().flatten().map(|c| c.parts).collect();
                used.sort_unstable();
                used.dedup();
                let shapes: Vec<Vec<u8>> = used.iter().map(|p| art::oct_shape(*p, self.cell.0 as usize, self.cell.1 as usize)).collect();
                match tty.slots.place(&shapes.iter().collect::<Vec<_>>()) {
                    None => self.full = true,
                    Some(chars) => {
                        for (y, row) in cells.iter().enumerate() {
                            for (x, c) in row.iter().enumerate() {
                                let ch = chars[used.binary_search(&c.parts).unwrap()];
                                buf[(r.x + x as u16, r.y + y as u16)].set_char(ch).set_style(Style::new().fg(Color::Indexed(c.fg)).bg(Color::Indexed(c.bg)));
                            }
                        }
                    }
                }
            }
            Ready::Escapes(_) => {}
        }
        self.big = Some(n);
    }

    /// Sixel pictures aren't characters: the terminal is cleared and all of
    /// it drawn again when they move. So is the console in other colours.
    pub fn moved(&self) -> bool {
        self.recoloured || self.mode == Mode::Sixel && self.shown.as_ref() != Some(&self.placed)
    }

    /// The pictures to put over the frame just drawn.
    pub fn after(&mut self) -> Vec<u8> {
        self.recoloured = false;
        let mut out = Vec::new();
        for (r, file) in &self.placed {
            if let Some(Some(s)) = self.sixels.get(&(file.clone(), r.width, r.height)) {
                out.extend_from_slice(format!("\x1b[{};{}H", r.y + 1, r.x + 1).as_bytes());
                out.extend_from_slice(s);
            }
        }
        self.shown = Some(self.placed.clone());
        out
    }

    /// The window (or its font) has another size.
    pub fn resized(&mut self, cell: Option<(u16, u16)>) {
        self.shown = None;
        if let Some(c) = cell.filter(|c| self.mode != Mode::Console && c.0 > 0 && c.1 > 0 && *c != self.cell) {
            self.cell = c;
            self.mosaics.clear();
            self.sixels.clear();
            self.sent.clear();
        }
    }

    /// Characters the console has no picture for.
    pub fn missing(&self, chars: &str) -> bool {
        self.tty.as_ref().is_some_and(|t| {
            let have: HashSet<u16> = t.text.map.iter().map(|m| m.0).collect();
            chars.chars().any(|c| !have.contains(&(c as u32 as u16)))
        })
    }

    pub fn close(&mut self) -> Vec<u8> {
        if let Some(Tty { console: Some(c), .. }) = &mut self.tty {
            c.restore();
        }
        self.drop_big();
        let mut out = std::mem::take(&mut self.out);
        out.extend(self.forget());
        out
    }

    /// kitty's pictures deleted, each by its number.
    fn forget(&mut self) -> Vec<u8> {
        self.sent.drain().filter_map(|(_, id)| id).flat_map(|id| format!("\x1b_Ga=d,d=I,i={id},q=2\x1b\\").into_bytes()).collect()
    }
}

fn dark(back: [u8; 3]) -> bool {
    back.iter().map(|c| *c as u32).sum::<u32>() < 384
}

fn kitty_cells(buf: &mut Buffer, r: Rect, id: u32) {
    let style = Style::new().fg(Color::Rgb((id >> 16) as u8, (id >> 8) as u8, id as u8));
    for y in 0..r.height {
        for x in 0..r.width {
            buf[(r.x + x, r.y + y)].set_symbol(&art::kitty_cell(y, x)).set_style(style);
        }
    }
}

fn put_mosaic(buf: &mut Buffer, r: Rect, cells: &[Vec<MCell>], truecolor: bool) {
    let color = |c: Option<[u8; 3]>| match c {
        None => Color::Reset,
        Some(c) if truecolor => Color::Rgb(c[0], c[1], c[2]),
        Some(c) => Color::Indexed(art::to_256(c)),
    };
    for (y, row) in cells.iter().enumerate() {
        for (x, c) in row.iter().enumerate() {
            buf[(r.x + x as u16, r.y + y as u16)].set_char(c.ch).set_style(Style::new().fg(color(c.fg)).bg(color(c.bg)));
        }
    }
}
