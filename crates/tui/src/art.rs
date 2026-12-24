//! Pictures for the terminal: an icon drawn into pixels, and the pixels
//! turned into characters (a mosaic), kitty's or Sixel escapes, or tiles for
//! the console's own font. Nothing here talks to the terminal.

use std::path::Path;

/// Straight (not premultiplied) RGBA.
#[derive(Clone)]
pub struct Pic {
    pub w: usize,
    pub h: usize,
    pub px: Vec<[u8; 4]>,
}

impl Pic {
    /// The picture in a file (SVG or bitmap), fitted into `w`×`h` and
    /// centred there. `stretch` is how much wider than tall a pixel is
    /// shown (cells aren't always 1:2).
    pub fn load(path: &Path, w: usize, h: usize, stretch: f32) -> Option<Pic> {
        use resvg::{tiny_skia, usvg};
        let data = std::fs::read(path).ok()?;
        let svg = path.extension().is_some_and(|x| x.eq_ignore_ascii_case("svg"));
        let mut map = tiny_skia::Pixmap::new(w as u32, h as u32)?;
        let place = |sw: f32, sh: f32| {
            // Sizes as seen: a pixel is `stretch` wide.
            let k = (w as f32 * stretch / sw).min(h as f32 / sh);
            let (kx, ky) = (k / stretch, k);
            tiny_skia::Transform::from_row(kx, 0.0, 0.0, ky, (w as f32 - sw * kx) / 2.0, (h as f32 - sh * ky) / 2.0)
        };
        if svg {
            let tree = usvg::Tree::from_data(&data, &usvg::Options::default()).ok()?;
            let size = tree.size();
            resvg::render(&tree, place(size.width(), size.height()), &mut map.as_mut());
        } else {
            let img = image::load_from_memory(&data).ok()?;
            // Shrunk well first: the painter's own filter only looks at
            // neighbours.
            let img = if img.width() as usize > w * 2 || img.height() as usize > h * 2 { img.thumbnail(w as u32 * 2, h as u32 * 2) } else { img };
            let img = img.to_rgba8();
            let mut src = tiny_skia::Pixmap::new(img.width(), img.height())?;
            for (d, s) in src.pixels_mut().iter_mut().zip(img.pixels()) {
                *d = tiny_skia::ColorU8::from_rgba(s[0], s[1], s[2], s[3]).premultiply();
            }
            let paint = tiny_skia::PixmapPaint { quality: tiny_skia::FilterQuality::Bilinear, ..Default::default() };
            map.draw_pixmap(0, 0, src.as_ref(), &paint, place(img.width() as f32, img.height() as f32), None);
        }
        let px = map
            .pixels()
            .iter()
            .map(|p| {
                let c = p.demultiply();
                [c.red(), c.green(), c.blue(), c.alpha()]
            })
            .collect();
        Some(Pic { w, h, px })
    }
}

fn dist(a: [f32; 3], b: [f32; 3]) -> f32 {
    // Green counts most for the eye, blue least.
    let d = [a[0] - b[0], a[1] - b[1], a[2] - b[2]];
    2.0 * d[0] * d[0] + 4.0 * d[1] * d[1] + 3.0 * d[2] * d[2]
}

// ---------------------------------------------------------------- mosaic

/// Pixels a character stands for in the mosaic.
pub const CW: usize = 8;
pub const CH: usize = 16;

/// A character of the mosaic; no colour = the terminal's background.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct MCell {
    pub ch: char,
    pub fg: Option<[u8; 3]>,
    pub bg: Option<[u8; 3]>,
}

/// Block characters any terminal font has, with the pixels each fills
/// (bit y * CW + x).
fn blocks() -> &'static [(char, u128)] {
    static B: std::sync::OnceLock<Vec<(char, u128)>> = std::sync::OnceLock::new();
    B.get_or_init(|| {
        let mask = |f: &dyn Fn(usize, usize) -> bool| (0..CW * CH).filter(|i| f(i % CW, i / CW)).fold(0u128, |m, i| m | 1 << i);
        let mut v = vec![('█', u128::MAX), ('▀', mask(&|_, y| y < 8)), ('▐', mask(&|x, _| x >= 4))];
        for (n, c) in "▁▂▃▄▅▆▇".chars().enumerate() {
            v.push((c, mask(&|_, y| y >= CH - 2 * (n + 1))));
        }
        for (n, c) in "▏▎▍▌▋▊▉".chars().enumerate() {
            v.push((c, mask(&|x, _| x <= n)));
        }
        // Quarters: upper left 1, upper right 2, lower left 4, lower right 8.
        for (c, q) in [('▘', 1), ('▝', 2), ('▖', 4), ('▗', 8), ('▚', 9), ('▞', 6), ('▛', 7), ('▜', 11), ('▙', 13), ('▟', 14)] {
            v.push((c, mask(&|x, y| q >> (usize::from(x >= 4) + 2 * usize::from(y >= 8)) & 1 == 1)));
        }
        v
    })
}

