//! The terminal Polka drawn into memory and driven by events.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use polka_core::input::{Action, Input};
use polka_core::vfs::Location;
use ratatui::Terminal;
use ratatui::backend::TestBackend;
use ratatui::crossterm::event::{Event, KeyCode, KeyEvent, KeyModifiers, MouseButton, MouseEvent, MouseEventKind};

use crate::app::{App, Ev, Overlay};
use crate::ui;

struct H {
    app: App,
    term: Terminal<TestBackend>,
    dir: PathBuf,
}

fn fresh(name: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("polka-tui-test-{}-{name}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}

impl H {
    fn new(name: &str, files: &[&str]) -> H {
        let dir = fresh(name);
        for f in files {
            let p = dir.join(f);
            if let Some(d) = f.strip_suffix('/') {
                std::fs::create_dir_all(dir.join(d)).unwrap();
            } else {
                std::fs::create_dir_all(p.parent().unwrap()).unwrap();
                std::fs::write(&p, format!("content of {f}")).unwrap();
            }
        }
        let mut app = App::new(Location::Local(dir.clone()), Arc::new(|| {}));
        // The other pane starts in a folder of the test's own too.
        app.tabs[0].panes[1].go(Location::Local(dir.clone()), None, false);
        let mut h = H { app, term: Terminal::new(TestBackend::new(100, 20)).unwrap(), dir };
        h.draw();
        h
    }

    fn draw(&mut self) {
        let app = &mut self.app;
        self.term.draw(|f| ui::draw(f, app)).unwrap();
    }

    fn screen(&self) -> String {
        let b = self.term.backend().buffer();
        let mut s = String::new();
        for y in 0..b.area.height {
            for x in 0..b.area.width {
                s.push_str(b[(x, y)].symbol());
            }
            s.push('\n');
        }
        s
    }

    fn key(&mut self, code: KeyCode, m: KeyModifiers) {
        self.app.handle(Ev::Term(Event::Key(KeyEvent::new(code, m))));
        self.draw();
    }

    fn press(&mut self, code: KeyCode) {
        self.key(code, KeyModifiers::NONE);
    }

    fn pad(&mut self, a: Action) {
        self.app.handle(Ev::Pad(Input::Press(a)));
        self.draw();
    }

    fn mouse(&mut self, kind: MouseEventKind, x: u16, y: u16) {
        self.app.handle(Ev::Term(Event::Mouse(MouseEvent { kind, column: x, row: y, modifiers: KeyModifiers::NONE })));
        self.draw();
    }

    fn names(&self) -> Vec<String> {
        self.app.pane().entries.iter().map(|e| e.name.clone()).collect()
    }

    fn cursor_name(&self) -> String {
        self.app.pane().current().map(|e| e.name.clone()).unwrap_or_default()
    }

    /// Ticks till the jobs are done.
    fn settle(&mut self) {
        let end = Instant::now() + Duration::from_secs(20);
        while !self.app.jobs.is_empty() {
            assert!(Instant::now() < end, "jobs never finished");
            std::thread::sleep(Duration::from_millis(20));
            self.app.handle(Ev::Tick);
        }
        self.app.run(crate::app::Cmd::Refresh);
        self.draw();
    }

    fn type_text(&mut self, s: &str) {
        for c in s.chars() {
            self.press(KeyCode::Char(c));
        }
    }
}

impl Drop for H {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

fn exists(p: &Path) -> bool {
    p.symlink_metadata().is_ok()
}

#[test]
fn lists_folders_first_in_natural_order() {
    let h = H::new("order", &["file10.txt", "file2.txt", "zeta/", "alpha/", ".hidden"]);
    assert_eq!(h.names(), ["alpha", "zeta", "file2.txt", "file10.txt"]);
    let s = h.screen();
    assert!(s.contains("alpha/") && s.contains("file10.txt"), "{s}");
    assert!(!s.contains(".hidden"), "{s}");
}

#[test]
fn hidden_files_shown_on_request() {
    let mut h = H::new("hidden", &["a.txt", ".hidden"]);
    h.press(KeyCode::Char('.'));
    assert!(h.names().contains(&".hidden".to_string()));
    assert!(h.screen().contains(".hidden"));
}

#[test]
fn keys_and_gamepad_walk_in_and_out() {
    let mut h = H::new("walk", &["sub/inner.txt", "top.txt"]);
    assert_eq!(h.cursor_name(), "sub");
    h.pad(Action::Accept);
    assert_eq!(h.names(), ["inner.txt"]);
    // Back up: the cursor stays on where we came from.
    h.press(KeyCode::Backspace);
    assert_eq!(h.cursor_name(), "sub");
    h.press(KeyCode::Down);
    assert_eq!(h.cursor_name(), "top.txt");
    h.pad(Action::Up);
    assert_eq!(h.cursor_name(), "sub");
    h.press(KeyCode::Right);
    assert_eq!(h.names(), ["inner.txt"]);
    h.press(KeyCode::Left);
    assert_eq!(h.cursor_name(), "sub");
}

#[test]
fn selection_by_space_and_select_all() {
    let mut h = H::new("select", &["a", "b", "c"]);
    h.press(KeyCode::Char(' '));
    h.press(KeyCode::Char(' '));
    assert_eq!(h.app.pane().selected.iter().cloned().collect::<Vec<_>>(), ["a", "b"]);
    assert!(h.screen().contains("2 / 3"), "{}", h.screen());
    // Back drops the choice first, and only then goes up.
    h.pad(Action::Back);
    assert!(h.app.pane().selected.is_empty());
    assert_eq!(h.app.pane().loc, Location::Local(h.dir.clone()));
    h.key(KeyCode::Char('a'), KeyModifiers::CONTROL);
    assert_eq!(h.app.pane().selected.len(), 3);
}

#[test]
fn mouse_frame_chooses_the_rows_it_spans() {
    let mut h = H::new("band", &["a", "b", "c", "d", "e"]);
    let r = h.app.areas.lists[0];
    // From row "b" down to row "d".
    h.mouse(MouseEventKind::Down(MouseButton::Left), r.x + 3, r.y + 1);
    h.mouse(MouseEventKind::Drag(MouseButton::Left), r.x + 20, r.y + 3);
    let s = h.screen();
    assert!(s.contains('┌') && s.contains('┘'), "the frame is drawn:\n{s}");
    h.mouse(MouseEventKind::Up(MouseButton::Left), r.x + 20, r.y + 3);
    assert_eq!(h.app.pane().selected.iter().cloned().collect::<Vec<_>>(), ["b", "c", "d"]);
    assert_eq!(h.cursor_name(), "d");
    assert!(!h.screen().contains('┘'), "the frame goes with the button");
}

#[test]
fn double_click_opens_a_folder() {
    let mut h = H::new("dclick", &["x.txt", "sub/in.txt"]);
    let r = h.app.areas.lists[0];
    h.mouse(MouseEventKind::Down(MouseButton::Left), r.x + 3, r.y);
    h.mouse(MouseEventKind::Up(MouseButton::Left), r.x + 3, r.y);
    h.mouse(MouseEventKind::Down(MouseButton::Left), r.x + 3, r.y);
    assert_eq!(h.names(), ["in.txt"]);
}

#[test]
fn new_folder_and_rename() {
    let mut h = H::new("names", &["old.txt"]);
    h.press(KeyCode::F(7));
    assert!(matches!(h.app.overlay, Some(Overlay::Ask(_))));
    h.type_text("Новая");
    assert!(h.screen().contains("Новая"), "{}", h.screen());
    h.press(KeyCode::Enter);
    assert!(h.dir.join("Новая").is_dir());
    assert_eq!(h.cursor_name(), "Новая");
    h.press(KeyCode::Down);
    h.press(KeyCode::F(2));
    for _ in 0.."old.txt".len() {
        h.press(KeyCode::Backspace);
    }
    h.type_text("new.txt");
    h.press(KeyCode::Enter);
    assert!(exists(&h.dir.join("new.txt")) && !exists(&h.dir.join("old.txt")));
    assert_eq!(h.cursor_name(), "new.txt");
}

#[test]
fn copy_and_paste_with_progress_and_a_clash() {
    let mut h = H::new("copy", &["a.txt", "b.txt", "dst/a.txt"]);
    // Choose a.txt and b.txt, copy, go into dst, paste.
    h.press(KeyCode::Down);
    h.press(KeyCode::Char(' '));
    h.press(KeyCode::Char(' '));
    h.key(KeyCode::Char('c'), KeyModifiers::CONTROL);
    h.press(KeyCode::Home);
    h.press(KeyCode::Enter);
    h.key(KeyCode::Char('v'), KeyModifiers::CONTROL);
    // a.txt is there already: asked.
    let Some(Overlay::Menu(m)) = &h.app.overlay else { panic!("asked about the clash:\n{}", h.screen()) };
    assert!(m.title.contains("a.txt"), "{}", m.title);
    let skip = m.items.iter().position(|i| i.1 == crate::app::Cmd::PasteAs(polka_core::ops::Conflict::Skip)).unwrap();
    for _ in 0..skip {
        h.pad(Action::Down);
    }
    h.pad(Action::Accept);
    h.settle();
    assert_eq!(std::fs::read_to_string(h.dir.join("dst/b.txt")).unwrap(), "content of b.txt");
    assert_eq!(std::fs::read_to_string(h.dir.join("dst/a.txt")).unwrap(), "content of dst/a.txt");
    assert_eq!(h.names(), ["a.txt", "b.txt"]);
}

#[test]
fn f6_moves_into_the_other_pane() {
    let mut h = H::new("move", &["left/m.txt", "right/"]);
    h.press(KeyCode::F(3));
    assert!(h.app.dual);
    h.press(KeyCode::Enter); // left
    h.press(KeyCode::Tab);
    h.press(KeyCode::Down);
    h.press(KeyCode::Enter); // right
    h.press(KeyCode::Tab);
    assert_eq!(h.cursor_name(), "m.txt");
    h.press(KeyCode::F(6));
    h.settle();
    assert!(exists(&h.dir.join("right/m.txt")) && !exists(&h.dir.join("left/m.txt")));
    assert_eq!(h.app.side, 0, "the pane in use stays");
}

#[test]
fn delete_asks_and_trash_goes() {
    let mut h = H::new("delete", &["gone.txt", "keep.txt"]);
    h.key(KeyCode::Delete, KeyModifiers::SHIFT);
    let Some(Overlay::Menu(m)) = &h.app.overlay else { panic!() };
    assert_eq!(m.cursor, 1, "Cancel is where the cursor starts");
    h.pad(Action::Up);
    h.pad(Action::Accept);
    h.settle();
    assert!(!exists(&h.dir.join("gone.txt")) && exists(&h.dir.join("keep.txt")));
}

#[test]
fn actions_menu_by_button_and_right_click() {
    let mut h = H::new("menu", &["a.txt"]);
    h.pad(Action::Actions);
    let s = h.screen();
    assert!(s.contains("Copy") && s.contains("Rename"), "{s}");
    h.pad(Action::Back);
    assert!(h.app.overlay.is_none());
    let r = h.app.areas.lists[0];
    h.mouse(MouseEventKind::Down(MouseButton::Right), r.x + 2, r.y);
    assert!(matches!(h.app.overlay, Some(Overlay::Menu(_))));
    // A click on "New folder" in it.
    let menu = h.app.areas.menu.unwrap();
    let Some(Overlay::Menu(m)) = &h.app.overlay else { panic!() };
    let row = m.items.iter().position(|i| i.1 == crate::app::Cmd::NewFolder).unwrap() as u16;
    h.mouse(MouseEventKind::Down(MouseButton::Left), menu.x + 2, menu.y + 1 + row);
    assert!(matches!(h.app.overlay, Some(Overlay::Ask(_))));
}

#[test]
fn tabs_by_shoulder_buttons_and_click() {
    let mut h = H::new("tabs", &["sub/"]);
    h.key(KeyCode::Char('t'), KeyModifiers::CONTROL);
    assert_eq!((h.app.tabs.len(), h.app.tab), (2, 1));
    h.press(KeyCode::Enter);
    assert!(h.screen().lines().next().unwrap().contains("sub"));
    h.pad(Action::PrevTab);
    assert_eq!(h.app.tab, 0);
    let (r, _) = h.app.areas.tabs[1];
    h.mouse(MouseEventKind::Down(MouseButton::Left), r.x + 1, r.y);
    assert_eq!(h.app.tab, 1);
    h.key(KeyCode::Char('w'), KeyModifiers::CONTROL);
    assert_eq!(h.app.tabs.len(), 1);
}

#[test]
fn an_archive_opens_as_a_folder() {
    let dir = fresh("zip-src");
    let zip = dir.join("pack.zip");
    {
        let f = std::fs::File::create(&zip).unwrap();
        let mut w = zip::ZipWriter::new(f);
        w.start_file("inside/hello.txt", zip::write::SimpleFileOptions::default()).unwrap();
        std::io::Write::write_all(&mut w, b"hi").unwrap();
        w.finish().unwrap();
    }
    let mut h = H::new("zip", &[]);
    std::fs::rename(&zip, h.dir.join("pack.zip")).unwrap();
    let _ = std::fs::remove_dir_all(dir);
    h.app.run(crate::app::Cmd::Refresh);
    h.press(KeyCode::Enter);
    assert!(h.app.pane().loc.is_archive(), "{:?}", h.app.pane().loc);
    assert_eq!(h.names(), ["inside"]);
    h.press(KeyCode::Enter);
    assert_eq!(h.names(), ["hello.txt"]);
    h.press(KeyCode::Backspace);
    h.press(KeyCode::Backspace);
    assert_eq!(h.cursor_name(), "pack.zip");
}

#[test]
fn a_long_path_keeps_its_end_in_the_title() {
    let deep = "a-rather-long-folder-name/".repeat(6) + "the-end/";
    let mut h = H::new("long", &[deep.as_str()]);
    let target = h.dir.join(deep.trim_end_matches('/'));
    h.app.pane_mut().go(Location::Local(target), None, false);
    h.draw();
    let top = h.screen().lines().nth(1).unwrap().to_string();
    assert!(top.contains("the-end") && top.contains('…'), "{top}");
}
