//! The Linux console's own font. It has 512 characters at most: the text
//! keeps up to `TEXT` of them (Cyrillic and frames taken from the system's
//! other fonts if the current one hasn't them), the rest become tiles that
//! icons are put together from. All is put back at the end.

use std::collections::HashMap;
use std::io::{Read, Write};
use std::path::Path;

use ratatui::crossterm::event::KeyModifiers;

/// Characters of the font that stay text.
pub const TEXT: usize = 236;
const ALL: usize = 512;
/// The console shows U+F000 + n as character n of its font.
const DIRECT: u32 = 0xF000;

#[derive(Clone, Default)]
pub struct Font {
    pub w: usize,
    pub h: usize,
    /// Rows from the top, each padded to bytes.
    pub glyphs: Vec<Vec<u8>>,
    pub map: Vec<(u16, u16)>,
}

impl Font {
    pub fn glyph(&self, c: char) -> Option<&Vec<u8>> {
        let u = u16::try_from(c as u32).ok()?;
        self.map.iter().find(|m| m.0 == u).and_then(|m| self.glyphs.get(m.1 as usize))
    }

    /// The same, if no other character shares it.
    fn only(&self, c: char) -> Option<&Vec<u8>> {
        let u = u16::try_from(c as u32).ok()?;
        let at = self.map.iter().find(|m| m.0 == u)?.1;
        if u > 0x7E && self.map.iter().any(|m| m.1 == at && m.0 != u) { None } else { self.glyphs.get(at as usize) }
    }

    /// A PSF font file (either version, gzipped or not).
    pub fn read(path: &Path) -> Option<Font> {
        let raw = std::fs::read(path).ok()?;
        let mut data = Vec::new();
        if raw.starts_with(&[0x1f, 0x8b]) {
            flate2::read::GzDecoder::new(&raw[..]).read_to_end(&mut data).ok()?;
        } else {
            data = raw;
        }
        Font::parse(&data)
    }

    pub fn parse(d: &[u8]) -> Option<Font> {
        let (w, h, size, n, head, table, wide) = if d.starts_with(&[0x36, 0x04]) {
            let (mode, size) = (*d.get(2)?, *d.get(3)? as usize);
            (8, size, size, if mode & 1 != 0 { 512 } else { 256 }, 4, mode & 2 != 0, true)
        } else if d.starts_with(&[0x72, 0xb5, 0x4a, 0x86]) {
            let u = |i: usize| d.get(i * 4..i * 4 + 4).map(|b| u32::from_le_bytes(b.try_into().unwrap()) as usize);
            (u(7)?, u(6)?, u(5)?, u(4)?, u(2)?, u(3)? & 1 != 0, false)
        } else {
            return None;
        };
        if size == 0 || w == 0 || w > 64 || h > 128 || n > 4096 || size != w.div_ceil(8) * h {
            return None;
        }
        let body = d.get(head..head.checked_add(size * n)?)?;
        let glyphs = body.chunks(size).map(<[u8]>::to_vec).collect();
        let mut map = Vec::new();
        let rest = &d[head + size * n..];
        if table && wide {
            let (mut i, mut seq) = (0u16, false);
            for c in rest.as_chunks::<2>().0 {
                match u16::from_le_bytes(*c) {
                    0xFFFF => (i, seq) = (i + 1, false),
                    0xFFFE => seq = true,
                    u if !seq => map.push((u, i)),
                    _ => {}
                }
            }
        } else if table {
            for (i, entry) in rest.split(|b| *b == 0xFF).take(n).enumerate() {
                let single = entry.split(|b| *b == 0xFE).next().unwrap_or(&[]);
                map.extend(String::from_utf8_lossy(single).chars().filter_map(|c| Some((u16::try_from(c as u32).ok()?, i as u16))));
            }
        }
        Some(Font { w, h, glyphs, map })
    }
}

