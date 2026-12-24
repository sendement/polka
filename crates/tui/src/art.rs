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

/// An SVG drawn with its longer side at `side`, and the size it says.
pub fn svg(path: &Path, side: u32) -> Result<(image::RgbaImage, [usize; 2]), String> {
    use resvg::{tiny_skia, usvg};
    let data = std::fs::read(path).map_err(|e| e.to_string())?;
    // The system's fonts are looked through once: it takes a while.
    static FONTS: std::sync::OnceLock<std::sync::Arc<usvg::fontdb::Database>> = std::sync::OnceLock::new();
    let fontdb = FONTS.get_or_init(|| {
        let mut db = usvg::fontdb::Database::new();
        db.load_system_fonts();
        std::sync::Arc::new(db)
    });
    let o = usvg::Options { resources_dir: path.parent().map(Path::to_path_buf), fontdb: fontdb.clone(), ..Default::default() };
    let tree = usvg::Tree::from_data(&data, &o).map_err(|e| e.to_string())?;
    let (w, h) = (tree.size().width(), tree.size().height());
    let k = side as f32 / w.max(h);
    let mut map = tiny_skia::Pixmap::new(((w * k).round() as u32).max(1), ((h * k).round() as u32).max(1)).ok_or("empty")?;
    resvg::render(&tree, tiny_skia::Transform::from_scale(k, k), &mut map.as_mut());
    let px = map.pixels().iter().map(|p| p.demultiply()).flat_map(|c| [c.red(), c.green(), c.blue(), c.alpha()]).collect();
    let img = image::RgbaImage::from_raw(map.width(), map.height(), px).ok_or("empty")?;
    Ok((img, [w.round() as usize, h.round() as usize]))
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
    let mut z = flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::fast());
    let _ = std::io::Write::write_all(&mut z, &raw);
    let b64 = base64::engine::general_purpose::STANDARD.encode(z.finish().unwrap_or_default());
    let mut out = Vec::with_capacity(b64.len() + 256);
    let n = b64.len().div_ceil(4096);
    for (i, chunk) in b64.as_bytes().chunks(4096).enumerate() {
        let more = u8::from(i + 1 < n);
        let head = if i == 0 { format!("\x1b_Ga=T,U=1,q=2,f=32,o=z,i={id},s={},v={},c={cols},r={rows},m={more};", p.w, p.h) } else { format!("\x1b_Gq=2,m={more};") };
        out.extend_from_slice(head.as_bytes());
        out.extend_from_slice(chunk);
        out.extend_from_slice(b"\x1b\\");
    }
    out
}

