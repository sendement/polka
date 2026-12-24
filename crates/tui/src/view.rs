//! A file shown in place of the panes: text with its colours, or a picture.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock};

use image::RgbaImage;
use polka_core::i18n::tr;
use polka_core::input::Action;
use polka_core::syntax;
use polka_core::textdoc::{TAB, TextDoc};
use ratatui::Frame;
use ratatui::layout::Rect;
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::Paragraph;
use unicode_width::UnicodeWidthChar;

use crate::art::{self, Pic};
use crate::icons::{Icons, Mode, Ready};

type Wake = Arc<dyn Fn() + Send + Sync>;

pub struct Viewer {
    pub name: String,
    pub what: What,
}

pub enum What {
    Text(Box<TextView>),
    Image(Box<ImageView>),
}

#[derive(Debug, PartialEq)]
pub enum Out {
    Stay,
    Close,
    /// Another picture of the folder: the cursor goes with it.
    Moved(String),
}

/// What a file is shown as here; None: it's for other programs.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Kind {
    Text,
    Image,
}

pub fn kind(path: &Path, name: &str) -> Option<Kind> {
    use polka_core::{media, picture, textdoc};
    if picture::is_picture(path, name) {
        return Some(Kind::Image);
    }
    let ext = name.rsplit_once('.').map(|(_, e)| e.to_lowercase()).unwrap_or_default();
    // (A .ts of video may well start like text.)
    if polka_core::launch::runs(path) || media::AUDIO.contains(&ext.as_str()) || (media::VIDEO.contains(&ext.as_str()) && syntax::detect(name).is_none()) {
        return None;
    }
    let file = std::fs::metadata(path).is_ok_and(|m| m.is_file());
    (file && textdoc::sniff(path)).then_some(Kind::Text)
}

impl Viewer {
    pub fn open(kind: Kind, path: &Path, name: String, siblings: Vec<PathBuf>, wake: Wake) -> std::io::Result<Viewer> {
        let what = match kind {
            Kind::Text => {
                let w = wake.clone();
                What::Text(Box::new(TextView::new(TextDoc::load(path, &name, move || w())?)))
            }
            Kind::Image => What::Image(Box::new(ImageView::new(path, siblings, wake))),
        };
        Ok(Viewer { name, what })
    }

    pub fn action(&mut self, a: Action) -> Out {
        if a == Action::Back {
            return Out::Close;
        }
        match &mut self.what {
            What::Text(t) => {
                let page = t.height.saturating_sub(1).max(1) as isize;
                match a {
                    Action::Up => t.scroll(-1),
                    Action::Down => t.scroll(1),
                    Action::LeftTrigger => t.scroll(-page),
                    Action::RightTrigger => t.scroll(page),
                    Action::Left => t.left = t.left.saturating_sub(8),
                    Action::Right if !t.wrap => t.left = (t.left + 8).min(t.widest.saturating_sub(8)),
                    Action::Home => (t.top, t.left) = (0, 0),
                    Action::End => t.scroll(isize::MAX / 2),
                    Action::PrevTab => t.next(-1),
                    Action::NextTab => t.next(1),
                    Action::Select => t.wrap = !t.wrap,
                    _ => {}
                }
            }
            What::Image(v) => {
                let zoomed = v.zoom > 1.0;
                match a {
                    Action::Left | Action::Right | Action::PrevTab | Action::NextTab if !zoomed || matches!(a, Action::PrevTab | Action::NextTab) => {
                        if let Some(p) = v.step(if matches!(a, Action::Left | Action::PrevTab) { -1 } else { 1 }) {
                            self.name = p.file_name().unwrap_or_default().to_string_lossy().into_owned();
                            return Out::Moved(self.name.clone());
                        }
                    }
                    Action::Left => v.shift(-1.0, 0.0),
                    Action::Right => v.shift(1.0, 0.0),
                    Action::Up => v.shift(0.0, -1.0),
                    Action::Down => v.shift(0.0, 1.0),
                    Action::RightTrigger => v.zoom_by(1.25),
                    Action::LeftTrigger => v.zoom_by(0.8),
                    Action::Accept => v.actual(),
                    Action::Home => (v.zoom, v.pan) = (1.0, (0.0, 0.0)),
                    _ => {}
                }
            }
        }
        Out::Stay
    }