/// Marks no console font has, drawn here: on an 8×8 grid, a row a byte.
const OWN: [(char, [u8; 8]); 9] = [
    ('✓', [0, 0x01, 0x03, 0x06, 0x8C, 0xD8, 0x70, 0x20]),
    ('▸', [0, 0x40, 0x60, 0x70, 0x78, 0x70, 0x60, 0x40]),
    ('↪', [0, 0x60, 0x80, 0x84, 0x7E, 0x04, 0, 0]),
    ('▣', [0, 0x7E, 0x42, 0x5A, 0x5A, 0x42, 0x7E, 0]),
    ('▨', [0, 0x7E, 0x4A, 0x52, 0x62, 0x46, 0x7E, 0]),
    ('✱', [0, 0x18, 0x5A, 0x3C, 0x3C, 0x5A, 0x18, 0]),
    ('▏', [0x80; 8]),
    ('…', [0, 0, 0, 0, 0, 0, 0x92, 0]),
    ('▶', [0, 0x60, 0x78, 0x7E, 0x7E, 0x78, 0x60, 0]),
];

fn own(c: char, w: usize, h: usize) -> Option<Vec<u8>> {
    let rows = &OWN.iter().find(|o| o.0 == c)?.1;
    let stride = w.div_ceil(8);
    let mut out = vec![0u8; stride * h];
    for y in 0..h {
        for x in 0..w {
            if rows[y * 8 / h] & (0x80 >> (x * 8 / w)) != 0 {
                out[y * stride + x / 8] |= 0x80 >> (x % 8);
            }
        }
    }
    Some(out)
}

/// Characters worth a place in the font, the most needed first.
fn wanted() -> Vec<char> {
    let mut v: Vec<char> = (' '..='~').collect();
    v.extend("─│┌┐└┘╭╮╰╯✓…▏·▸↪▣▨♪▶✱█".chars());
    v.extend('А'..='я');
    v.extend("ЁёІіЇїЄєҐґЎў«»—–№ӘәҒғҚқҢңӨөҰұҮүҺһ".chars());
    v.extend("äöüßÄÖÜéèêëáàâãåæçíìîïñóòôõøúùûýąćęłńśźżĄĆĘŁŃŚŹŻÉÈÀÁÇÑÓÍÚ¿¡°×".chars());
    v
}

/// The text part of the console's font: what `wanted` asks, then whatever
/// else the current font has. The same shapes (A and А) share a place.
pub fn text_font(now: &Font, others: &[Font]) -> Font {
    let mut out = Font { w: now.w, h: now.h, ..Default::default() };
    let mut seen: HashMap<Vec<u8>, u16> = HashMap::new();
    let rest = now.map.iter().filter_map(|m| char::from_u32(m.0 as u32)).filter(|c| !(0xF000..0xF200).contains(&(*c as u32)));
    // The screen is cleared with character 32 whatever the map says.
    let blank = vec![0u8; now.w.div_ceil(8) * now.h];
    out.glyphs = vec![blank.clone(); 33];
    seen.insert(blank, 32);
    let mut free: Vec<usize> = (0..32).collect();
    let mut have = std::collections::HashSet::new();
    for c in wanted().into_iter().chain(rest) {
        let u = c as u32 as u16;
        if have.contains(&u) {
            continue;
        }
        // Rounded corners: the square ones do.
        let square = match c {
            '╭' => '┌',
            '╮' => '┐',
            '╰' => '└',
            '╯' => '┘',
            _ => c,
        };
        let fonts = || std::iter::once(now).chain(others.iter().filter(|f| (f.w, f.h) == (now.w, now.h)));
        // A stand-in (the kernel's own font has ± for ё) shares its place
        // with another character: one drawn for this very character first,
        // then the other fonts' look-alikes, then the current one's.
        let g = fonts()
            .find_map(|f| f.only(c).cloned())
            .or_else(|| own(c, now.w, now.h))
            .or_else(|| fonts().skip(1).find_map(|f| f.glyph(c).cloned()))
            .or_else(|| now.glyph(c).or(now.glyph(square)).cloned());
        let Some(g) = g else { continue };
        let at = match seen.get(&g) {
            Some(i) => *i,
            None => {
                let i = match free.pop() {
                    Some(i) => i,
                    None if out.glyphs.len() < TEXT => {
                        out.glyphs.push(Vec::new());
                        out.glyphs.len() - 1
                    }
                    None => continue,
                };
                out.glyphs[i] = g.clone();
                seen.insert(g, i as u16);
                i as u16
            }
        };
        have.insert(u);
        out.map.push((u, at));
    }
    out
}

