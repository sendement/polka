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
use crate::art::{self, MCell, Pic};
use crate::icons::{Icons, Mode};
use crate::{probe, ui, vt};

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
        app.window.language = Some("en".into());
        // (Never the user's own torrents, nor the internet.)
        let set = polka_core::torrents::Settings { folder: dir.join("dl"), down: 0, up: 0, at_once: 0, connections: 40, seed: false, data: dir.join(".data"), local_only: true, peers: Vec::new() };
        app.torrents.set = set;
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

/// Ctrl+Insert and Shift+Insert; a terminal that keeps Shift+Insert sends
/// its text, which is never taken for keys.
#[test]
fn copy_and_paste_with_insert() {
    let mut h = H::new("insert", &["a.txt", "one/x", "two/x"]);
    let at = |h: &mut H, name: &str| {
        h.press(KeyCode::Home);
        for _ in 0..5 {
            if h.cursor_name() == name {
                return;
            }
            h.press(KeyCode::Down);
        }
        panic!("no {name}");
    };
    at(&mut h, "a.txt");
    h.key(KeyCode::Insert, KeyModifiers::CONTROL);
    at(&mut h, "one");
    h.press(KeyCode::Enter);
    h.key(KeyCode::Insert, KeyModifiers::SHIFT);
    h.settle();
    assert!(h.dir.join("one/a.txt").exists());
    h.press(KeyCode::Backspace);
    at(&mut h, "two");
    h.press(KeyCode::Enter);
    h.app.handle(Ev::Term(Event::Paste("q /some/text".into())));
    h.settle();
    assert!(!h.app.quit);
    assert!(h.dir.join("two/a.txt").exists());
    // A name being typed takes the text.
    h.press(KeyCode::F(7));
    let Some(Overlay::Ask(a)) = &mut h.app.overlay else { panic!("no name asked") };
    a.text.clear();
    h.app.handle(Ev::Term(Event::Paste("new\nname\n".into())));
    let Some(Overlay::Ask(a)) = &h.app.overlay else { panic!("closed") };
    assert_eq!(a.text, "new name");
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

// ---------------------------------------------------------------- a file shown

impl H {
    fn look_for(&mut self, what: &str, ok: impl Fn(&mut H) -> bool) {
        let end = Instant::now() + Duration::from_secs(20);
        while !ok(self) {
            assert!(Instant::now() < end, "{what}:\n{}", self.screen());
            std::thread::sleep(Duration::from_millis(10));
            self.draw();
        }
    }

    fn put(&mut self, name: &str, data: impl AsRef<[u8]>) {
        std::fs::write(self.dir.join(name), data).unwrap();
        self.app.run(crate::app::Cmd::Refresh);
        let p = self.app.pane_mut();
        p.cursor = p.entries.iter().position(|e| e.name == name).unwrap();
        self.draw();
    }
}

fn text(h: &H) -> &crate::view::TextView {
    match &h.app.viewer.as_ref().unwrap().what {
        crate::view::What::Text(t) => t,
        _ => panic!("not text"),
    }
}

fn image(h: &H) -> &crate::view::ImageView {
    match &h.app.viewer.as_ref().unwrap().what {
        crate::view::What::Image(v) => v,
        _ => panic!("not a picture"),
    }
}

#[test]
fn text_is_shown_wrapped_coloured_and_searched() {
    let mut h = H::new("text", &[]);
    let long = "слово ".repeat(40);
    let code = format!("// Заметка\nfn main() {{\n\tlet x = \"строка\";\n}}\n{long}\n{}Конец ИГОЛКА тут\nиголка\n\x1b[31mred", "line\n".repeat(60));
    h.put("a.rs", code);
    h.press(KeyCode::Enter);
    h.look_for("colours", |h| text(h).doc.highlighted);
    h.draw();
    let s = h.screen();
    assert!(s.contains("  1  // Заметка") && s.contains("    let x"), "{s}");
    let b = h.term.backend().buffer();
    let at = (0..100).find(|x| b[(*x, 1)].symbol() == "/").unwrap();
    assert_eq!(b[(at, 1)].fg, ratatui::style::Color::DarkGray);
    // Wrapped at a space; unwrapped it's one row.
    let of = |h: &H| text(h).rows.iter().filter(|r| r.line == 4).count();
    assert!(of(&h) == 3 && s.contains("\n     слово"), "{} {s}", of(&h));
    h.press(KeyCode::Char('w'));
    assert_eq!(of(&h), 1);
    h.press(KeyCode::Right);
    assert_eq!(text(&h).left, 8);
    h.press(KeyCode::Char('w'));
    // Found in any case, one after another, and round.
    h.press(KeyCode::Char('/'));
    h.type_text("иголка");
    h.press(KeyCode::Enter);
    assert_eq!(text(&h).found.len(), 2);
    assert!(h.screen().contains("ИГОЛКА") && h.screen().contains("«иголка» 1 / 2"), "{}", h.screen());
    h.press(KeyCode::Char('n'));
    h.press(KeyCode::Char('n'));
    assert_eq!(text(&h).at, 0);
    h.press(KeyCode::End);
    let s = h.screen();
    assert!(s.contains("·[31mred"), "nothing that commands the terminal: {s}");
    h.press(KeyCode::Char('/'));
    h.type_text("zzz");
    h.press(KeyCode::Enter);
    assert!(text(&h).found.is_empty() && h.app.msg.as_ref().unwrap().1);
    h.press(KeyCode::Esc);
    assert!(h.app.viewer.is_none());
    assert_eq!(h.cursor_name(), "a.rs");
}

fn png(w: u32, h: u32, f: impl Fn(u32, u32) -> [u8; 4]) -> Vec<u8> {
    let mut out = std::io::Cursor::new(Vec::new());
    image::RgbaImage::from_fn(w, h, |x, y| image::Rgba(f(x, y))).write_to(&mut out, image::ImageFormat::Png).unwrap();
    out.into_inner()
}

/// Colours of the cells of the frame that hold a picture.
fn painted(h: &H) -> Vec<(u16, u16)> {
    let b = h.term.backend().buffer();
    (1..19).flat_map(|y| (0..100).map(move |x| (x, y))).filter(|p| b[*p].symbol() != " " || b[*p].bg != ratatui::style::Color::Reset).collect()
}

#[test]
fn pictures_are_shown_and_leafed_through() {
    let mut h = H::new("view", &["z.txt"]);
    h.icons(Mode::Mosaic { truecolor: true });
    h.put("b.png", png(200, 100, |_, _| BLUE));
    h.put("a.png", png(400, 100, |x, _| if x < 200 { RED } else { BLUE }));
    h.press(KeyCode::Enter);
    h.look_for("a picture", |h| painted(h).len() > 1);
    // 800×288 of the screen for 400×100: 640×... no more than as it is.
    let p = painted(&h);
    let (w, t) = (p.iter().map(|p| p.0).max().unwrap() - p.iter().map(|p| p.0).min().unwrap() + 1, p.iter().map(|p| p.1).max().unwrap() - p.iter().map(|p| p.1).min().unwrap() + 1);
    assert_eq!((w, t), (50, 7), "as it is, in the middle");
    let b = h.term.backend().buffer();
    assert_eq!(b[(30, 9)].fg, ratatui::style::Color::Rgb(200, 30, 30));
    assert_eq!(b[(60, 9)].fg, ratatui::style::Color::Rgb(30, 60, 200));
    assert!(h.screen().contains("400 × 100 · 1 / 2"), "{}", h.screen());
    // Bigger: only the middle, then moved to the left edge.
    for _ in 0..8 {
        h.pad(Action::RightTrigger);
    }
    for _ in 0..12 {
        h.pad(Action::Left);
    }
    assert!(image(&h).zoom > 4.0);
    h.look_for("the left edge", |h| painted(h).len() == 1800 && h.term.backend().buffer()[(99, 9)].fg == ratatui::style::Color::Rgb(200, 30, 30));
    h.press(KeyCode::Char('0'));
    // The next one of the folder; the cursor goes along.
    h.pad(Action::Right);
    h.look_for("the next", |h| h.term.backend().buffer()[(50, 9)].fg == ratatui::style::Color::Rgb(30, 60, 200) && painted(h).len() < 400);
    h.pad(Action::Back);
    assert_eq!(h.cursor_name(), "b.png");
    h.put("bad.png", "not a picture");
    h.press(KeyCode::Enter);
    h.look_for("its error", |h| painted(h).iter().any(|p| h.term.backend().buffer()[*p].fg == ratatui::style::Color::Red));
}

#[test]
fn a_picture_in_each_kind_of_terminal() {
    let noise = png(300, 200, |x, y| [(x * 7) as u8, (y * 5) as u8, (x * y) as u8, 255]);
    for mode in [Mode::Kitty, Mode::Sixel, Mode::Console] {
        let mut h = H::new(&format!("big{mode:?}"), &["d/"]);
        h.icons(mode);
        h.app.icons.before();
        h.put("n.png", &noise);
        h.press(KeyCode::Enter);
        let first = std::cell::RefCell::new(String::new());
        h.look_for("a picture", |h| {
            let new = h.app.icons.before();
            first.borrow_mut().push_str(&String::from_utf8_lossy(&new));
            match mode {
                Mode::Kitty => h.screen().contains(&art::kitty_cell(5, 9)),
                Mode::Sixel => h.app.icons.moved() && h.app.icons.after().starts_with(b"\x1b["),
                _ => h.screen().chars().filter(|c| (0xF000..0xF200).contains(&(*c as u32))).count() > 300,
            }
        });
        first.borrow_mut().push_str(&String::from_utf8_lossy(&h.app.icons.before()));
        if mode == Mode::Kitty {
            assert!(first.borrow().contains("a=T"));
        }
        h.press(KeyCode::Esc);
        let out = String::from_utf8(h.app.icons.before()).unwrap();
        match mode {
            Mode::Kitty => assert!(out.contains("a=d,d=I"), "the terminal forgets it"),
            Mode::Sixel => assert!(h.app.icons.moved()),
            _ => assert!(h.app.icons.moved() && first.borrow().contains("\x1b]P4") && out.contains("\x1b]P4"), "its colours, then the icons' again"),
        }
    }
}

#[test]
fn octants_mix_colours_and_fit_the_font() {
    let pal = art::palette_for(&[]);
    let grey = pic(40, 80, |_, _| [150, 150, 150, 255]);
    let o = art::octants(&grey, &pal);
    let (mut sum, mut n) = (0.0, 0.0);
    for c in o.iter().flatten() {
        assert!(c.bg < 8);
        for i in 0..8 {
            sum += pal[if c.parts >> i & 1 == 1 { c.fg } else { c.bg } as usize][1] as f32;
            n += 1.0;
        }
    }
    assert!((sum / n - 150.0f32).abs() < 12.0, "{}", sum / n);
    assert_eq!(art::oct_shape(0b0000_0001, 8, 16), [vec![0xF0; 4], vec![0; 12]].concat());
    assert_eq!(art::oct_shape(0b1000_0000, 8, 16), [vec![0; 12], vec![0x0F; 4]].concat());
    let t = vt::text_font(&font(&[' ', 'a']), &[]);
    let all: Vec<Vec<u8>> = (0..=255).map(|p| art::oct_shape(p, 8, 16)).collect();
    assert!(vt::Slots::new(&t).place(&all.iter().collect::<Vec<_>>()).is_some());
}

#[test]
fn properties_count_what_is_inside() {
    let mut h = H::new("props", &["d/a.txt", "d/sub/b.txt", "c.txt"]);
    h.press(KeyCode::Char('i'));
    h.look_for("the sum", |h| h.screen().contains("(40 B)"));
    let s = h.screen();
    assert!(s.contains("Properties") && s.contains("2 files · 1 folder"), "{s}");
    h.press(KeyCode::Enter);
    assert!(h.app.overlay.is_none());
    h.key(KeyCode::Char('a'), KeyModifiers::CONTROL);
    h.key(KeyCode::Enter, KeyModifiers::ALT);
    h.look_for("of all", |h| h.screen().contains("3 files · 1 folder"));
}

#[test]
fn other_files_go_to_other_programs() {
    let mut h = H::new("outside", &["song.mp3"]);
    h.app.desktop = false;
    h.press(KeyCode::Enter);
    assert!(h.app.msg.as_ref().unwrap().1, "said, in a bare console");
    assert!(polka_core::launch::LAUNCHED.with(|l| l.borrow().is_empty()));
    h.app.desktop = true;
    h.press(KeyCode::Enter);
    assert!(h.app.viewer.is_none() && polka_core::launch::LAUNCHED.with(|l| l.borrow()[0].contains("song.mp3")));
}

// ---------------------------------------------------------------- torrents

/// Shares a folder "Holiday" over localhost; its .torrent and address.
fn seeder(base: &std::path::Path) -> (tokio::runtime::Runtime, Arc<librqbit::Session>, Vec<u8>, std::net::SocketAddr) {
    let src = base.join(".seed/Holiday");
    std::fs::create_dir_all(src.join("extra")).unwrap();
    std::fs::write(src.join("beach.jpg"), (0..300_000u32).map(|i| (i * 7 % 251) as u8).collect::<Vec<_>>()).unwrap();
    std::fs::write(src.join("extra/notes.txt"), "notes").unwrap();
    let rt = tokio::runtime::Runtime::new().unwrap();
    let (s, bytes, addr) = rt.block_on(async {
        let opts = librqbit::SessionOptions {
            dht: None,
            disable_trackers: true,
            disable_local_service_discovery: true,
            persistence: None,
            listen: Some(librqbit::ListenerOptions { listen_addr: ([127, 0, 0, 1], 0).into(), enable_upnp_port_forwarding: false, ..Default::default() }),
            ..Default::default()
        };
        let s = librqbit::Session::new_with_opts(base.join(".seed"), opts).await.unwrap();
        let (t, h) = s.create_and_serve_torrent(&src, librqbit::CreateTorrentOptions { name: None, trackers: vec![], piece_length: Some(16384) }).await.unwrap();
        h.wait_until_initialized().await.unwrap();
        let addr = s.listen_addr().unwrap();
        (s, t.as_bytes().unwrap().to_vec(), addr)
    });
    (rt, s, bytes, addr)
}

#[test]
fn a_torrent_is_added_watched_moved_and_removed() {
    use crate::app::{Cmd, Overlay};
    let mut h = H::new("torrent", &["there/"]);
    let (_rt, _seed, bytes, addr) = seeder(&h.dir);
    h.app.torrents.set.peers = vec![addr];
    let again = bytes.clone();
    h.put("h.torrent", bytes);
    h.press(KeyCode::Enter);
    let tick = |h: &mut H| h.app.handle(Ev::Tick);
    h.look_for("its files", |h| {
        tick(h);
        h.draw();
        h.screen().contains("[✓] beach.jpg")
    });
    let s = h.screen();
    assert!(s.contains("Holiday") && s.contains("[✓] extra/") && s.contains("Save to: ") && s.contains("Download · 2 files"), "{s}");
    // Into the folder, its file out; up again: none of it.
    h.press(KeyCode::Home);
    h.press(KeyCode::Down);
    h.press(KeyCode::Enter);
    h.press(KeyCode::Down);
    h.press(KeyCode::Char(' '));
    assert!(h.screen().contains("[ ] notes.txt"), "{}", h.screen());
    h.press(KeyCode::Esc);
    assert!(h.screen().contains("[ ] extra/") && h.screen().contains("Download · 1 file"), "{}", h.screen());
    // A place typed; left with Esc it stays as it was.
    h.press(KeyCode::Home);
    h.press(KeyCode::Enter);
    h.press(KeyCode::Esc);
    tick(&mut h);
    assert!(matches!(&h.app.overlay, Some(Overlay::Torrent(d)) if d.dests.len() == 2));
    h.press(KeyCode::Enter);
    h.type_text("/mine");
    h.press(KeyCode::Enter);
    let want = h.dir.join("dl/mine");
    assert!(matches!(&h.app.overlay, Some(Overlay::Torrent(d)) if d.dest_folder() == want));
    h.press(KeyCode::F(10));
    assert!(h.app.torrents.shown);
    h.look_for("it downloaded", |h| {
        tick(h);
        h.draw();
        h.app.torrents.items().first().is_some_and(|t| t.finished()) && h.screen().contains("Downloaded: Holiday")
    });
    let s = h.screen();
    assert!(s.contains(" Holiday") && s.contains("████"), "{s}");
    let at = want.join("Holiday");
    assert_eq!(std::fs::metadata(at.join("beach.jpg")).unwrap().len(), 300_000);
    // Moved in the panes: it knows where to.
    let to = h.dir.join("there");
    h.app.start(polka_core::ops::Op::Move { sources: vec![Location::Local(at.clone())], dest: polka_core::vfs::Dest::Dir(to.clone()), policy: polka_core::ops::Conflict::Rename });
    h.look_for("it went along", |h| {
        tick(h);
        h.app.torrents.items().first().is_some_and(|t| t.folder == to.join("Holiday") && t.finished())
    });
    h.app.run(Cmd::TorrentReveal);
    assert!(!h.app.torrents.shown);
    assert_eq!(h.app.pane().loc, Location::Local(to.join("Holiday")));

    // Another Polka on the same list waits, and has it once this one's gone.
    let mut o = H::new("torrent-second", &[]);
    o.app.torrents.set = h.app.torrents.set.clone();
    o.press(KeyCode::Char('t'));
    o.look_for("it waits", |h| h.screen().contains("Another Polka has the torrents"));
    h.app.torrents.engine = None;
    o.look_for("it took over", |h| h.screen().contains("Holiday"));
    // Added again: said why not, and only to be closed.
    o.app.torrent_add(polka_core::torrents::Source::Bytes(again));
    o.look_for("why not", |h| {
        h.app.handle(Ev::Tick);
        h.draw();
        h.screen().contains("Already in the list: Holiday")
    });
    o.press(KeyCode::Enter);
    assert!(matches!(o.app.overlay, Some(Overlay::Torrent(_))));
    o.press(KeyCode::Esc);
    // Off the list, its files gone too.
    o.press(KeyCode::Delete);
    assert!(o.screen().contains("Remove with its files"), "{}", o.screen());
    o.press(KeyCode::Down);
    o.press(KeyCode::Enter);
    o.look_for("it's gone", |h| h.app.torrents.items().is_empty());
    assert!(!to.join("Holiday/beach.jpg").exists());
    o.press(KeyCode::Char('m'));
    o.type_text("nonsense");
    o.press(KeyCode::Enter);
    assert!(o.app.msg.as_ref().unwrap().1);
    o.press(KeyCode::Esc);
    assert!(!o.app.torrents.shown);
}

// ---------------------------------------------------------------- settings

#[test]
fn settings_are_chosen_and_kept() {
    use crate::app::{Cmd, Overlay, Pref};
    let mut h = H::new("settings", &["d/"]);
    h.icons(Mode::Console);
    h.app.icons.before();
    h.app.window.folder_color = Some("green".into());
    h.app.run(Cmd::Settings(0));
    h.draw();
    let s = h.screen();
    assert!(s.contains("Language: Default") && s.contains("Folder color: Default"), "{s}");
    h.pad(Action::Accept);
    assert!(h.screen().contains("✓ Default") && h.screen().contains("Русский"), "{}", h.screen());
    // Back goes to the settings, then out.
    h.pad(Action::Back);
    assert!(h.screen().contains("Language: Default"));
    h.app.run(Cmd::Set(Pref::IconTheme, Some("other-theme".into())));
    h.app.run(Cmd::Set(Pref::FolderColor, Some("red".into())));
    h.draw();
    assert!(h.screen().contains("Icon theme: other-theme") && h.screen().contains("Folder color: red"), "{}", h.screen());
    assert_eq!(h.app.icons.theme(), "other-theme");
    h.pad(Action::Back);
    assert!(h.app.overlay.is_none());
    let v = crate::View::of(&h.app);
    assert_eq!(crate::View::parse(&v.text()), v);
    assert_eq!(v.prefs.language, None, "left to the window");
    assert_eq!(crate::View::parse("").icon_rows, 4);
    // A list longer than the screen follows the cursor.
    let items = (0..60).map(|i| (format!("item {i:02}"), Cmd::Refresh)).collect();
    h.app.overlay = Some(Overlay::Menu(crate::app::Menu { title: "Long".into(), items, cursor: 0, top: 0, back: None }));
    h.draw();
    h.pad(Action::End);
    assert!(h.screen().contains("item 59") && !h.screen().contains("item 00"), "{}", h.screen());
    h.pad(Action::Home);
    assert!(h.screen().contains("item 00"));
}

// ---------------------------------------------------------------- icons

/// A picture: a colour (or nothing) for each place.
fn pic(w: usize, h: usize, f: impl Fn(usize, usize) -> [u8; 4]) -> Pic {
    Pic { w, h, px: (0..w * h).map(|i| f(i % w, i / w)).collect() }
}

const RED: [u8; 4] = [200, 30, 30, 255];
const BLUE: [u8; 4] = [30, 60, 200, 255];
const NONE: [u8; 4] = [0; 4];

#[test]
fn a_mosaic_finds_the_block_and_its_colours() {
    let one = |f: &dyn Fn(usize, usize) -> [u8; 4]| art::mosaic(&pic(8, 16, f))[0][0];
    let (red, blue) = (Some([200, 30, 30]), Some([30, 60, 200]));
    assert_eq!(one(&|_, _| NONE), MCell { ch: ' ', fg: None, bg: None });
    assert_eq!(one(&|_, _| RED), MCell { ch: '█', fg: red, bg: None });
    assert_eq!(one(&|_, y| if y < 8 { RED } else { BLUE }), MCell { ch: '▀', fg: red, bg: blue });
    assert_eq!(one(&|x, _| if x < 3 { RED } else { NONE }), MCell { ch: '▍', fg: red, bg: None });
    assert_eq!(one(&|x, y| if x >= 4 && y < 8 { RED } else { NONE }), MCell { ch: '▝', fg: red, bg: None });
    // Nothing above, something below: the ground can't be filled there.
    assert_eq!(one(&|_, y| if y < 12 { NONE } else { BLUE }), MCell { ch: '▂', fg: blue, bg: None });
    assert_eq!((art::to_256([255, 0, 0]), art::to_256([128, 128, 128]), art::to_256([0, 0, 0])), (196, 244, 16));
}

#[test]
fn pictures_as_sixel_and_kitty() {
    let p = pic(5, 7, |x, y| if y == 6 { NONE } else if x == 0 { BLUE } else { RED });
    let s = String::from_utf8(art::sixel(&p, [0; 3])).unwrap();
    // Blue sorts first; its first column is full, red has the other four.
    assert!(s.starts_with("\x1bP0;1;0q\"1;1;5;7#0;2;12;24;78#1;2;78;12;12"), "{s:?}");
    assert!(s.contains("#0~$#1?!4~$-") && s.ends_with("\x1b\\"), "{s:?}");
    // Many colours are brought down to what Sixel can have.
    let many = String::from_utf8(art::sixel(&pic(64, 64, |x, y| [x as u8 * 4, y as u8 * 4, (x * y) as u8, 255]), [0; 3])).unwrap();
    assert!(many.matches(";2;").count() <= 255);

    let k = String::from_utf8(art::kitty_send(&pic(64, 64, |x, y| [(x * 37 ^ y * 91) as u8, (x * y * 13) as u8, (x * x + y * 7) as u8, 255]), 7, 8, 4)).unwrap();
    let parts: Vec<&str> = k.split_terminator("\x1b\\").collect();
    assert!(parts.len() > 1 && parts[0].starts_with("\x1b_Ga=T,U=1,q=2,f=32,o=z,i=7,s=64,v=64,c=8,r=4,m=1;"));
    assert!(parts.last().unwrap().starts_with("\x1b_Gq=2,m=0;"));
    assert_eq!(art::kitty_cell(1, 0), "\u{10EEEE}\u{30D}\u{305}");
}

#[test]
fn terminals_say_what_they_can() {
    let mode = |s: &str, c: &str, tmux| probe::read(s, c, tmux).mode;
    let kitty = "\x1b_Gi=31;OK\x1b\\\x1bP>|kitty(0.45.0)\x1b\\\x1b[6;20;9t\x1b]11;rgb:1e1e/1e1e/2e2e\x1b\\\x1b[?62;52;c";
    let t = probe::read(kitty, "truecolor", false);
    assert_eq!((t.mode, t.cell, t.back), (Mode::Kitty, (9, 20), [0x1e, 0x1e, 0x2e]));
    assert_eq!(mode("\x1bP>|foot(1.25.0)\x1b\\\x1b[?62;4;22;28;29c", "truecolor", false), Mode::Sixel);
    // Konsole answers to kitty's question, but has no placeholders.
    assert_eq!(mode("\x1b_Gi=31;OK\x1b\\\x1bP>|Konsole 26.04\x1b\\\x1b[?62;1;4c", "truecolor", false), Mode::Sixel);
    assert_eq!(mode("\x1b[?6c", "truecolor", false), Mode::Mosaic { truecolor: true });
    assert_eq!(mode("", "", false), Mode::Mosaic { truecolor: false });
    assert_eq!(mode(kitty, "truecolor", true), Mode::Mosaic { truecolor: true }, "tmux keeps pictures to itself");
}

/// A made-up console font: each character a shape of its own.
fn font(chars: &[char]) -> vt::Font {
    let glyphs = (0..chars.len()).map(|i| if chars[i] == ' ' { vec![0; 16] } else { (0..16).map(|b| if b < 4 { (chars[i] as u32 >> (b * 4)) as u8 | 0x80 } else { 0x18 }).collect() }).collect();
    vt::Font { w: 8, h: 16, glyphs, map: chars.iter().enumerate().map(|(i, c)| (*c as u16, i as u16)).collect() }
}

#[test]
fn the_console_font_keeps_text_and_makes_room() {
    // Latin and frames in the current one, Cyrillic only in another.
    let now = font(&(' '..='~').chain("─│┌┐└┘█".chars()).chain('\u{100}'..'\u{1C0}').collect::<Vec<_>>());
    let cyr = font(&('А'..='я').chain("Ёё".chars()).collect::<Vec<_>>());
    let t = vt::text_font(&now, &[cyr.clone()]);
    assert!(t.glyphs.len() <= vt::TEXT);
    for c in "Az~┌Жяё✓…▏".chars() {
        assert!(t.glyph(c).is_some(), "{c}");
    }
    assert_eq!(t.glyph('Ж'), cyr.glyph('Ж'));
    // The kernel's font has ± for ё; its own letter is better, and А may
    // look like A.
    let mut kernel = font(&['±', 'A']);
    kernel.map.push(('ё' as u16, 0));
    let mut other = font(&['ё', 'a']);
    other.map.push(('а' as u16, 1));
    let k = vt::text_font(&kernel, &[other.clone()]);
    assert_eq!((k.glyph('ё'), k.glyph('а'), k.glyph('±')), (other.glyph('ё'), other.glyph('a'), kernel.glyph('±')));
    assert_eq!(t.glyph('╭'), now.glyph('┌'), "the square corner for the round one");
    assert_eq!(t.map.iter().find(|m| m.0 == 32), Some(&(32, 32)), "the screen is cleared with 32");

    let mut s = vt::Slots::new(&t);
    let shape = |n: usize| vec![(n & 255) as u8, (n >> 8) as u8 + 1];
    let (a, b, blank) = (shape(1), shape(2), vec![0, 0]);
    let c = s.place(&[&a, &b, &a, &blank]).unwrap();
    assert_eq!(c, [0xF000 + vt::TEXT as u32, 0xF001 + vt::TEXT as u32, 0xF000 + vt::TEXT as u32, 32].map(|u| char::from_u32(u).unwrap()));
    let many: Vec<Vec<u8>> = (10..10 + 512).map(shape).collect();
    assert!(s.place(&many.iter().collect::<Vec<_>>()).is_none(), "no more than the console has");
    assert_eq!(s.glyphs.len(), vt::TEXT + 2, "nothing half placed");
    s.clear();
    assert!(s.place(&many[..512 - vt::TEXT].iter().collect::<Vec<_>>()).is_some());
}

#[test]
fn console_fonts_are_read() {
    // PSF2, two characters: "A" (and a sequence), "Ж".
    let mut d = vec![0x72, 0xb5, 0x4a, 0x86];
    for v in [0u32, 32, 1, 2, 4, 4, 8] {
        d.extend(v.to_le_bytes());
    }
    d.extend([1, 2, 3, 4, 5, 6, 7, 8]);
    d.extend(b"A\xFEA\xCC\x81\xFF");
    d.extend("Ж".as_bytes());
    d.push(0xFF);
    let f = vt::Font::parse(&d).unwrap();
    assert_eq!((f.w, f.h, f.map.len()), (8, 4, 2));
    assert_eq!(f.glyph('Ж'), Some(&vec![5, 6, 7, 8]));
    // PSF1: 256 of 8×2.
    let mut d = vec![0x36, 0x04, 2, 2];
    d.extend((0..512).map(|i| i as u8));
    d.extend([0x41, 0, 0xFF, 0xFF, 0x16, 0x04, 0xFF, 0xFF]);
    assert_eq!(vt::Font::parse(&d).unwrap().glyph('Ж'), Some(&vec![2, 3]));
    assert!(vt::Font::parse(&d[..100]).is_none() && vt::Font::parse(b"").is_none());
}

#[test]
fn console_tiles_take_two_colours_of_the_palette() {
    let folder = pic(48, 48, |x, y| if y < 10 && x > 24 { NONE } else if y < 20 { [60, 110, 220, 255] } else { [90, 150, 250, 255] });
    let pal = art::palette_for(&[(folder.clone(), 1.0)]);
    let near = |c: [u8; 3], to: [u8; 3]| c.iter().zip(to).all(|(a, b)| a.abs_diff(b) < 12);
    assert!(pal[..8].iter().any(|c| near(*c, [90, 150, 250])) && pal[..8].iter().any(|c| near(*c, [60, 110, 220])), "{pal:?}");
    assert_eq!((pal[0], pal[15]), ([0; 3], [255; 3]));
    let t = art::tiles(&folder, 8, 16, &pal);
    assert_eq!((t.len(), t[0].len()), (3, 6));
    assert!(t.iter().flatten().all(|t| t.bg < 8 && t.fg < 16 && t.bits.len() == 16));
    // Upper right: 10 rows of black, then the darker blue.
    let c = &t[0][5];
    assert_eq!(c.bits.iter().filter(|b| **b == 0xFF).count(), 6);
    assert_eq!(c.bg, 0);
}

impl H {
    /// Icons drawn this way: a blue folder, a red file.
    fn icons(&mut self, mode: Mode) {
        let svg = |name: &str, fill: &str| {
            let p = std::env::temp_dir().join(format!("polka-tui-{}-{name}.svg", std::process::id()));
            // (Written once and moved into place: tests run side by side.)
            let part = p.with_extension(format!("{:?}", std::thread::current().id()));
            std::fs::write(&part, format!(r#"<svg xmlns="http://www.w3.org/2000/svg" width="64" height="64"><rect x="4" y="12" width="56" height="44" fill="{fill}"/></svg>"#)).unwrap();
            std::fs::rename(&part, &p).unwrap();
            p
        };
        let (folder, file) = (svg("folder", "#4080e0"), svg("file", "#d03030"));
        let mut i = Icons::new(mode, (8, 16), [0; 3], Some("no-such-theme".into()), None, Arc::new(|| {}));
        i.put(&["folder", "inode-directory"], &folder);
        i.put(&["text-plain", "text-x-generic", "text-x-generic", "unknown"], &file);
        if mode == Mode::Console {
            i.use_console(None, &font(&(' '..='~').chain("─│┌┐└┘█".chars()).collect::<Vec<_>>()));
        }
        self.app.icons = i;
        self.draw();
    }
}

#[test]
fn tiles_by_keys_and_mouse() {
    let mut h = H::new("tiles", &["d1/", "d2/", "a.txt", "b.txt", "c.txt", "d.txt", "e.txt", "f.txt", "g.txt", "a very long name of a file, longer than two lines.txt"]);
    h.icons(Mode::Mosaic { truecolor: true });
    h.press(KeyCode::Char('v'));
    let (cols, s) = (h.app.pane().cols, h.screen());
    assert_eq!(cols, 98 / 14, "{s}");
    assert!(s.contains('█') && s.contains("d1") && s.contains("….txt"), "{s}");
    // Along the row, and down a column.
    h.press(KeyCode::Right);
    assert_eq!(h.app.pane().cursor, 1);
    h.press(KeyCode::Down);
    assert_eq!(h.app.pane().cursor, 1 + cols);
    h.press(KeyCode::Down);
    assert_eq!(h.app.pane().cursor, 1 + cols, "the last row");
    h.press(KeyCode::Up);
    assert_eq!(h.app.pane().cursor, 1);
    // From above a gap: the last one.
    for _ in 0..3 {
        h.press(KeyCode::Right);
    }
    h.press(KeyCode::Down);
    assert_eq!(h.app.pane().cursor, 9);
    let r = h.app.areas.lists[0];
    let at = |i: usize| h.app.pane().spot(i, r).unwrap();
    let (first, third) = (at(1), at(2 + cols));
    h.mouse(MouseEventKind::Down(MouseButton::Left), first.x + 2, first.y + 1);
    assert_eq!(h.app.pane().cursor, 1);
    h.mouse(MouseEventKind::Drag(MouseButton::Left), third.x + 2, third.y + 1);
    assert_eq!(h.app.pane().selected.len(), 4, "a frame of two by two: {:?}", h.app.pane().selected);
    h.mouse(MouseEventKind::Up(MouseButton::Left), third.x + 2, third.y + 1);
    // Bigger icons, fewer in a row.
    h.press(KeyCode::Char('+'));
    h.press(KeyCode::Char('+'));
    assert!(h.app.icon_rows == 6 && h.app.pane().cols < cols);
}

#[test]
fn pictures_in_rows_and_under_a_menu() {
    let mut h = H::new("pics", &["d/", "a.txt", "b.txt"]);
    h.icons(Mode::Kitty);
    let out = String::from_utf8(h.app.icons.before()).unwrap();
    assert_eq!(out.matches("a=T").count(), 2, "each picture goes once");
    assert!(h.screen().contains("\u{10EEEE}\u{305}\u{30D}"));
    h.press(KeyCode::Down);
    assert!(h.app.icons.before().is_empty());

    h.icons(Mode::Sixel);
    assert!(h.app.icons.moved());
    assert_eq!(String::from_utf8(h.app.icons.after()).unwrap().matches("\x1bP0;1;0q").count(), 3);
    h.press(KeyCode::Down);
    assert!(!h.app.icons.moved(), "the cursor alone moves no picture");
    h.press(KeyCode::Char('v'));
    assert!(h.app.icons.moved());
    h.app.icons.after();
    h.pad(Action::Actions);
    let over = h.app.areas.over.unwrap();
    assert!(over.width > 0);
    h.app.icons.resized(None);
    assert!(h.app.icons.moved(), "all of it again in another size");
}

#[test]
fn the_console_shows_icons_of_its_own_font() {
    let mut h = H::new("vt", &["d/", "a.txt"]);
    h.icons(Mode::Console);
    let own = |s: &str| s.chars().filter(|c| (0xF000..0xF200).contains(&(*c as u32))).count();
    assert!(own(&h.screen()) >= 2, "{}", h.screen());
    h.press(KeyCode::Char('v'));
    assert!(own(&h.screen()) > 10, "{}", h.screen());
    let b = h.term.backend().buffer();
    assert!(b.content.iter().all(|c| !c.modifier.contains(ratatui::style::Modifier::BOLD)), "bold is another colour there");
    // The font fills up: what's on the screen gets its place again.
    let t = h.app.icons.tty.as_mut().unwrap();
    let junk: Vec<Vec<u8>> = (1..=512 - t.slots.glyphs.len()).map(|n| { let mut v = vec![0xA5; 16]; v[0] = n as u8; v[1] = (n >> 8) as u8; v }).collect();
    t.slots.place(&junk.iter().collect::<Vec<_>>()).unwrap();
    h.press(KeyCode::Char('+'));
    assert!(own(&h.screen()) > 10, "{}", h.screen());
    assert!(h.app.icons.tty.as_ref().unwrap().slots.glyphs.len() < 512);
}