    pub fn draw(&mut self, f: &mut Frame, icons: &mut Icons, area: Rect) {
        match &mut self.what {
            What::Text(t) => t.draw(f, area),
            What::Image(v) => v.draw(f, icons, area),
        }
    }

    /// What the line at the bottom says about it.
    pub fn info(&self) -> String {
        match &self.what {
            What::Text(t) => {
                let line = t.rows.get(t.top).map_or(0, |r| r.line) + 1;
                let mut s = vec![format!("{line} / {} {}", t.doc.lines.len(), tr("lines"))];
                s.extend(t.doc.lang.map(str::to_string));
                if t.doc.truncated {
                    s.push("…".into());
                }
                if !t.found.is_empty() {
                    s.push(format!("«{}» {} / {}", t.query, t.at + 1, t.found.len()));
                }
                s.join(" · ")
            }
            What::Image(v) => {
                let mut s = Vec::new();
                if let Some(Ok((_, full))) = v.image.get() {
                    s.push(format!("{} × {}", full[0], full[1]));
                }
                s.push(format!("{} / {}", v.index + 1, v.siblings.len()));
                if v.zoom != 1.0 {
                    s.push(format!("{}%", (v.zoom * 100.0).round()));
                }
                s.join(" · ")
            }
        }
    }
}

// ---------------------------------------------------------------- text

/// A line, or a piece of a wrapped one.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Row {
    pub line: usize,
    pub start: usize,
    pub end: usize,
}

pub struct TextView {
    pub doc: TextDoc,
    pub rows: Vec<Row>,
    /// What the rows were made for.
    made: Option<Option<usize>>,
    pub top: usize,
    pub left: usize,
    pub wrap: bool,
    widest: usize,
    height: usize,
    pub query: String,
    /// Where it is found: line, and bytes in it.
    pub found: Vec<(usize, usize, usize)>,
    pub at: usize,
}

fn wide(c: char) -> usize {
    if c == '\t' { TAB } else { c.width().unwrap_or(1) }
}

impl TextView {
    fn new(doc: TextDoc) -> TextView {
        TextView { doc, rows: Vec::new(), made: None, top: 0, left: 0, wrap: true, widest: 0, height: 1, query: String::new(), found: Vec::new(), at: 0 }
    }

    fn scroll(&mut self, d: isize) {
        let last = self.rows.len().saturating_sub(self.height);
        self.top = self.top.saturating_add_signed(d).min(last);
    }

    pub fn wheel(&mut self, d: isize) {
        self.scroll(d);
    }

    /// Lines cut to `cols`; the same place stays on top.
    fn layout(&mut self, cols: usize) {
        let want = self.wrap.then_some(cols.max(4));
        if self.made == Some(want) {
            return;
        }
        let keep = self.rows.get(self.top).copied();
        let mut rows = Vec::with_capacity(self.doc.lines.len());
        self.widest = 0;
        for line in 0..self.doc.lines.len() {
            let text = self.doc.line(line);
            let Some(cols) = want else {
                self.widest = self.widest.max(text.chars().map(wide).sum());
                rows.push(Row { line, start: 0, end: text.len() });
                continue;
            };
            let (mut start, mut w, mut space) = (0, 0, None);
            for (i, c) in text.char_indices() {
                let cw = wide(c);
                if w + cw > cols && i > start {
                    // After the last space, or right here.
                    let cut = space.filter(|s| *s > start).unwrap_or(i);
                    rows.push(Row { line, start, end: cut });
                    start = cut;
                    w = text[start..i].chars().map(wide).sum();
                    space = None;
                }
                w += cw;
                if c == ' ' || c == '\t' {
                    space = Some(i + c.len_utf8());
                }
            }
            rows.push(Row { line, start, end: text.len() });
        }
        self.rows = rows;
        self.made = Some(want);
        self.left = 0;
        if let Some(k) = keep {
            self.top = self.row_of(k.line, k.start);
        }
    }