/// Row and column marks of kitty's placeholders: the combining characters
/// its protocol numbers 0, 1, 2…
#[rustfmt::skip]
const MARKS: [u32; 297] = [
    0x305, 0x30D, 0x30E, 0x310, 0x312, 0x33D, 0x33E, 0x33F, 0x346, 0x34A, 0x34B, 0x34C, 0x350, 0x351, 0x352, 0x357, 0x35B, 0x363, 0x364, 0x365, 0x366, 0x367, 0x368, 0x369,
    0x36A, 0x36B, 0x36C, 0x36D, 0x36E, 0x36F, 0x483, 0x484, 0x485, 0x486, 0x487, 0x592, 0x593, 0x594, 0x595, 0x597, 0x598, 0x599, 0x59C, 0x59D, 0x59E, 0x59F, 0x5A0, 0x5A1,
    0x5A8, 0x5A9, 0x5AB, 0x5AC, 0x5AF, 0x5C4, 0x610, 0x611, 0x612, 0x613, 0x614, 0x615, 0x616, 0x617, 0x657, 0x658, 0x659, 0x65A, 0x65B, 0x65D, 0x65E, 0x6D6, 0x6D7, 0x6D8,
    0x6D9, 0x6DA, 0x6DB, 0x6DC, 0x6DF, 0x6E0, 0x6E1, 0x6E2, 0x6E4, 0x6E7, 0x6E8, 0x6EB, 0x6EC, 0x730, 0x732, 0x733, 0x735, 0x736, 0x73A, 0x73D, 0x73F, 0x740, 0x741, 0x743,
    0x745, 0x747, 0x749, 0x74A, 0x7EB, 0x7EC, 0x7ED, 0x7EE, 0x7EF, 0x7F0, 0x7F1, 0x7F3, 0x816, 0x817, 0x818, 0x819, 0x81B, 0x81C, 0x81D, 0x81E, 0x81F, 0x820, 0x821, 0x822,
    0x823, 0x825, 0x826, 0x827, 0x829, 0x82A, 0x82B, 0x82C, 0x82D, 0x951, 0x953, 0x954, 0xF82, 0xF83, 0xF86, 0xF87, 0x135D, 0x135E, 0x135F, 0x17DD, 0x193A, 0x1A17, 0x1A75, 0x1A76,
    0x1A77, 0x1A78, 0x1A79, 0x1A7A, 0x1A7B, 0x1A7C, 0x1B6B, 0x1B6D, 0x1B6E, 0x1B6F, 0x1B70, 0x1B71, 0x1B72, 0x1B73, 0x1CD0, 0x1CD1, 0x1CD2, 0x1CDA, 0x1CDB, 0x1CE0, 0x1DC0, 0x1DC1, 0x1DC3, 0x1DC4,
    0x1DC5, 0x1DC6, 0x1DC7, 0x1DC8, 0x1DC9, 0x1DCB, 0x1DCC, 0x1DD1, 0x1DD2, 0x1DD3, 0x1DD4, 0x1DD5, 0x1DD6, 0x1DD7, 0x1DD8, 0x1DD9, 0x1DDA, 0x1DDB, 0x1DDC, 0x1DDD, 0x1DDE, 0x1DDF, 0x1DE0, 0x1DE1,
    0x1DE2, 0x1DE3, 0x1DE4, 0x1DE5, 0x1DE6, 0x1DFE, 0x20D0, 0x20D1, 0x20D4, 0x20D5, 0x20D6, 0x20D7, 0x20DB, 0x20DC, 0x20E1, 0x20E7, 0x20E9, 0x20F0, 0x2CEF, 0x2CF0, 0x2CF1, 0x2DE0, 0x2DE1, 0x2DE2,
    0x2DE3, 0x2DE4, 0x2DE5, 0x2DE6, 0x2DE7, 0x2DE8, 0x2DE9, 0x2DEA, 0x2DEB, 0x2DEC, 0x2DED, 0x2DEE, 0x2DEF, 0x2DF0, 0x2DF1, 0x2DF2, 0x2DF3, 0x2DF4, 0x2DF5, 0x2DF6, 0x2DF7, 0x2DF8, 0x2DF9, 0x2DFA,
    0x2DFB, 0x2DFC, 0x2DFD, 0x2DFE, 0x2DFF, 0xA66F, 0xA67C, 0xA67D, 0xA6F0, 0xA6F1, 0xA8E0, 0xA8E1, 0xA8E2, 0xA8E3, 0xA8E4, 0xA8E5, 0xA8E6, 0xA8E7, 0xA8E8, 0xA8E9, 0xA8EA, 0xA8EB, 0xA8EC, 0xA8ED,
    0xA8EE, 0xA8EF, 0xA8F0, 0xA8F1, 0xAAB0, 0xAAB2, 0xAAB3, 0xAAB7, 0xAAB8, 0xAABE, 0xAABF, 0xAAC1, 0xFE20, 0xFE21, 0xFE22, 0xFE23, 0xFE24, 0xFE25, 0xFE26, 0x10A0F, 0x10A38, 0x1D185, 0x1D186, 0x1D187,
    0x1D188, 0x1D189, 0x1D1AA, 0x1D1AB, 0x1D1AC, 0x1D1AD, 0x1D242, 0x1D243, 0x1D244,
];

/// The character standing for one cell of a kitty picture.
pub fn kitty_cell(row: u16, col: u16) -> String {
    let m = |i: u16| char::from_u32(MARKS[(i as usize).min(MARKS.len() - 1)]).unwrap();
    ['\u{10EEEE}', m(row), m(col)].iter().collect()
}