/// The tiles' places in the font.
pub struct Slots {
    seen: HashMap<Vec<u8>, usize>,
    pub glyphs: Vec<Vec<u8>>,
    /// Not in the console yet.
    pub changed: bool,
}

impl Slots {
    pub fn new(text: &Font) -> Slots {
        let mut glyphs = text.glyphs.clone();
        glyphs.resize(TEXT, vec![0; text.w.div_ceil(8) * text.h]);
        Slots { seen: HashMap::new(), glyphs, changed: true }
    }

    pub fn clear(&mut self) {
        self.seen.clear();
        self.glyphs.truncate(TEXT);
    }

    /// Characters showing these shapes, None if there's no room for all.
    pub fn place(&mut self, shapes: &[&Vec<u8>]) -> Option<Vec<char>> {
        let mut new: Vec<&Vec<u8>> = shapes.iter().copied().filter(|s| !self.seen.contains_key(*s) && s.iter().any(|b| *b != 0)).collect();
        new.sort();
        new.dedup();
        if self.glyphs.len() + new.len() > ALL {
            return None;
        }
        for s in new {
            self.seen.insert(s.clone(), self.glyphs.len());
            self.glyphs.push(s.clone());
            self.changed = true;
        }
        Some(shapes.iter().map(|s| self.seen.get(*s).map_or(' ', |i| char::from_u32(DIRECT + *i as u32).unwrap())).collect())
    }
}

// ---------------------------------------------------------------- the kernel

#[repr(C)]
struct FontOp {
    op: u32,
    flags: u32,
    width: u32,
    height: u32,
    count: u32,
    data: *mut u8,
}

#[repr(C)]
struct MapDesc {
    count: u16,
    entries: *mut (u16, u16),
}

const KDFONTOP: libc::c_ulong = 0x4B72;
const GIO_UNIMAP: libc::c_ulong = 0x4B66;
const PIO_UNIMAP: libc::c_ulong = 0x4B67;
const PIO_UNIMAPCLR: libc::c_ulong = 0x4B68;

/// The modifiers held in the Linux console, which sends Insert and Delete
/// the same with them as without. Nothing in a terminal emulator.
pub fn held() -> KeyModifiers {
    const TIOCLINUX: libc::c_ulong = 0x541C;
    // (6: which modifiers are down, written over the question.)
    let mut b = 6u8;
    // SAFETY: the kernel reads and writes this one byte.
    if unsafe { libc::ioctl(1, TIOCLINUX as _, &mut b) } != 0 {
        return KeyModifiers::NONE;
    }
    [(1, KeyModifiers::SHIFT), (4, KeyModifiers::CONTROL), (8, KeyModifiers::ALT)].into_iter().filter(|(bit, _)| b & bit != 0).map(|(_, m)| m).collect()
}

/// The console this runs on, with the font it had.
pub struct Console {
    fd: i32,
    pub old: Font,
    /// The kernel takes characters over 32 rows high (newer ones do); in
    /// its buffers each then has as many rows as the call says.
    tall: bool,
    dirty: bool,
}

impl Console {
    /// None when this isn't a text console (or its font can't be changed).
    pub fn open() -> Option<Console> {
        let fd = 1;
        [true, false].into_iter().find_map(|tall| {
            let mut data = vec![0u8; ALL * 128 * 8];
            let mut op = FontOp { op: if tall { 5 } else { 1 }, flags: 0, width: 64, height: if tall { 128 } else { 32 }, count: ALL as u32, data: data.as_mut_ptr() };
            // SAFETY: `op` is the kernel's console_font_op, its buffer large
            // enough for the biggest font asked for.
            if unsafe { libc::ioctl(fd, KDFONTOP as _, &mut op) } != 0 {
                return None;
            }
            let (w, h) = (op.width as usize, op.height as usize);
            // (Rows are as many as asked for, not as the font has.)
            let (stride, pitch) = (w.div_ceil(8), if tall { 128 } else { 32 });
            let glyphs = (0..op.count as usize).map(|i| data[i * stride * pitch..][..stride * h].to_vec()).collect();
            let mut map = vec![(0u16, 0u16); u16::MAX as usize];
            let mut desc = MapDesc { count: u16::MAX, entries: map.as_mut_ptr() };
            // SAFETY: as many entries as the count says.
            if unsafe { libc::ioctl(fd, GIO_UNIMAP as _, &mut desc) } != 0 {
                return None;
            }
            map.truncate(desc.count as usize);
            Some(Console { fd, old: Font { w, h, glyphs, map }, tall, dirty: false })
        })
    }