/// The picture (`cols`·CW × `rows`·CH pixels) in characters, row by row:
/// for each cell the block and the two colours closest to it.
pub fn mosaic(p: &Pic) -> Vec<Vec<MCell>> {
    (0..p.h / CH).map(|cy| (0..p.w / CW).map(|cx| mosaic_cell(p, cx * CW, cy * CH)).collect()).collect()
}

fn mosaic_cell(p: &Pic, x0: usize, y0: usize) -> MCell {
    // What a pixel costs shown on the wrong side of see-through.
    const HOLE: f32 = 9.0 * 110.0 * 110.0;
    let px: Vec<([f32; 3], f32)> = (0..CW * CH)
        .map(|i| {
            let c = p.px[(y0 + i / CW) * p.w + x0 + i % CW];
            ([c[0] as f32, c[1] as f32, c[2] as f32], c[3] as f32 / 255.0)
        })
        .collect();
    let empty = MCell { ch: ' ', fg: None, bg: None };
    if px.iter().all(|p| p.1 < 0.05) {
        return empty;
    }
    // One side's colour (None: mostly see-through) and its error.
    let side = |mask: u128| {
        let (mut sum, mut a, mut n) = ([0.0f32; 3], 0.0f32, 0.0f32);
        for (i, (c, al)) in px.iter().enumerate() {
            if mask >> i & 1 == 1 {
                (0..3).for_each(|k| sum[k] += c[k] * al);
                a += al;
                n += 1.0;
            }
        }
        if n == 0.0 {
            return (None, 0.0);
        }
        let solid = a / n >= 0.5;
        let mean = if a > 0.0 { sum.map(|s| s / a) } else { [0.0; 3] };
        let err = px.iter().enumerate().filter(|(i, _)| mask >> i & 1 == 1).map(|(_, (c, al))| if solid { al * dist(*c, mean) + (1.0 - al) * HOLE } else { al * HOLE }).sum();
        (solid.then(|| mean.map(|v| v.round() as u8)), err)
    };
    let (mut best, mut least) = (empty, side(u128::MAX).1);
    if side(u128::MAX).0.is_some() {
        least = f32::MAX;
    }
    for &(ch, mask) in blocks() {
        let (fg, ef) = side(mask);
        // (A character can't be see-through on a filled ground.)
        if fg.is_none() {
            continue;
        }
        let (bg, eb) = side(!mask);
        if ef + eb < least {
            least = ef + eb;
            best = MCell { ch, fg, bg };
        }
    }
    best
}

/// The nearest of the 256 standard colours (the cube and the greys).
pub fn to_256(c: [u8; 3]) -> u8 {
    const STEP: [u8; 6] = [0, 95, 135, 175, 215, 255];
    let near = |v: u8| (0..6).min_by_key(|&i| STEP[i].abs_diff(v)).unwrap();
    let q = c.map(near);
    let cube = q.map(|i| STEP[i]);
    let avg = (c[0] as u32 + c[1] as u32 + c[2] as u32) / 3;
    let g = ((avg.saturating_sub(3)) / 10).min(23) as u8;
    let grey = [8 + 10 * g; 3];
    let f = |v: [u8; 3]| v.map(|x| x as f32);
    if dist(f(grey), f(c)) < dist(f(cube), f(c)) { 232 + g } else { (16 + 36 * q[0] + 6 * q[1] + q[2]) as u8 }
}

// ---------------------------------------------------------------- escapes

/// kitty: the picture sent as number `id`, shown wherever its placeholder
/// characters stand, over `cols`×`rows` cells.
pub fn kitty_send(p: &Pic, id: u32, cols: u16, rows: u16) -> Vec<u8> {
    use base64::Engine;
    let raw: Vec<u8> = p.px.iter().flatten().copied().collect();
    let b64 = base64::engine::general_purpose::STANDARD.encode(raw);
    let mut out = Vec::with_capacity(b64.len() + 256);
    let n = b64.len().div_ceil(4096);
    for (i, chunk) in b64.as_bytes().chunks(4096).enumerate() {
        let more = u8::from(i + 1 < n);
        let head = if i == 0 { format!("\x1b_Ga=T,U=1,q=2,f=32,i={id},s={},v={},c={cols},r={rows},m={more};", p.w, p.h) } else { format!("\x1b_Gq=2,m={more};") };
        out.extend_from_slice(head.as_bytes());
        out.extend_from_slice(chunk);
        out.extend_from_slice(b"\x1b\\");
    }
    out
}

