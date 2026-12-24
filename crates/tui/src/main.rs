//! Polka in the terminal: the same file manager as the window, for a TTY
//! or any terminal emulator; keys, the mouse and the gamepad.

mod app;
mod art;
mod icons;
mod pane;
mod probe;
mod ui;
mod view;
mod vt;

#[cfg(test)]
mod tests;

use std::io::Write;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use crossbeam_channel::{Receiver, Sender, select, tick, unbounded};
use polka_core::vfs::Location;
use ratatui::crossterm::event::{self, DisableMouseCapture, EnableMouseCapture};
use ratatui::crossterm::execute;

use app::{App, Ev};
use icons::{Icons, Mode};

fn start_place(arg: Option<PathBuf>) -> Location {
    let dir = arg
        .and_then(|p| std::fs::canonicalize(p).ok())
        .or_else(|| std::env::current_dir().ok())
        .or_else(dirs::home_dir)
        .unwrap_or_else(|| PathBuf::from("/"));
    if dir.is_file() && polka_core::vfs::is_archive_name(&dir.to_string_lossy()) {
        return polka_core::vfs::archive_loc(dir);
    }
    Location::Local(dir)
}

/// The window's settings that matter here too: its language, icon theme and
/// the colour of folders.
fn window_settings() -> toml::Table {
    let file = dirs::config_dir().map(|d| d.join("polka/config.toml"));
    file.and_then(|f| std::fs::read_to_string(f).ok()).and_then(|t| t.parse().ok()).unwrap_or_default()
}

/// How things are shown, kept from one run to the next in tui.toml (the
/// window has its own).
#[derive(PartialEq)]
struct View {
    tiles: bool,
    icon_rows: u16,
    dual: bool,
    hidden: bool,
}

impl View {
    fn file() -> Option<PathBuf> {
        dirs::config_dir().map(|d| d.join("polka/tui.toml"))
    }

    fn load() -> View {
        let t: toml::Table = View::file().and_then(|f| std::fs::read_to_string(f).ok()).and_then(|t| t.parse().ok()).unwrap_or_default();
        let on = |k: &str| t.get(k).and_then(|v| v.as_bool()).unwrap_or(false);
        let rows = t.get("icon_rows").and_then(|v| v.as_integer()).unwrap_or(4).clamp(2, 10) as u16;
        View { tiles: on("tiles"), icon_rows: rows, dual: on("dual"), hidden: on("hidden") }
    }

    fn of(app: &App) -> View {
        View { tiles: app.tiles, icon_rows: app.icon_rows, dual: app.dual, hidden: app.hidden }
    }

    fn give(&self, app: &mut App) {
        (app.tiles, app.icon_rows, app.dual) = (self.tiles, self.icon_rows, self.dual);
        if self.hidden {
            app.run(app::Cmd::ToggleHidden);
        }
    }

    fn save(&self) {
        let Some(f) = View::file() else { return };
        let _ = f.parent().map(std::fs::create_dir_all);
        let text = format!("tiles = {}\nicon_rows = {}\ndual = {}\nhidden = {}\n", self.tiles, self.icon_rows, self.dual, self.hidden);
        if let Err(e) = std::fs::write(f, text) {
            polka_core::log::line(format!("tui.toml: {e}"));
        }
    }
}

const HELP: &str = "polka-tui [--icons=MODE] [FOLDER | ARCHIVE]