    fn set(&self, w: usize, h: usize, glyphs: &[Vec<u8>], map: Option<&[(u16, u16)]>) -> std::io::Result<()> {
        let (stride, pitch) = (w.div_ceil(8), if self.tall { h } else { 32 });
        let mut data = vec![0u8; glyphs.len() * stride * pitch];
        for (i, g) in glyphs.iter().enumerate() {
            data[i * stride * pitch..][..g.len()].copy_from_slice(g);
        }
        let mut op = FontOp { op: if self.tall { 4 } else { 0 }, flags: 0, width: w as u32, height: h as u32, count: glyphs.len() as u32, data: data.as_mut_ptr() };
        // SAFETY: the buffer holds `count` characters of this size.
        if unsafe { libc::ioctl(self.fd, KDFONTOP as _, &mut op) } != 0 {
            return Err(std::io::Error::last_os_error());
        }
        if let Some(map) = map {
            let mut map = map.to_vec();
            let mut hint = [0u16; 3];
            let mut desc = MapDesc { count: map.len() as u16, entries: map.as_mut_ptr() };
            // SAFETY: plain structures the kernel only reads.
            if unsafe { libc::ioctl(self.fd, PIO_UNIMAPCLR as _, &mut hint) != 0 || libc::ioctl(self.fd, PIO_UNIMAP as _, &mut desc) != 0 } {
                return Err(std::io::Error::last_os_error());
            }
        }
        Ok(())
    }

    /// The text and the tiles into the console (its map the first time).
    pub fn show(&mut self, text: &Font, slots: &mut Slots) -> std::io::Result<()> {
        let mut glyphs = slots.glyphs.clone();
        glyphs.resize(ALL, vec![0; text.w.div_ceil(8) * text.h]);
        let first = !self.dirty;
        self.dirty = true;
        self.set(text.w, text.h, &glyphs, first.then_some(&text.map))?;
        slots.changed = false;
        Ok(())
    }

    /// Everything as it was.
    pub fn restore(&mut self) {
        if std::mem::take(&mut self.dirty) {
            let _ = self.set(self.old.w, self.old.h, &self.old.glyphs, Some(&self.old.map));
            let mut out = std::io::stdout();
            let _ = out.write_all(b"\x1b]R");
            let _ = out.flush();
        }
    }
}

impl Drop for Console {
    fn drop(&mut self) {
        self.restore();
    }
}

/// The system's fonts of this size with Cyrillic in them. The Lat…Cyr… ones
/// first: Cyr_a and UniCyr have ± drawn for ё.
pub fn system_fonts(w: usize, h: usize) -> Vec<Font> {
    let name = |p: &Path| p.file_name().map(|n| n.to_string_lossy().to_lowercase()).unwrap_or_default();
    let mut files: Vec<_> = ["/usr/share/kbd/consolefonts", "/usr/share/consolefonts", "/usr/lib/kbd/consolefonts"]
        .iter()
        .filter_map(|d| std::fs::read_dir(d).ok())
        .flat_map(|d| d.flatten())
        .map(|e| e.path())
        .filter(|p| name(p).contains("cyr"))
        .collect();
    files.sort_by_key(|p| (!name(p).starts_with("lat"), name(p)));
    files.iter().filter_map(|p| Font::read(p)).filter(|f| (f.w, f.h) == (w, h) && f.glyph('Ж').is_some()).take(2).collect()
}
