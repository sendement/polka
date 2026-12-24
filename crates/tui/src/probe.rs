//! What the terminal can show: asked of itself, before anything is drawn.

use std::io::Write;
use std::time::{Duration, Instant};

use crate::icons::Mode;

pub struct Term {
    pub mode: Mode,
    pub cell: (u16, u16),
    pub back: [u8; 3],
}

/// A cell in pixels, as the window says (many leave it at 0).
pub fn cell() -> Option<(u16, u16)> {
    let w = ratatui::crossterm::terminal::window_size().ok()?;
    (w.width > 0 && w.height > 0 && w.columns > 0 && w.rows > 0).then(|| (w.width / w.columns, w.height / w.rows))
}

/// Ask, and wait for the answers a little (raw mode is on already).
pub fn ask() -> Term {
    // kitty's pictures, its name, the cell, the background; what every
    // terminal answers comes last, so the wait is over with it.
    let _ = std::io::stdout().write_all(b"\x1b_Gi=31,s=1,v=1,a=q,t=d,f=24;AAAA\x1b\\\x1b[>q\x1b[16t\x1b]11;?\x1b\\\x1b[c");
    let _ = std::io::stdout().flush();
    let mut got = Vec::new();
    let end = Instant::now() + Duration::from_millis(700);
    while !done(&got) {
        let left = end.saturating_duration_since(Instant::now()).as_millis() as i32;
        let mut p = libc::pollfd { fd: 0, events: libc::POLLIN, revents: 0 };
        // SAFETY: one descriptor, and a buffer of the size given.
        let n = unsafe {
            if left == 0 || libc::poll(&mut p, 1, left) <= 0 {
                break;
            }
            let mut b = [0u8; 1024];
            let n = libc::read(0, b.as_mut_ptr().cast(), b.len());
            if n > 0 {
                got.extend_from_slice(&b[..n as usize]);
            }
            n
        };
        if n <= 0 {
            break;
        }
    }
    let env = |k: &str| std::env::var(k).unwrap_or_default();
    let mut t = read(&String::from_utf8_lossy(&got), &env("COLORTERM"), !env("TMUX").is_empty());
    if let Some(c) = cell() {
        t.cell = c;
    }
    t
}

/// `ESC [ ? … c` has come.
fn done(got: &[u8]) -> bool {
    attributes(&String::from_utf8_lossy(got)).is_some()
}

fn attributes(s: &str) -> Option<&str> {
    s.split("\x1b[?").skip(1).find_map(|p| p.split_once('c').map(|x| x.0).filter(|x| x.bytes().all(|b| b.is_ascii_digit() || b == b';')))
}

/// The answers understood.
pub fn read(s: &str, colorterm: &str, tmux: bool) -> Term {
    let truecolor = ["truecolor", "24bit"].contains(&colorterm);
    let name = s.split("\x1bP>|").nth(1).and_then(|p| p.split('\x1b').next()).unwrap_or("").to_lowercase();
    // Others have kitty's pictures too, but not placed by characters.
    let kitty = s.contains("_Gi=31;OK") && ["kitty", "ghostty"].iter().any(|n| name.starts_with(n));
    let sixel = attributes(s).is_some_and(|a| a.split(';').skip(1).any(|x| x == "4"));
    let mode = match () {
        _ if tmux => Mode::Mosaic { truecolor },
        _ if kitty => Mode::Kitty,
        _ if sixel => Mode::Sixel,
        _ => Mode::Mosaic { truecolor },
    };
    let cell = s.split("\x1b[6;").nth(1).and_then(|p| {
        let (h, w) = p.split_once('t')?.0.split_once(';')?;
        Some((w.parse().ok()?, h.parse().ok()?))
    });
    // rgb:1e1e/1e1e/2e2e
    let back = s.split("]11;rgb:").nth(1).and_then(|p| {
        let v: Vec<u8> = p.split(['/', '\x1b', '\x07']).take(3).filter_map(|x| u8::from_str_radix(x.get(..2)?, 16).ok()).collect();
        v.try_into().ok()
    });
    Term { mode, cell: cell.unwrap_or((8, 16)), back: back.unwrap_or([0; 3]) }
}