/// Row and column marks of kitty's placeholders (the first of its table).
const MARKS: [char; 24] = [
    '\u{305}', '\u{30D}', '\u{30E}', '\u{310}', '\u{312}', '\u{33D}', '\u{33E}', '\u{33F}', '\u{346}', '\u{34A}', '\u{34B}', '\u{34C}', '\u{350}', '\u{351}', '\u{352}', '\u{357}', '\u{35B}', '\u{363}', '\u{364}',
    '\u{365}', '\u{366}', '\u{367}', '\u{368}', '\u{369}',
];

/// The character standing for one cell of a kitty picture.
pub fn kitty_cell(row: u16, col: u16) -> String {
    let m = |i: u16| MARKS[(i as usize).min(MARKS.len() - 1)];
    ['\u{10EEEE}', m(row), m(col)].iter().collect()
}

/// The picture as Sixel; see-through pixels are left alone. `back` is the
/// colour half see-through ones are mixed with.
pub fn sixel(p: &Pic, back: [u8; 3]) -> Vec<u8> {
    use std::collections::BTreeMap;
    use std::io::Write;
    let mixed: Vec<Option<[u8; 3]>> = p
        .px
        .iter()
        .map(|c| {
            let a = c[3] as u32;
            (a >= 64).then(|| [0, 1, 2].map(|k| ((c[k] as u32 * a + back[k] as u32 * (255 - a)) / 255) as u8))
        })
        .collect();
    // At most 255 colours: fewer bits of each till they fit.
    let cut = |c: [u8; 3], bits: u32| c.map(|v| v >> (8 - bits));
    let of = |bits: u32| mixed.iter().flatten().map(|c| (cut(*c, bits), 0usize)).collect::<BTreeMap<_, _>>();
    // (Two bits are 64 colours: it ends.)
    let (mut colors, bits) = (2..=8).rev().map(|b| (of(b), b)).find(|(c, _)| c.len() <= 255).unwrap();
    let mut out = Vec::new();
    let _ = write!(out, "\x1bP0;1;0q\"1;1;{};{}", p.w, p.h);
    for (i, (c, n)) in colors.iter_mut().enumerate() {
        *n = i;
        let top = (1u32 << bits) - 1;
        let v = c.map(|v| (v as u32 * 100 + top / 2) / top);
        let _ = write!(out, "#{i};2;{};{};{}", v[0], v[1], v[2]);
    }
    let index: Vec<Option<usize>> = mixed.iter().map(|c| c.map(|c| colors[&cut(c, bits)])).collect();
    for band in 0..p.h.div_ceil(6) {
        let mut lines: BTreeMap<usize, Vec<u8>> = BTreeMap::new();
        for dy in 0..6 {
            let y = band * 6 + dy;
            if y >= p.h {
                break;
            }
            for x in 0..p.w {
                if let Some(n) = index[y * p.w + x] {
                    lines.entry(n).or_insert_with(|| vec![0; p.w])[x] |= 1 << dy;
                }
            }
        }
        for (n, line) in lines {
            let _ = write!(out, "#{n}");
            let mut x = 0;
            while x < line.len() {
                let run = line[x..].iter().take_while(|v| **v == line[x]).count();
                let c = (63 + line[x]) as char;
                let _ = if run > 3 { write!(out, "!{run}{c}") } else { write!(out, "{}", c.to_string().repeat(run)) };
                x += run;
            }
            out.push(b'$');
        }
        out.push(b'-');
    }
    out.extend_from_slice(b"\x1b\\");
    out
}

// ---------------------------------------------------------------- the console

pub type Palette = [[u8; 3]; 16];