The Polka file manager in the terminal.

  --icons=auto      the best the terminal can show (the default)
  --icons=pictures  pictures (kitty's, or Sixel)
  --icons=mosaic    icons put together from block characters
  --icons=off       plain marks";

fn main() -> std::io::Result<()> {
    let mut icons = "auto".to_string();
    let mut place = None;
    for a in std::env::args_os().skip(1) {
        match a.to_str() {
            Some("-h" | "--help") => {
                println!("{HELP}");
                return Ok(());
            }
            Some(s) if s.starts_with("--icons=") => icons = s[8..].to_string(),
            _ => place = Some(PathBuf::from(a)),
        }
    }
    if !["auto", "pictures", "mosaic", "off"].contains(&icons.as_str()) {
        eprintln!("{HELP}");
        std::process::exit(2);
    }
    let set = window_settings();
    let text = |k: &str| set.get(k).and_then(|v| v.as_str()).map(str::to_string);
    polka_core::i18n::set(text("language").as_deref());
    let (tx, rx) = unbounded::<Ev>();
    let (wake_tx, wake_rx) = unbounded::<()>();
    // Told to stop (or the terminal is gone): leave as by `q`, the
    // console's font put back.
    stop_signals();
    let wake: Arc<dyn Fn() + Send + Sync> = Arc::new(move || {
        let _ = wake_tx.send(());
    });
    let mut app = App::new(start_place(place), wake.clone());
    let kept = View::load();
    kept.give(&mut app);

    app.desktop = ["WAYLAND_DISPLAY", "DISPLAY"].iter().any(|v| std::env::var_os(v).is_some_and(|v| !v.is_empty()));
    let mut term = ratatui::try_init()?;
    let console = if icons == "off" { None } else { vt::Console::open() };
    // (The console answers none of these questions.)
    let t = if icons == "off" || console.is_some() { probe::Term { mode: Mode::Off, cell: (8, 16), back: [0; 3] } } else { probe::ask() };
    let mode = match (icons.as_str(), t.mode) {
        ("mosaic", Mode::Kitty | Mode::Sixel) => Mode::Mosaic { truecolor: true },
        // The font isn't touched when a mosaic was asked for.
        ("mosaic", Mode::Off) => Mode::Mosaic { truecolor: false },
        ("pictures", Mode::Mosaic { .. }) => Mode::Kitty,
        (_, m) => m,
    };
    let start = if console.is_some() && mode == Mode::Off { Mode::Console } else { mode };
    app.icons = Icons::new(start, t.cell, t.back, text("icon_theme"), text("folder_color"), wake.clone());
    if let Some(c) = console.filter(|_| start == Mode::Console) {
        let old = c.old.clone();
        app.icons.use_console(Some(c), &old);
        // No letters for the language: better English than question marks.
        if app.icons.missing(polka_core::i18n::tr("New folder")) {
            polka_core::i18n::set(Some("en"));
        }
    }
    // From here on what's typed goes to the thread (the questions above
    // read their answers themselves).
    spawn_terminal_reader(tx.clone());
    {
        let (pad_tx, pad_rx) = unbounded();
        polka_core::input::spawn_gamepad(pad_tx, || {});
        std::thread::spawn(move || {
            for i in pad_rx {
                if tx.send(Ev::Pad(i)).is_err() {
                    break;
                }
            }
        });
    }
    let _ = execute!(std::io::stdout(), EnableMouseCapture);
    let r = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| run(&mut term, &mut app, &rx, &wake_rx)));
    let _ = execute!(std::io::stdout(), DisableMouseCapture);
    if View::of(&app) != kept {
        View::of(&app).save();
    }
    let last = app.icons.close();
    let _ = std::io::stdout().write_all(&last);
    ratatui::restore();
    r.unwrap_or_else(|p| std::panic::resume_unwind(p))
}

static STOP: AtomicBool = AtomicBool::new(false);

/// (Handled, not blocked: programs started from here would inherit a
/// blocked signal and couldn't be stopped.)
fn stop_signals() {
    extern "C" fn stop(_: libc::c_int) {
        STOP.store(true, Ordering::Relaxed);
    }
    for s in [libc::SIGTERM, libc::SIGHUP, libc::SIGINT] {
        // SAFETY: the handler only sets a flag.
        unsafe { libc::signal(s, stop as *const () as libc::sighandler_t) };
    }
}

fn spawn_terminal_reader(tx: Sender<Ev>) {
    std::thread::spawn(move || {
        while let Ok(e) = event::read() {
            if tx.send(Ev::Term(e)).is_err() {
                break;
            }
        }
    });
}

fn run(term: &mut ratatui::DefaultTerminal, app: &mut App, rx: &Receiver<Ev>, wake: &Receiver<()>) -> std::io::Result<()> {
    let ticks = tick(Duration::from_millis(250));
    loop {
        show(term, app)?;
        select! {
            recv(rx) -> e => match e {
                Ok(e) => app.handle(e),
                Err(_) => break,
            },
            recv(wake) -> _ => app.handle(Ev::Tick),
            recv(ticks) -> _ => app.handle(Ev::Tick),
        }
        // Everything already waiting, before drawing again.
        while let Ok(e) = rx.try_recv() {
            app.handle(e);
        }
        if app.quit || STOP.load(Ordering::Relaxed) {
            break;
        }
    }
    Ok(())
}

/// A frame, with the pictures that go before and after it.
fn show(term: &mut ratatui::DefaultTerminal, app: &mut App) -> std::io::Result<()> {
    let mut out = std::io::stdout();
    let draw = |term: &mut ratatui::DefaultTerminal, app: &mut App| {
        term.draw(|f| {
            ui::draw(f, app);
            // Ahead of the characters that show them.
            let _ = std::io::stdout().write_all(&app.icons.before());
        })
        .map(|_| ())
    };
    // All at once, where the terminal knows how to wait for the end.
    let sixel = app.icons.mode == Mode::Sixel;
    if sixel {
        out.write_all(b"\x1b[?2026h")?;
    }
    draw(term, app)?;
    if app.icons.moved() {
        // (`clear` would ask where the cursor is, and the answer goes to
        // the thread reading keys.)
        let size = term.size()?;
        term.resize(ratatui::layout::Rect::new(0, 0, size.width, size.height))?;
        draw(term, app)?;
        out.write_all(&app.icons.after())?;
    }
    if sixel {
        out.write_all(b"\x1b[?2026l")?;
    }
    out.flush()
}