    fn row_of(&self, line: usize, at: usize) -> usize {
        self.rows.partition_point(|r| (r.line, r.start) <= (line, at)).saturating_sub(1)
    }

    /// Look for this (any case); false if it isn't there.
    pub fn find(&mut self, query: &str) -> bool {
        self.query = query.to_string();
        self.found.clear();
        // (Letters are compared one by one: lower case may be longer.)
        let want: Vec<char> = query.chars().flat_map(char::to_lowercase).collect();
        if want.is_empty() {
            return true;
        }
        for line in 0..self.doc.lines.len() {
            let text = self.doc.line(line);
            let mut from = 0;
            while let Some((i, _)) = text[from..].char_indices().next().map(|(i, c)| (from + i, c)) {
                match matched(&text[i..], &want) {
                    Some(n) => {
                        self.found.push((line, i, i + n));
                        from = i + n;
                    }
                    None => from = i + text[i..].chars().next().map_or(1, char::len_utf8),
                }
            }
        }
        // The first from here on.
        let here = self.rows.get(self.top).map_or((0, 0), |r| (r.line, r.start));
        self.at = self.found.iter().position(|m| (m.0, m.1) >= here).unwrap_or(0);
        self.reveal();
        !self.found.is_empty()
    }

    pub fn next(&mut self, d: isize) {
        if !self.found.is_empty() {
            self.at = (self.at as isize + d).rem_euclid(self.found.len() as isize) as usize;
            self.reveal();
        }
    }

    fn reveal(&mut self) {
        let Some(&(line, start, _)) = self.found.get(self.at) else { return };
        let row = self.row_of(line, start);
        if row < self.top || row >= self.top + self.height {
            self.top = row.saturating_sub(self.height / 3).min(self.rows.len().saturating_sub(self.height));
        }
        if !self.wrap {
            let col: usize = self.doc.line(line)[..start].chars().map(wide).sum();
            if col < self.left || col > self.left + 40 {
                self.left = col.saturating_sub(20);
            }
        }
    }

    fn draw(&mut self, f: &mut Frame, area: Rect) {
        self.doc.poll_highlight();
        let digits = self.doc.lines.len().to_string().len().max(3);
        // (Numbers where there's room for them.)
        let gutter = if area.width > 50 { digits + 2 } else { 0 };
        let cols = (area.width as usize).saturating_sub(gutter);
        self.height = area.height as usize;
        self.layout(cols);
        self.scroll(0);
        let mut out = Vec::with_capacity(self.height);
        for r in self.rows.iter().skip(self.top).take(self.height) {
            let mut spans = Vec::new();
            if gutter > 0 {
                let n = if r.start == 0 { (r.line + 1).to_string() } else { String::new() };
                spans.push(Span::styled(format!("{n:>digits$}  "), Style::new().fg(Color::DarkGray)));
            }
            self.pieces(r, cols, &mut spans);
            out.push(Line::from(spans));
        }
        f.render_widget(Paragraph::new(out), area);
    }

    /// A row's text in pieces of one look.
    fn pieces(&self, r: &Row, cols: usize, spans: &mut Vec<Span<'static>>) {
        let text = self.doc.line(r.line);
        let colours = self.doc.spans.get(r.line).map_or(&[][..], |s| &s[..]);
        let first = self.found.partition_point(|m| m.0 < r.line);
        let hits: Vec<(usize, (usize, usize))> = self.found[first..].iter().take_while(|m| m.0 == r.line).enumerate().map(|(n, m)| (first + n, (m.1, m.2))).collect();
        let (mut col, mut piece, mut look) = (0, String::new(), Style::new());
        let mut k = colours.partition_point(|s| s.end <= r.start);
        for (i, c) in text[r.start..r.end].char_indices() {
            let (i, w) = (i + r.start, wide(c));
            col += w;
            if col <= self.left {
                continue;
            }
            if col > self.left + cols {
                break;
            }
            while colours.get(k).is_some_and(|s| s.end <= i) {
                k += 1;
            }
            let mut st = colours.get(k).filter(|s| s.start <= i).map_or(Style::new(), |s| class(syntax::NAMES[s.class as usize]));
            if let Some((n, _)) = hits.iter().find(|h| (h.1.0..h.1.1).contains(&i)) {
                st = Style::new().fg(Color::Black).bg(if *n == self.at { Color::Yellow } else { Color::Cyan });
            }
            if st != look && !piece.is_empty() {
                spans.push(Span::styled(std::mem::take(&mut piece), look));
            }
            look = st;
            match c {
                '\t' => piece.push_str(&" ".repeat(TAB)),
                // (Bytes that would tell the terminal something.)
                c if c.is_control() => piece.push('·'),
                c => piece.push(c),
            }
        }
        spans.push(Span::styled(piece, look));
    }
}