/// The console's 16 colours: those the interface needs stay where they are
/// expected, the rest are picked from the icons. Only the first eight can be
/// a background, so the icons' commonest two (the folders') are 4 and 5.
pub fn palette_for(pics: &[(Pic, f32)]) -> Palette {
    let mut pal: Palette = [
        [0, 0, 0],
        [255, 85, 85],
        [80, 200, 120],
        [250, 200, 60],
        [70, 130, 220],
        [40, 80, 150],
        [60, 190, 210],
        [190, 190, 190],
        [100, 100, 100],
        [230, 120, 60],
        [120, 170, 240],
        [140, 90, 200],
        [200, 60, 90],
        [90, 150, 90],
        [225, 225, 225],
        [255, 255, 255],
    ];
    const FREE: [usize; 9] = [4, 5, 9, 10, 11, 12, 13, 14, 8];
    let mut px: Vec<([f32; 3], f32)> = Vec::new();
    for (p, weight) in pics {
        px.extend(p.px.iter().filter(|c| c[3] > 128).map(|c| ([c[0] as f32, c[1] as f32, c[2] as f32], *weight)));
    }
    if px.is_empty() {
        return pal;
    }
    let free = &FREE[..8];
    let f = |c: [u8; 3]| c.map(|v| v as f32);
    // Start from the colours farthest from those already there.
    let mut cur: Vec<[f32; 3]> = pal.iter().map(|c| f(*c)).collect();
    let mut have: Vec<usize> = (0..16).filter(|i| !free.contains(i)).collect();
    for &slot in free {
        let far = px.iter().map(|(c, w)| (c, w * have.iter().map(|&h| dist(*c, cur[h])).fold(f32::MAX, f32::min))).max_by(|a, b| a.1.total_cmp(&b.1)).unwrap();
        cur[slot] = *far.0;
        have.push(slot);
    }
    let mut count = [0.0f32; 16];
    for _ in 0..8 {
        let mut sum = [([0.0f32; 3], 0.0f32); 16];
        for (c, w) in &px {
            let i = (0..16).min_by(|&a, &b| dist(*c, cur[a]).total_cmp(&dist(*c, cur[b]))).unwrap();
            (0..3).for_each(|k| sum[i].0[k] += c[k] * w);
            sum[i].1 += w;
        }
        for &i in free {
            if sum[i].1 > 0.0 {
                cur[i] = sum[i].0.map(|v| v / sum[i].1);
            }
        }
        (0..16).for_each(|i| count[i] = sum[i].1);
    }
    let mut order = free.to_vec();
    order.sort_by(|a, b| count[*b].total_cmp(&count[*a]));
    for (slot, from) in free.iter().zip(order) {
        pal[*slot] = cur[from].map(|v| v.round() as u8);
    }
    pal
}

/// One character cell for the console: bits of the glyph (rows, each padded
/// to bytes, leftmost bit highest) and its colours.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct Tile {
    pub bits: Vec<u8>,
    pub fg: u8,
    pub bg: u8,
}

/// The picture cut into cells of `cw`×`ch` pixels, each in the best two of
/// the palette's colours (the background one of the first eight).
pub fn tiles(p: &Pic, cw: usize, ch: usize, pal: &Palette) -> Vec<Vec<Tile>> {
    let pal = pal.map(|c| c.map(|v| v as f32));
    (0..p.h / ch)
        .map(|cy| {
            (0..p.w / cw)
                .map(|cx| {
                    // Each pixel (on black) against each colour.
                    let d: Vec<[f32; 16]> = (0..cw * ch)
                        .map(|i| {
                            let c = p.px[(cy * ch + i / cw) * p.w + cx * cw + i % cw];
                            let a = c[3] as f32 / 255.0;
                            let c = [c[0] as f32 * a, c[1] as f32 * a, c[2] as f32 * a];
                            std::array::from_fn(|k| dist(c, pal[k]))
                        })
                        .collect();
                    let (mut best, mut least) = ((0, 0), f32::MAX);
                    for bg in 0..8 {
                        for fg in 0..16 {
                            // (Two of the first eight: one order is enough.)
                            if fg < bg {
                                continue;
                            }
                            let e: f32 = d.iter().map(|v| v[bg].min(v[fg])).sum();
                            if e < least {
                                (best, least) = ((bg, fg), e);
                            }
                        }
                    }
                    let (bg, fg) = best;
                    let stride = cw.div_ceil(8);
                    let mut bits = vec![0u8; stride * ch];
                    for (i, v) in d.iter().enumerate() {
                        if v[fg] < v[bg] {
                            bits[i / cw * stride + i % cw / 8] |= 0x80 >> (i % cw % 8);
                        }
                    }
                    Tile { bits, fg: fg as u8, bg: bg as u8 }
                })
                .collect()
        })
        .collect()
}
