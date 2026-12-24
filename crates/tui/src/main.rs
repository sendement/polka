//! Polka in the terminal: the same file manager as the window, for a TTY
//! or any terminal emulator; keys, the mouse and the gamepad.

mod app;
mod pane;
mod ui;

#[cfg(test)]
mod tests;

use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use crossbeam_channel::{Receiver, Sender, select, tick, unbounded};
use polka_core::vfs::Location;
use ratatui::crossterm::event::{self, DisableMouseCapture, EnableMouseCapture};
use ratatui::crossterm::execute;

use app::{App, Ev};

fn start_place() -> Location {
    let arg = std::env::args_os().nth(1).map(PathBuf::from);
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

fn main() -> std::io::Result<()> {
    if std::env::args().nth(1).is_some_and(|a| a == "--help" || a == "-h") {
        println!("polka-tui [FOLDER]\n\nThe Polka file manager in the terminal.");
        return Ok(());
    }
    polka_core::i18n::set(None);
    let (tx, rx) = unbounded::<Ev>();
    // Terminal events read on their own thread, so the gamepad and jobs
    // wake the loop too.
    let (wake_tx, wake_rx) = unbounded::<()>();
    spawn_terminal_reader(tx.clone());
    {
        let (pad_tx, pad_rx) = unbounded();
        let w = wake_tx.clone();
        polka_core::input::spawn_gamepad(pad_tx, move || {
            let _ = w.send(());
        });
        let tx = tx.clone();
        std::thread::spawn(move || {
            for i in pad_rx {
                if tx.send(Ev::Pad(i)).is_err() {
                    break;
                }
            }
        });
    }
    let w = wake_tx.clone();
    let wake: Arc<dyn Fn() + Send + Sync> = Arc::new(move || {
        let _ = w.send(());
    });
    let mut app = App::new(start_place(), wake);

    let mut term = ratatui::init();
    execute!(std::io::stdout(), EnableMouseCapture)?;
    let r = run(&mut term, &mut app, &rx, &wake_rx);
    let _ = execute!(std::io::stdout(), DisableMouseCapture);
    ratatui::restore();
    r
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
        term.draw(|f| ui::draw(f, app))?;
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
        if app.quit {
            break;
        }
    }
    Ok(())
}