/// How many bytes of `s` match, from its start.
fn matched(s: &str, want: &[char]) -> Option<usize> {
    let mut left = want.iter();
    let mut end = 0;
    for (i, c) in s.char_indices() {
        if left.len() == 0 {
            break;
        }
        for l in c.to_lowercase() {
            if left.next() != Some(&l) {
                return None;
            }
        }
        end = i + c.len_utf8();
    }
    (left.len() == 0).then_some(end)
}

/// The terminal's own colours for parts of the code: they follow its scheme,
/// and the console has no others.
fn class(name: &str) -> Style {
    let s = Style::new();
    match name {
        "markup.heading" | "text.title" => return s.fg(Color::Cyan).add_modifier(Modifier::BOLD),
        "markup.bold" | "text.strong" => return s.add_modifier(Modifier::BOLD),
        "markup.link" | "text.uri" | "text.reference" => return s.fg(Color::Blue).add_modifier(Modifier::UNDERLINED),
        "markup.raw" | "text.literal" | "addition" | "diff.plus" => return s.fg(Color::Green),
        "deletion" | "diff.minus" | "boolean" => return s.fg(Color::Red),
        "variable.parameter" | "parameter" => return s,
        "string.escape" | "string.special" => return s.fg(Color::Yellow),
        _ => {}
    }
    match name.split('.').next().unwrap_or(name) {
        "comment" => s.fg(Color::DarkGray),
        "keyword" | "conditional" | "repeat" | "include" | "exception" | "label" | "preproc" | "tag" => s.fg(Color::Cyan),
        "string" | "character" => s.fg(Color::Green),
        "number" | "constant" | "escape" | "attribute" => s.fg(Color::Yellow),
        "function" | "method" | "constructor" | "property" | "field" => s.fg(Color::Blue),
        "type" | "namespace" | "module" => s.fg(Color::Yellow),
        _ => s,
    }
}

// ---------------------------------------------------------------- pictures

type Image = Result<(RgbaImage, [usize; 2]), String>;

/// What a drawing was made for.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Want {
    cols: u16,
    rows: u16,
    mode: Mode,
    cell: (u16, u16),
    back: [u8; 3],
    zoom: f32,
    pan: (f32, f32),
}

struct Made {
    n: u64,
    /// Within the area.
    at: Rect,
    what: Ready,
}

pub struct ImageView {
    pub siblings: Vec<PathBuf>,
    pub index: usize,
    image: Arc<OnceLock<Image>>,
    /// 1: the whole picture fits.
    pub zoom: f32,
    /// The middle of what's shown, off the picture's middle (its pixels).
    pan: (f32, f32),
    asked: Option<Want>,
    /// The newest asked for: older ones give up.
    newest: Arc<AtomicU64>,
    made: Arc<Mutex<Option<Made>>>,
    shown: Option<Made>,
    wake: Wake,
}

/// Pictures over this are brought down to it: no screen has more.
const SIDE: usize = 4096;

impl ImageView {
    fn new(path: &Path, siblings: Vec<PathBuf>, wake: Wake) -> ImageView {
        let index = siblings.iter().position(|p| p == path);
        let siblings = if index.is_some() { siblings } else { vec![path.to_path_buf()] };
        ImageView {
            siblings,
            index: index.unwrap_or(0),
            image: Default::default(),
            zoom: 1.0,
            pan: (0.0, 0.0),
            asked: None,
            newest: Default::default(),
            made: Default::default(),
            shown: None,
            wake,
        }
    }