/// At most 255 colours for these pixels, and which one each has.
fn few_colours(px: &[Option<[u8; 3]>], w: usize) -> (Vec<[u8; 3]>, Vec<Option<usize>>) {
    use std::collections::BTreeMap;
    // A drawing has few enough as it is, or nearly.
    for bits in [8, 7, 6] {
        let cut = |c: [u8; 3]| c.map(|v| v >> (8 - bits));
        let mut own = BTreeMap::new();
        for c in px.iter().flatten() {
            own.insert(cut(*c), 0);
            if own.len() > 255 {
                break;
            }
        }
        if own.len() <= 255 {
            own.values_mut().enumerate().for_each(|(i, n)| *n = i);
            let top = (1u32 << bits) - 1;
            let pal = own.keys().map(|c| c.map(|v| ((v as u32 * 255 + top / 2) / top) as u8)).collect();
            return (pal, px.iter().map(|c| c.map(|c| own[&cut(c)])).collect());
        }
    }
    // A photo: the best 255, and what each pixel is off by goes to its
    // neighbours.
    let flat: Vec<u8> = px.iter().flatten().flat_map(|c| [c[0], c[1], c[2], 255]).collect();
    let net = color_quant::NeuQuant::new(10, 255, &flat);
    let pal: Vec<[u8; 3]> = net.color_map_rgb().as_chunks::<3>().0.to_vec();
    let mut index = vec![None; px.len()];
    let (mut now, mut next) = (vec![[0.0f32; 3]; w + 2], vec![[0.0f32; 3]; w + 2]);
    for (i, c) in px.iter().enumerate() {
        let x = i % w;
        if x == 0 && i > 0 {
            std::mem::swap(&mut now, &mut next);
            next.fill([0.0; 3]);
        }
        let Some(c) = c else { continue };
        let want: [f32; 3] = std::array::from_fn(|k| (c[k] as f32 + now[x + 1][k]).clamp(0.0, 255.0));
        let n = net.index_of(&[want[0] as u8, want[1] as u8, want[2] as u8, 255]).min(pal.len() - 1);
        index[i] = Some(n);
        for k in 0..3 {
            let e = want[k] - pal[n][k] as f32;
            now[x + 2][k] += e * 7.0 / 16.0;
            next[x][k] += e * 3.0 / 16.0;
            next[x + 1][k] += e * 5.0 / 16.0;
            next[x + 2][k] += e / 16.0;
        }
    }
    (pal, index)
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
    let (colors, index) = few_colours(&mixed, p.w);
    let mut out = Vec::new();
    let _ = write!(out, "\x1bP0;1;0q\"1;1;{};{}", p.w, p.h);
    for (i, c) in colors.iter().enumerate() {
        let v = c.map(|v| (v as u32 * 100 + 127) / 255);
        let _ = write!(out, "#{i};2;{};{};{}", v[0], v[1], v[2]);
    }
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
                // (Nothing more in this colour.)
                if line[x] == 0 && x + run == line.len() {
                    break;
                }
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

/// A cell of a big picture in the console: which of its 2×4 parts are in
/// `fg` (bit y * 2 + x), the rest in `bg`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Oct {
    pub parts: u8,
    pub fg: u8,
    pub bg: u8,
}

/// The character with these parts filled. All 256 fit into the font, so any
/// picture can be shown with them (its own tiles would be too many).
pub fn oct_shape(parts: u8, w: usize, h: usize) -> Vec<u8> {
    let stride = w.div_ceil(8);
    let mut out = vec![0u8; stride * h];
    for y in 0..h {
        for x in 0..w {
            if parts >> (y * 4 / h * 2 + x * 2 / w) & 1 == 1 {
                out[y * stride + x / 8] |= 0x80 >> (x % 8);
            }
        }
    }
    out
}

/// The picture (2×4 pixels a cell) in the palette's colours: the best two in
/// each cell, what they are off by going to the pixels after them.
pub fn octants(p: &Pic, pal: &Palette) -> Vec<Vec<Oct>> {
    let pal = pal.map(|c| c.map(|v| v as f32));
    let own: Vec<[f32; 3]> = p.px.iter().map(|c| [0, 1, 2].map(|k| c[k] as f32 * c[3] as f32 / 255.0)).collect();
    let mut want = own.clone();
    let mut done = vec![false; want.len()];
    let mut out = Vec::new();
    for cy in 0..p.h / 4 {
        let mut row = Vec::new();
        for cx in 0..p.w / 2 {
            let at: [usize; 8] = std::array::from_fn(|i| (cy * 4 + i / 2) * p.w + cx * 2 + i % 2);
            let d: [[f32; 16]; 8] = std::array::from_fn(|i| std::array::from_fn(|k| dist(want[at[i]], pal[k])));
            let (mut best, mut least) = ((0, 0), f32::MAX);
            for bg in 0..8 {
                for fg in bg..16 {
                    let e: f32 = d.iter().map(|v| v[bg].min(v[fg])).sum();
                    if e < least {
                        (best, least) = ((bg, fg), e);
                    }
                }
            }
            let (bg, fg) = best;
            let mut parts = 0;
            for (i, &a) in at.iter().enumerate() {
                let c = want[a];
                let on = dist(c, pal[fg]) < dist(c, pal[bg]);
                if on {
                    parts |= 1 << i;
                }
                done[a] = true;
                let got = pal[if on { fg } else { bg }];
                let (x, y) = (a % p.w, a / p.w);
                // Never far from the pixel's own colour: where the palette
                // has nothing near, it would pile up into a wrong one.
                for (dx, dy, k) in [(1, 0, 7.0), (-1, 1, 3.0), (0, 1, 5.0), (1, 1, 1.0)] {
                    let (nx, ny) = (x as isize + dx, y + dy);
                    if nx < 0 || nx as usize >= p.w || ny >= p.h {
                        continue;
                    }
                    let n = ny * p.w + nx as usize;
                    if !done[n] {
                        (0..3).for_each(|j| want[n][j] = (want[n][j] + (c[j] - got[j]) * k / 16.0).clamp(own[n][j] - 40.0, own[n][j] + 40.0));
                    }
                }
            }
            row.push(Oct { parts, fg: fg as u8, bg: bg as u8 });
        }
        out.push(row);
    }
    out
}