    fn step(&mut self, d: isize) -> Option<PathBuf> {
        if self.siblings.len() < 2 {
            return None;
        }
        self.index = (self.index as isize + d).rem_euclid(self.siblings.len() as isize) as usize;
        self.image = Default::default();
        (self.zoom, self.pan, self.asked) = (1.0, (0.0, 0.0), None);
        self.siblings.get(self.index).cloned()
    }

    /// Screen pixels to one of the picture's when all of it fits; small ones
    /// aren't blown up without end.
    fn fit(full: (f32, f32), want: &Want) -> f32 {
        let (aw, ah) = (want.cols as f32 * want.cell.0 as f32, want.rows as f32 * want.cell.1 as f32);
        (aw / full.0).min(ah / full.1).min((256.0 / full.0.max(full.1)).max(1.0))
    }

    fn size(&self) -> Option<(f32, f32)> {
        self.image.get()?.as_ref().ok().map(|(i, _)| (i.width() as f32, i.height() as f32))
    }

    pub fn zoom_by(&mut self, k: f32) {
        let z = (self.zoom * k).clamp(1.0, 64.0);
        self.zoom = if z < 1.02 { 1.0 } else { z };
        self.shift(0.0, 0.0);
    }

    /// One picture pixel to one of the screen's, and back.
    fn actual(&mut self) {
        let (Some(full), Some(w)) = (self.size(), self.asked) else { return };
        let one = 1.0 / Self::fit(full, &w);
        self.zoom = if self.zoom != 1.0 || one <= 1.0 { 1.0 } else { one };
        self.shift(0.0, 0.0);
    }

    /// Move by a quarter of what's seen, not past the edges.
    fn shift(&mut self, dx: f32, dy: f32) {
        let (Some(full), Some(w)) = (self.size(), self.asked) else { return };
        let k = Self::fit(full, &w) * self.zoom;
        let seen = (w.cols as f32 * w.cell.0 as f32 / k, w.rows as f32 * w.cell.1 as f32 / k);
        let go = |at: f32, d: f32, seen: f32, all: f32| {
            let most = ((all - seen) / 2.0).max(0.0);
            (at + d * seen / 4.0).clamp(-most, most)
        };
        self.pan = (go(self.pan.0, dx, seen.0, full.0), go(self.pan.1, dy, seen.1, full.1));
    }

    fn draw(&mut self, f: &mut Frame, icons: &mut Icons, area: Rect) {
        if area.is_empty() {
            return;
        }
        let want = Want { cols: area.width, rows: area.height, mode: icons.mode, cell: icons.cell, back: icons.back, zoom: self.zoom, pan: self.pan };
        if self.asked != Some(want) {
            self.asked = Some(want);
            let n = NEXT.fetch_add(1, Ordering::Relaxed);
            self.newest.store(n, Ordering::Relaxed);
            let (image, newest, made, wake) = (self.image.clone(), self.newest.clone(), self.made.clone(), self.wake.clone());
            let path = self.siblings[self.index].clone();
            std::thread::spawn(move || {
                let image = image.get_or_init(|| load(&path));
                let old = || newest.load(Ordering::Relaxed) != n;
                if let (Ok((i, _)), false) = (image, old()) {
                    let (at, what) = make(i, &want, n);
                    let mut m = made.lock().unwrap();
                    if !old() {
                        *m = Some(Made { n, at, what });
                    }
                }
                wake();
            });
        }
        if let Some(m) = self.made.lock().unwrap().take() {
            self.shown = Some(m);
        }
        if let Some(Err(e)) = self.image.get() {
            f.render_widget(Paragraph::new(e.clone()).centered().style(Style::new().fg(Color::Red)), Rect { y: area.y + area.height / 2, height: 1, ..area });
            return;
        }
        // (The one before stays till the next is ready.)
        if let Some(m) = &mut self.shown {
            let r = Rect::new(area.x + m.at.x, area.y + m.at.y, m.at.width, m.at.height);
            if r.intersection(area) == r {
                icons.draw_big(f.buffer_mut(), r, m.n, &mut m.what);
            }
        } else {
            f.render_widget(Paragraph::new("…").centered(), Rect { y: area.y + area.height / 2, height: 1, ..area });
        }
    }
}

/// Numbers of the drawings, never the same twice.
static NEXT: AtomicU64 = AtomicU64::new(1);

fn load(path: &Path) -> Image {
    let lower = path.to_string_lossy().to_lowercase();
    if lower.ends_with(".svg") || lower.ends_with(".svgz") {
        return art::svg(path, 1600);
    }
    if polka_core::xcursor::is_cursor(path) {
        let f = polka_core::xcursor::largest(path).and_then(|f| f.into_iter().next()).ok_or("not a cursor")?;
        let i = RgbaImage::from_raw(f.width, f.height, f.rgba).ok_or("not a cursor")?;
        return Ok((i, [f.width as usize, f.height as usize]));
    }
    let d = polka_core::picture::decode(path, SIDE)?;
    Ok((d.image, d.full))
}

/// The part of the picture asked for, as the terminal takes it.
fn make(img: &RgbaImage, w: &Want, n: u64) -> (Rect, Ready) {
    let full = (img.width() as f32, img.height() as f32);
    let (cw, ch) = (w.cell.0 as f32, w.cell.1 as f32);
    let (aw, ah) = (w.cols as f32 * cw, w.rows as f32 * ch);
    let k = ImageView::fit(full, w) * w.zoom;
    // What's seen of the picture, and its size on the screen.
    let (sw, sh) = ((aw / k).min(full.0).max(1.0), (ah / k).min(full.1).max(1.0));
    let x = ((full.0 - sw) / 2.0 + w.pan.0).clamp(0.0, full.0 - sw);
    let y = ((full.1 - sh) / 2.0 + w.pan.1).clamp(0.0, full.1 - sh);
    let (dw, dh) = (sw * k, sh * k);
    let cols = ((dw / cw - 0.01).ceil() as u16).clamp(1, w.cols);
    let rows = ((dh / ch - 0.01).ceil() as u16).clamp(1, w.rows);
    // Dots of a cell in this mode.
    let (gx, gy) = match w.mode {
        Mode::Kitty | Mode::Sixel => (w.cell.0 as u32, w.cell.1 as u32),
        Mode::Console => (2, 4),
        _ => (art::CW as u32, art::CH as u32),
    };
    let (pw, ph) = (cols as u32 * gx, rows as u32 * gy);
    let tw = ((dw / cw * gx as f32).round() as u32).clamp(1, pw);
    let th = ((dh / ch * gy as f32).round() as u32).clamp(1, ph);
    let part = image::imageops::crop_imm(img, x as u32, y as u32, (sw.round() as u32).max(1), (sh.round() as u32).max(1));
    let filter = if k > 3.0 { image::imageops::FilterType::Nearest } else { image::imageops::FilterType::Triangle };
    let small = image::imageops::resize(&*part, tw, th, filter);
    let mut pic = Pic { w: pw as usize, h: ph as usize, px: vec![[0; 4]; (pw * ph) as usize] };
    let (ox, oy) = ((pw - tw) / 2, (ph - th) / 2);
    for (px, py, c) in small.enumerate_pixels() {
        pic.px[((py + oy) * pw + px + ox) as usize] = c.0;
    }
    let at = Rect::new((w.cols - cols) / 2, (w.rows - rows) / 2, cols, rows);
    let what = match w.mode {
        Mode::Kitty => Ready::Escapes(art::kitty_send(&pic, Icons::big_id(n), cols, rows)),
        Mode::Sixel => Ready::Escapes(art::sixel(&pic, w.back)),
        Mode::Console => {
            // Its own colours for the time it's shown.
            let t = image::imageops::thumbnail(&small, tw.min(64), th.min(64));
            let sample = Pic { w: t.width() as usize, h: t.height() as usize, px: t.pixels().map(|p| p.0).collect() };
            let palette = art::palette_for(&[(sample, 1.0)]);
            Ready::Console(art::octants(&pic, &palette), palette)
        }
        _ => Ready::Mosaic(art::mosaic(&pic)),
    };
    (at, what)
}
