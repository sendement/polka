//! Offscreen renders of the main screens (wgpu). Not run by default:
//!   POLKA_SHOT_DIR=/tmp/shots POLKA_TEST_DIR=/some/dir cargo test -- --ignored
//! POLKA_SHOT_DIR, when set, receives PNGs to eyeball.

use std::path::PathBuf;

use egui_kittest::Harness;

use crate::app::App;
use crate::input::{Action, Input};

/// Tests run in parallel in one process; the one that changes process-wide
/// things (the language, the drive listing) runs on its own.
static GLOBALS: std::sync::RwLock<()> = std::sync::RwLock::new(());

fn harness(dir: PathBuf) -> Harness<'static, App> {
    harness_with(dir, [1100.0, 680.0], "")
}

/// `tag` gives a config of its own (one that leaves the others' alone).
fn harness_with(dir: PathBuf, size: [f32; 2], tag: &str) -> Harness<'static, App> {
    // Never touch the real config or gamepad from tests.
    let cfg = std::env::temp_dir().join(format!("polka-test-cfg-{}{tag}", std::process::id()));
    unsafe {
        std::env::set_var("XDG_CONFIG_HOME", &cfg);
        std::env::set_var("POLKA_NO_GAMEPAD", "1");
        std::env::set_var("XDG_CACHE_HOME", cfg.join("cache"));
        // The trash (and everything else in ~/.local/share) of their own.
        std::env::set_var("XDG_DATA_HOME", cfg.join("data"));
        let _ = std::fs::create_dir_all(cfg.join("data/Trash/files"));
        let _ = std::fs::create_dir_all(cfg.join("data/Trash/info"));
    }
    kde_test_theme(&cfg.join("data"));
    // Each test starts from the defaults: what another one saved (dual
    // mode, say) isn't its business. A tagged config is kept, for a test
    // that starts again on purpose.
    if tag.is_empty() {
        let _ = std::fs::remove_file(cfg.join("polka/config.toml"));
    }
    let mut h = Harness::builder()
        .with_size(size)
        .wgpu()
        .build_eframe(move |cc| {
            egui_extras::install_image_loaders(&cc.egui_ctx);
            crate::fonts::install(&cc.egui_ctx);
            App::new(cc.egui_ctx.clone(), Some(dir))
        });
    // The gamepad's hints always (tests press it through handle(), and
    // click with the mouse); pad_hints_screens sees to "while in use".
    h.state_mut().cfg.pad_hints = crate::config::PadHints::Always;
    // Menus the pad's (in the middle) whatever opened them;
    // menu_style_screens sees to the others.
    h.state_mut().cfg.menu_style = 1;
    h
}

fn settle(h: &mut Harness<'static, App>) {
    // Image loaders and archive listings finish on other threads.
    for _ in 0..12 {
        h.step();
        std::thread::sleep(std::time::Duration::from_millis(40));
    }
    // The Convert dialog looks at its files on another thread.
    for _ in 0..200 {
        match &h.state().overlay {
            Some(crate::app::Overlay::Convert(d)) if d.busy() => {
                h.step();
                std::thread::sleep(std::time::Duration::from_millis(25));
            }
            _ => break,
        }
    }
    h.step();
}

/// A group of tables' settings in the Convert dialog (the first group).
fn tb(d: &crate::convert_ui::ConvertDlg) -> &crate::convert_ui::TableSide {
    d.groups.iter().find_map(|g| g.table.as_ref()).expect("tables")
}

fn tbm(d: &mut crate::convert_ui::ConvertDlg) -> &mut crate::convert_ui::TableSide {
    d.groups.iter_mut().find_map(|g| g.table.as_mut()).expect("tables")
}

/// ○ until the settings close (from a category's items: out to the
/// categories, then shut).
fn close_settings(h: &mut Harness<'static, App>) {
    for _ in 0..2 {
        if matches!(h.state().overlay, Some(crate::app::Overlay::Settings(_))) {
            press(h, &[Action::Back]);
        }
    }
}

fn press(h: &mut Harness<'static, App>, actions: &[Action]) {
    for a in actions {
        h.state_mut().handle(Input::Press(*a));
        h.state_mut().handle(Input::Release(*a));
        h.step();
    }
    settle(h);
}

fn shot(h: &mut Harness<'static, App>, name: &str) {
    let img = h.render().expect("render");
    if let Some(dir) = std::env::var_os("POLKA_SHOT_DIR") {
        let dir = PathBuf::from(dir);
        std::fs::create_dir_all(&dir).unwrap();
        img.save(dir.join(format!("{name}.png"))).unwrap();
    }
}

#[test]
#[ignore]
fn screens() {
    let _shared = GLOBALS.read().unwrap_or_else(|e| e.into_inner());
    let dir = std::env::var_os("POLKA_TEST_DIR").map(PathBuf::from).expect("POLKA_TEST_DIR");
    let mut h = harness(dir);
    settle(&mut h);
    press(&mut h, &[Action::Down, Action::Down]);
    shot(&mut h, "01-list");

    press(&mut h, &[Action::Actions]);
    shot(&mut h, "02-actions");
    press(&mut h, &[Action::Back]);

    // Select two entries by holding Select while moving.
    h.state_mut().handle(Input::Press(Action::Select));
    h.state_mut().handle(Input::Press(Action::Down));
    h.state_mut().handle(Input::Release(Action::Select));
    settle(&mut h);
    assert_eq!(h.state().pane().selected.len(), 2);
    press(&mut h, &[Action::Back]);
    assert!(h.state().pane().selected.is_empty());

    h.state_mut().run(crate::app::Cmd::SetView(crate::config::ViewMode::Grid));
    settle(&mut h);
    shot(&mut h, "03-grid");
    h.state_mut().run(crate::app::Cmd::SetView(crate::config::ViewMode::List));

    press(&mut h, &[Action::Menu]);
    shot(&mut h, "04-menu");
    press(&mut h, &[Action::Back]);

    h.state_mut().run(crate::app::Cmd::Rename);
    settle(&mut h);
    shot(&mut h, "05-osk");
    press(&mut h, &[Action::Back]);

    // Dual pane; open the archive in the right pane.
    press(&mut h, &[Action::View]);
    let idx = h.state().pane().entries.iter().position(|e| e.name.ends_with(".tar.gz"));
    if let Some(i) = idx {
        h.state_mut().pane_mut().set_cursor(i);
        press(&mut h, &[Action::Accept]);
        assert!(h.state().pane().loc.is_archive());
        press(&mut h, &[Action::Accept]); // into the folder inside
    }
    shot(&mut h, "06-dual-archive");
    press(&mut h, &[Action::Left]);
    assert!(h.state().focus == crate::app::Focus::Sidebar);
    shot(&mut h, "07-sidebar");

    h.state_mut().run(crate::app::Cmd::Help);
    settle(&mut h);
    shot(&mut h, "08-help");

    press(&mut h, &[Action::Back]);
    press(&mut h, &[Action::View]); // back to single pane

    features(&mut h);
}

fn osk_type(h: &mut Harness<'static, App>, text: &str) {
    if let Some(crate::app::Overlay::Osk(k)) = h.state_mut().overlay.as_mut() {
        k.text.clear();
        k.caret = 0;
        k.insert(text);
    }
    settle(h);
}

fn wait_jobs(h: &mut Harness<'static, App>) {
    for _ in 0..200 {
        settle(h);
        if h.state().jobs.is_empty() {
            return;
        }
    }
    panic!("jobs did not finish");
}

fn features(h: &mut Harness<'static, App>) {
    use crate::app::Cmd;
    let dir = std::fs::canonicalize(std::env::var_os("POLKA_TEST_DIR").unwrap()).unwrap();
    h.state_mut().overlay = None;
    h.state_mut().focus = crate::app::Focus::Panes;
    let cfg = h.state().cfg.clone();
    h.state_mut().pane_mut().navigate(crate::vfs::Location::Local(dir.clone()), None, &cfg);
    // A photo for thumbnails.
    image::RgbaImage::from_fn(300, 200, |x, y| image::Rgba([(x % 255) as u8, (y % 255) as u8, 160, 255]))
        .save(dir.join("photo.png"))
        .unwrap();
    h.state_mut().run(Cmd::SetView(crate::config::ViewMode::Grid));
    let cfg = h.state().cfg.clone();
    h.state_mut().pane_mut().reload(&cfg);
    settle(h);
    settle(h);
    shot(h, "09-thumbs-grid");
    h.state_mut().run(Cmd::SetView(crate::config::ViewMode::List));

    // Live filter.
    h.state_mut().run(Cmd::Filter);
    osk_type(h, "o");
    shot(h, "10-filter-live");
    h.state_mut().osk_submit();
    settle(h);
    assert!(h.state().pane().entries.iter().all(|e| e.name.to_lowercase().contains('o')));
    press(h, &[Action::Back]);
    assert!(h.state().pane().filter.is_none());

    // Conflict prompt: copy note.txt into folder twice.
    let i = h.state().pane().entries.iter().position(|e| e.name == "note.txt").unwrap();
    h.state_mut().pane_mut().set_cursor(i);
    h.state_mut().run(Cmd::Copy);
    let f = h.state().pane().entries.iter().position(|e| e.name == "folder").unwrap();
    h.state_mut().pane_mut().set_cursor(f);
    press(h, &[Action::Accept]);
    h.state_mut().run(Cmd::Paste);
    wait_jobs(h);
    h.state_mut().run(Cmd::Paste);
    settle(h);
    shot(h, "11-conflict");
    assert!(matches!(h.state().overlay, Some(crate::app::Overlay::Menu(_))));
    press(h, &[Action::Accept]); // keep both
    wait_jobs(h);
    let names: Vec<_> = h.state().pane().entries.iter().map(|e| e.name.clone()).collect();
    assert!(names.contains(&"note (2).txt".to_string()), "{names:?}");
    press(h, &[Action::Back]);

    // Paste into an archive, then rename inside it.
    let a = h.state().pane().entries.iter().position(|e| e.name == "code.tar.gz").unwrap();
    h.state_mut().pane_mut().set_cursor(a);
    press(h, &[Action::Accept]);
    h.state_mut().run(Cmd::Paste);
    wait_jobs(h);
    let names: Vec<_> = h.state().pane().entries.iter().map(|e| e.name.clone()).collect();
    assert!(names.contains(&"note.txt".to_string()), "{names:?}");
    let n = names.iter().position(|e| e == "note.txt").unwrap();
    h.state_mut().pane_mut().set_cursor(n);
    h.state_mut().run(Cmd::Rename);
    osk_type(h, "renamed.txt");
    h.state_mut().osk_submit();
    wait_jobs(h);
    shot(h, "12-archive-edited");
    let names: Vec<_> = h.state().pane().entries.iter().map(|e| e.name.clone()).collect();
    assert!(names.contains(&"renamed.txt".to_string()), "{names:?}");
    assert_eq!(h.state().pane().current().map(|e| e.name.as_str()), Some("renamed.txt"));
    press(h, &[Action::Back]);

    // Recursive search.
    h.state_mut().run(Cmd::Search);
    osk_type(h, "note");
    h.state_mut().osk_submit();
    settle(h);
    settle(h);
    shot(h, "13-search");
    let names: Vec<_> = h.state().pane().entries.iter().map(|e| e.name.clone()).collect();
    assert!(names.contains(&"folder/note.txt".to_string()), "{names:?}");

    // Icon theme picker: browse, then apply one.
    h.state_mut().run(Cmd::IconThemes);
    let target = match &h.state().overlay {
        Some(crate::app::Overlay::Themes(t)) => t.items.iter().position(|(id, _)| id.as_deref() == Some("breeze")),
        _ => panic!("no theme picker"),
    };
    if let Some(Some(i)) = target.map(Some) {
        if let Some(crate::app::Overlay::Themes(t)) = h.state_mut().overlay.as_mut() {
            t.cursor = i;
        }
    }
    settle(h);
    settle(h);
    shot(h, "14-themes");
    // The picker must not grow while the cursor moves (it used to, every frame).
    let height = |h: &Harness<'static, App>| {
        let kind = h.state().overlay.as_ref().map(std::mem::discriminant);
        h.ctx.memory(|m| m.area_rect(egui::Id::new(("overlay", kind, None::<(String, usize)>)))).map(|r| r.height()).unwrap()
    };
    let before = height(h);
    for _ in 0..6 {
        press(h, &[Action::Down]);
    }
    press(h, &[Action::Up, Action::Up]);
    assert!((height(h) - before).abs() < 1.0, "picker grew: {before} -> {}", height(h));
    if let (Some(crate::app::Overlay::Themes(t)), Some(i)) = (h.state_mut().overlay.as_mut(), target) {
        t.cursor = i;
    }
    press(h, &[Action::Accept]);
    assert!(h.state().overlay.is_none());
    if target.is_some() {
        assert_eq!(h.state().cfg.icon_theme.as_deref(), Some("breeze"));
    }
    settle(h);
    shot(h, "15-theme-applied");

    submenus(h);
}

fn submenus(h: &mut Harness<'static, App>) {
    use crate::app::Overlay;
    let menu_depth = |h: &Harness<'static, App>| match &h.state().overlay {
        Some(Overlay::Menu(m)) => Some(m.depth()),
        _ => None,
    };
    press(h, &[Action::Menu]);
    let view = match &h.state().overlay {
        Some(Overlay::Menu(m)) => m.items.iter().position(|i| matches!(i.cmd, crate::app::Cmd::Submenu(crate::app::SubMenu::View))).unwrap(),
        _ => panic!("no menu"),
    };
    if let Some(Overlay::Menu(m)) = h.state_mut().overlay.as_mut() {
        m.cursor = view;
    }
    press(h, &[Action::Right]);
    assert_eq!(menu_depth(h), Some(1));
    // List is first, Grid second: toggling keeps the submenu open.
    let was = h.state().cfg.view;
    press(h, &[Action::Down, Action::Accept]);
    assert_eq!(h.state().cfg.view, crate::config::ViewMode::Grid, "was {was:?}");
    assert_eq!(menu_depth(h), Some(1));
    shot(h, "16-submenu");
    press(h, &[Action::Left]);
    assert_eq!(menu_depth(h), Some(0));
    press(h, &[Action::Back]);
    assert_eq!(menu_depth(h), None);

    settings(h);
}

fn settings(h: &mut Harness<'static, App>) {
    use crate::app::{Cmd, Overlay, row};
    h.state_mut().run(Cmd::Settings);
    settle(h);
    // ✕ into Look; → over the swatches previews colours immediately.
    press(h, &[Action::Accept, Action::Right, Action::Right]);
    assert_eq!(h.state().cfg.accent, crate::config::ACCENT_PRESETS[2]);
    shot(h, "17-settings");
    // Mix and save a colour from the "+" tile.
    let add = crate::app::swatches(&h.state().cfg).len();
    if let Some(Overlay::Settings(st)) = h.state_mut().overlay.as_mut() {
        st.swatch = add;
    }
    press(h, &[Action::Accept]);
    assert!(matches!(&h.state().overlay, Some(Overlay::Settings(st)) if st.editor.is_some()));
    press(h, &[Action::Right, Action::Right, Action::Down, Action::Right]);
    shot(h, "18-color-editor");
    press(h, &[Action::Down, Action::Down, Action::Accept]); // to Save
    assert_eq!(h.state().cfg.custom_colors.len(), 1);
    assert_eq!(h.state().cfg.accent, Some(h.state().cfg.custom_colors[0]));
    // Y deletes the saved colour under the cursor.
    press(h, &[Action::Actions]);
    assert!(h.state().cfg.custom_colors.is_empty());
    // Icon sizes.
    let before = h.state().cfg.list_icon;
    if let Some(Overlay::Settings(st)) = h.state_mut().overlay.as_mut() {
        st.go_to_row(row::LIST_ICON);
    }
    press(h, &[Action::Right, Action::Right, Action::Right, Action::Right]);
    assert_eq!(h.state().cfg.list_icon, before + 8.0);
    close_settings(h);
    assert!(h.state().overlay.is_none());
    shot(h, "19-big-list-icons");

    // (Dual mode is still on here: the right side has a tab of its own.)
    let before = h.state().tabs.len();
    h.state_mut().run(Cmd::NewTab);
    h.state_mut().run(Cmd::NewTab);
    settle(h);
    shot(h, "20-tabs");
    assert_eq!(h.state().tabs.len(), before + 2);

    pin_icons(h);
}

fn pin_icons(h: &mut Harness<'static, App>) {
    use crate::app::{Cmd, Overlay};
    let dir = std::fs::canonicalize(std::env::var_os("POLKA_TEST_DIR").unwrap()).unwrap().join("folder");
    h.state_mut().run(Cmd::Pin(dir.clone()));
    h.state_mut().run(Cmd::SetIconTheme(Some("Papirus-Dark".into())));
    h.state_mut().run(Cmd::Settings);
    settle(h);
    shot(h, "21-settings-padding");
    press(h, &[Action::Back]);
    h.state_mut().run(Cmd::ChooseIcon(dir.clone()));
    let groups = match &h.state().overlay {
        Some(Overlay::IconPicker(p)) => p.groups.len(),
        _ => panic!("no picker"),
    };
    assert!(groups > 1, "Papirus should have colour groups");
    press(h, &[Action::NextTab, Action::NextTab]);
    for _ in 0..7 {
        press(h, &[Action::Down]);
    }
    settle(h);
    shot(h, "22-icon-picker");
    let chosen = match &h.state().overlay {
        Some(Overlay::IconPicker(p)) => {
            // The cursor row must be scrolled into view.
            assert!(p.scroll_y > 0.0, "grid did not scroll to the cursor");
            p.names()[p.cursor].clone()
        }
        _ => unreachable!(),
    };
    press(h, &[Action::Accept]);
    assert_eq!(h.state().cfg.pinned_icons.get(&dir.to_string_lossy().into_owned()), Some(&chosen));
    settle(h);
    shot(h, "23-pinned-icon");

    // Own picture: the photo from earlier becomes the pinned folder's icon.
    // From the icon picker: △ → browse the panes, ✕ on a picture picks it.
    let back = h.state().pane().loc.clone();
    h.state_mut().run(Cmd::ChooseIcon(dir.clone()));
    press(h, &[Action::Actions]);
    assert!(h.state().icon_pick.is_some() && h.state().overlay.is_none());
    let cfg = h.state().cfg.clone();
    h.state_mut().pane_mut().navigate(crate::vfs::Location::Local(dir.parent().unwrap().to_path_buf()), None, &cfg);
    settle(h);
    shot(h, "24a-pick-picture");
    let i = h.state().pane().entries.iter().position(|e| e.name == "photo.png").unwrap();
    h.state_mut().pane_mut().set_cursor(i);
    press(h, &[Action::Accept]);
    assert!(h.state().icon_pick.is_none());
    assert_eq!(h.state().pane().loc, back, "pane goes back after picking");
    let stored = h.state().cfg.pinned_icons.get(&dir.to_string_lossy().into_owned()).cloned().unwrap();
    assert!(stored.starts_with('/') && std::path::Path::new(&stored).exists(), "{stored}");
    settle(h);
    shot(h, "24-pinned-photo-icon");

    range_selection(h);
    closing_tabs(h);
    passwords(h);
    compress_dialog(h);
    volumes(h);
    viewer(h);
    editing(h);
    replacing(h);
    folding_and_locks(h);
    templates(h);
    cursors(h);
    music(h);
    video(h);
}

fn closing_tabs(h: &mut Harness<'static, App>) {
    use crate::app::Cmd;
    // Single pane: down to one tab dual mode couldn't stay anyway.
    if h.state().cfg.dual {
        h.state_mut().run(Cmd::ToggleDual);
    }
    while h.state().tabs.len() < 3 {
        h.state_mut().run(Cmd::NewTab);
    }
    h.state_mut().tab = 1;
    h.state_mut().run(Cmd::CloseTabAt(1)); // current: its right neighbour takes over
    assert_eq!((h.state().tabs.len(), h.state().tab), (2, 1));
    h.state_mut().run(Cmd::CloseTabAt(0)); // left of current: current shifts
    assert_eq!((h.state().tabs.len(), h.state().tab), (1, 0));
    h.state_mut().run(Cmd::CloseTabAt(0)); // never the last one
    assert_eq!(h.state().tabs.len(), 1);
    settle(h);
}

fn type_and_submit(h: &mut Harness<'static, App>, text: &str) {
    osk_type(h, text);
    h.state_mut().osk_submit();
    settle(h);
}

fn passwords(h: &mut Harness<'static, App>) {
    use crate::app::{Cmd, Osk, OskPurpose, Overlay};
    if std::process::Command::new("7z").arg("i").output().is_err() {
        return;
    }
    let dir = std::fs::canonicalize(std::env::var_os("POLKA_TEST_DIR").unwrap()).unwrap();
    let work = dir.join("pw");
    std::fs::create_dir_all(work.join("secret")).unwrap();
    std::fs::write(work.join("secret/a.txt"), "hidden text").unwrap();
    for (name, args) in [("locked.zip", vec!["-tzip", "-pqwe", "-mem=AES256"]), ("names.7z", vec!["-pqwe", "-mhe=on"])] {
        let ok = std::process::Command::new("7z").arg("a").args(&args).arg(dir.join(name)).arg("secret").current_dir(&work).stdout(std::process::Stdio::null()).status().unwrap().success();
        assert!(ok);
    }
    let cfg = h.state().cfg.clone();
    h.state_mut().overlay = None;
    h.state_mut().pane_mut().navigate(crate::vfs::Location::Local(dir.clone()), None, &cfg);
    h.state_mut().pane_mut().reload(&cfg); // the archives were made after the last listing
    let i = h.state().pane().entries.iter().position(|e| e.name == "locked.zip").unwrap();
    h.state_mut().pane_mut().set_cursor(i);
    let is_pw_prompt = |h: &Harness<'static, App>| matches!(&h.state().overlay, Some(Overlay::Osk(Osk { purpose: OskPurpose::Password { .. }, secret: true, .. })));

    // Extract: asks, a wrong password asks again, the right one extracts.
    h.state_mut().run(Cmd::ExtractHere);
    wait_jobs(h);
    assert!(is_pw_prompt(h), "no password prompt");
    osk_type(h, "qwx");
    shot(h, "26-password");
    h.state_mut().osk_submit();
    wait_jobs(h);
    assert!(is_pw_prompt(h), "wrong password not asked again");
    let title = match &h.state().overlay {
        Some(Overlay::Osk(k)) => k.title.clone(),
        _ => unreachable!(),
    };
    assert!(title.contains(crate::i18n::tr("Wrong password")), "{title}");
    type_and_submit(h, "qwe");
    wait_jobs(h);
    assert!(h.state().overlay.is_none());
    assert_eq!(std::fs::read_to_string(dir.join("secret/a.txt")).unwrap(), "hidden text");

    // 7z with encrypted names: browsing asks first, then lists.
    h.state_mut().pane_mut().navigate(crate::vfs::Location::Archive { archive: dir.join("names.7z"), inner: String::new() }, None, &cfg);
    for _ in 0..50 {
        settle(h);
        if is_pw_prompt(h) {
            break;
        }
    }
    assert!(is_pw_prompt(h), "listing did not ask for a password");
    type_and_submit(h, "qwe");
    for _ in 0..50 {
        settle(h);
        if h.state().pane().loading.is_none() {
            break;
        }
    }
    let names: Vec<_> = h.state().pane().entries.iter().map(|e| e.name.clone()).collect();
    assert_eq!(names, ["secret"]);
    shot(h, "27-7z-unlocked");
}

fn range_selection(h: &mut Harness<'static, App>) {
    use crate::app::Cmd;
    let dir = std::fs::canonicalize(std::env::var_os("POLKA_TEST_DIR").unwrap()).unwrap();
    let cfg = h.state().cfg.clone();
    h.state_mut().run(Cmd::SetView(crate::config::ViewMode::List));
    h.state_mut().pane_mut().navigate(crate::vfs::Location::Local(dir), None, &cfg);
    h.state_mut().focus = crate::app::Focus::Panes;
    let p = h.state_mut().pane_mut();
    p.selected.clear();
    p.set_cursor(2);
    let names = |h: &Harness<'static, App>| -> Vec<usize> {
        let p = h.state().pane();
        let mut v: Vec<usize> = p.entries.iter().enumerate().filter(|(_, e)| p.selected.contains(&e.name)).map(|(i, _)| i).collect();
        v.sort();
        v
    };
    h.state_mut().handle(Input::Press(Action::Select));
    press(h, &[Action::Down, Action::Down]);
    assert_eq!(names(h), [2, 3, 4]);
    // Going back gives items their old state, past the anchor selects upwards.
    press(h, &[Action::Up]);
    assert_eq!(names(h), [2, 3]);
    press(h, &[Action::Up, Action::Up]);
    assert_eq!(names(h), [1, 2]);
    // Arrows stay in this pane while selecting.
    press(h, &[Action::Left]);
    assert!(h.state().focus == crate::app::Focus::Panes);
    h.state_mut().handle(Input::Release(Action::Select));
    // Deselecting with a range: start on a selected item.
    h.state_mut().pane_mut().set_cursor(2);
    h.state_mut().handle(Input::Press(Action::Select));
    press(h, &[Action::Up]);
    h.state_mut().handle(Input::Release(Action::Select));
    assert!(names(h).is_empty());
    shot(h, "25-after-range");
}

fn compress_dialog(h: &mut Harness<'static, App>) {
    use crate::app::{crow, Cmd, Overlay};
    use crate::ops::{ArchiveFormat, Level, Method};
    let dir = std::fs::canonicalize(std::env::var_os("POLKA_TEST_DIR").unwrap()).unwrap();
    let cfg = h.state().cfg.clone();
    h.state_mut().overlay = None;
    h.state_mut().pane_mut().navigate(crate::vfs::Location::Local(dir.join("pw")), None, &cfg);
    h.state_mut().pane_mut().reload(&cfg);
    let i = h.state().pane().entries.iter().position(|e| e.name == "secret").unwrap();
    h.state_mut().pane_mut().set_cursor(i);
    h.state_mut().run(Cmd::CompressAsk);
    settle(h);
    shot(h, "28-compress-default");
    let dlg = |h: &Harness<'static, App>| match &h.state().overlay {
        Some(Overlay::Compress(d)) => (d.row, d.opts.clone()),
        _ => panic!("archive dialog closed"),
    };
    assert_eq!(dlg(h).0, crow::CREATE);
    // Up skips "encrypt names" (no password yet) and lands on the password.
    press(h, &[Action::Up]);
    assert_eq!(dlg(h).0, crow::PASSWORD);
    press(h, &[Action::Up, Action::Right, Action::Up, Action::Right, Action::Up, Action::Right]);
    let (row, o) = dlg(h);
    assert_eq!((row, o.split, o.level, o.method), (crow::METHOD, Some(10 * 1024 * 1024), Level::Max, Method::Bzip2));
    let seven = crate::ops::have_7z();
    press(h, &[Action::Up, Action::Right]);
    assert_eq!(dlg(h).1.format, if seven { ArchiveFormat::SevenZ } else { ArchiveFormat::TarZst });
    if !seven {
        return;
    }
    // Password: entered twice; a mismatch keeps none.
    press(h, &[Action::Down, Action::Down, Action::Down, Action::Down, Action::Accept]);
    type_and_submit(h, "one");
    type_and_submit(h, "two");
    assert_eq!(dlg(h).1.password, None);
    press(h, &[Action::Accept]);
    type_and_submit(h, "s3cret pw");
    shot(h, "29-compress-confirm");
    type_and_submit(h, "s3cret pw");
    assert_eq!(dlg(h).1.password.as_deref(), Some("s3cret pw"));
    press(h, &[Action::Down, Action::Accept]); // encrypt names
    assert!(dlg(h).1.encrypt_names);
    shot(h, "30-compress-7z");
    press(h, &[Action::Menu]);
    wait_jobs(h);
    let out = dir.join("pw/secret.7z");
    assert!(out.exists(), "no archive");
    crate::vfs::set_password(&out, "s3cret pw");
    let idx = crate::vfs::archive_index(&out).unwrap();
    assert!(idx.dirs["secret"].iter().any(|e| e.name == "a.txt"));
    // The settings are remembered, the password is not.
    h.state_mut().run(Cmd::CompressAsk);
    let (_, o) = dlg(h);
    assert_eq!((o.format, o.method, o.level, o.password), (ArchiveFormat::SevenZ, Method::Bzip2, Level::Max, None));
    press(h, &[Action::Back]);
    assert!(h.state().overlay.is_none());
}

fn volumes(h: &mut Harness<'static, App>) {
    use crate::app::Cmd;
    use crate::ops::{ArchiveFormat, CompressOpts};
    use crate::vfs::Location;
    let dir = std::fs::canonicalize(std::env::var_os("POLKA_TEST_DIR").unwrap()).unwrap();
    let work = dir.join("vols");
    std::fs::create_dir_all(work.join("pack/sub")).unwrap();
    let mut x = 0x1234_5678_9abc_def1u64;
    let noise: Vec<u8> = (0..200_000)
        .map(|_| {
            x ^= x << 13;
            x ^= x >> 7;
            x ^= x << 17;
            (x >> 24) as u8
        })
        .collect();
    std::fs::write(work.join("pack/sub/noise.bin"), &noise).unwrap();
    std::fs::write(work.join("pack/readme.txt"), "volumes").unwrap();
    let job = crate::ops::spawn(
        crate::ops::Op::Compress { sources: vec![work.join("pack")], out: work.join("pack.zip"), opts: CompressOpts { split: Some(64 * 1024), ..CompressOpts::new(ArchiveFormat::Zip) } },
        || {},
    );
    while job.finished_at.lock().unwrap().is_none() {
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    std::fs::write(work.join("notes.txt"), "x").unwrap();
    if let Some(rar) = std::env::var_os("POLKA_RAR_VOLUMES") {
        for e in std::fs::read_dir(rar).unwrap().flatten() {
            std::fs::copy(e.path(), work.join(e.file_name())).unwrap();
        }
    }
    // Volumes one by one first; folding is checked further down.
    h.state_mut().cfg.collapse_volumes = false;
    let cfg = h.state().cfg.clone();
    h.state_mut().overlay = None;
    h.state_mut().run(Cmd::SetView(crate::config::ViewMode::List));
    let cfg2 = h.state().cfg.clone();
    h.state_mut().pane_mut().navigate(Location::Local(work.clone()), None, &cfg2);
    settle(h);
    let pos = |h: &Harness<'static, App>, n: &str| h.state().pane().entries.iter().position(|e| e.name == n).unwrap();
    let i = pos(h, "pack.zip.002");
    h.state_mut().pane_mut().set_cursor(i);
    settle(h);
    let m = h.state().pane().volumes.get("pack.zip.002").cloned().expect("volume group");
    assert_eq!((m.index, m.count, m.archive.as_str()), (1, 4, "pack.zip"));
    shot(h, "31-volumes-list");
    if h.state().pane().volumes.contains_key("multi.part2.rar") {
        // The mouse over another set takes the highlight over from the cursor.
        let row = h.state().pane().entries.iter().position(|e| e.name == "multi.part2.rar").unwrap();
        assert_eq!(row, 2, "layout changed; adjust the hover point");
        h.hover_at(egui::pos2(320.0, 218.0));
        settle(h);
        let key = h.state().pane().volumes["multi.part2.rar"].key.clone();
        assert_eq!(h.state().pane().hover_volume.as_ref(), Some(&key));
        shot(h, "31b-volumes-hover");
        h.hover_at(egui::pos2(1000.0, 600.0));
        settle(h);
    }
    if h.state().pane().volumes.contains_key("multi.part1.rar") {
        let i = pos(h, "multi.part3.rar");
        h.state_mut().pane_mut().set_cursor(i);
        h.state_mut().run(Cmd::SetView(crate::config::ViewMode::Grid));
        settle(h);
        shot(h, "32-volumes-grid");
        // Into the RAR set from its third volume.
        press(h, &[Action::Accept]);
        settle(h);
        match &h.state().pane().loc {
            Location::Archive { archive, .. } => assert!(archive.ends_with("multi.part1.rar")),
            l => panic!("{l:?}"),
        }
        assert!(!h.state().pane().entries.is_empty());
        press(h, &[Action::Back]);
        h.state_mut().run(Cmd::SetView(crate::config::ViewMode::List));
    }
    let _ = cfg;
    // Into the split zip from its second volume.
    let i = pos(h, "pack.zip.002");
    h.state_mut().pane_mut().set_cursor(i);
    press(h, &[Action::Accept]);
    settle(h);
    let names: Vec<_> = h.state().pane().entries.iter().map(|e| e.name.clone()).collect();
    assert_eq!(names, ["pack"]);
    press(h, &[Action::Accept]);
    shot(h, "33-inside-split");
    // Delete inside: the archive is cut again into fewer volumes.
    h.state_mut().run(Cmd::DeleteInArchive { archive: work.join("pack.zip.001"), inners: vec!["pack/sub".into()] });
    wait_jobs(h);
    assert!(!work.join("pack.zip.003").exists(), "volumes were not re-cut");
    press(h, &[Action::Back, Action::Back]);
    settle(h);
    assert!(h.state().pane().entries.iter().all(|e| e.name != "pack.zip.002"));
    // Extract from a volume.
    let i = pos(h, "pack.zip.001");
    h.state_mut().pane_mut().set_cursor(i);
    h.state_mut().run(Cmd::ExtractHere);
    wait_jobs(h);
    // "pack" exists already (the source), so it lands as "pack (2)".
    assert_eq!(std::fs::read_to_string(work.join("pack (2)/readme.txt")).unwrap(), "volumes");
}

fn viewer(h: &mut Harness<'static, App>) {
    use crate::app::{Cmd, Overlay};
    use crate::vfs::Location;
    use crate::viewer::Content;
    let dir = std::fs::canonicalize(std::env::var_os("POLKA_TEST_DIR").unwrap()).unwrap();
    let work = dir.join("view");
    std::fs::create_dir_all(&work).unwrap();
    std::fs::copy(concat!(env!("CARGO_MANIFEST_DIR"), "/crates/core/src/textdoc.rs"), work.join("text.rs")).unwrap();
    std::fs::write(
        work.join("README.md"),
        "# Polka\n\nФайловый менеджер для **геймпада**, с [ссылкой](https://example.org) и [переходом](#установка).\n\n> [!NOTE]\n> Работает с *DualSense* и Xbox.\n\n![пример](a-red.png)\n\n## Возможности\n\n- [x] архивы\n- [ ] видео\n  1. вложенный\n  2. список\n\n| Кнопка | Действие |\n|:--|--:|\n| A | Открыть |\n| B | Назад |\n\n```rust\nfn main() {\n    println!(\"hi\");\n}\n```\n\n---\n\n## Установка\n\n- пункт\n- `код`\n",
    )
    .unwrap();
    for (name, w, hgt, c) in [("a-red.png", 640u32, 400u32, [200u8, 60, 60]), ("b-wide.png", 9000, 300, [60, 160, 90]), ("c-blue.png", 300, 500, [50, 90, 210])] {
        image::RgbaImage::from_fn(w, hgt, |x, y| {
            let k = ((x / 40 + y / 40) % 2) as u8 * 40;
            image::Rgba([c[0].saturating_sub(k), c[1].saturating_sub(k), c[2], 255])
        })
        .save(work.join(name))
        .unwrap();
    }
    std::fs::write(
        work.join("d-logo.svg"),
        r##"<svg xmlns="http://www.w3.org/2000/svg" width="200" height="120"><rect width="200" height="120" rx="20" fill="#3584e4"/><circle cx="60" cy="60" r="35" fill="#f6d32d"/></svg>"##,
    )
    .unwrap();
    {
        use image::codecs::gif::GifEncoder;
        let f = std::fs::File::create(work.join("e-anim.gif")).unwrap();
        let mut enc = GifEncoder::new(f);
        for c in [[220u8, 50, 50, 255], [50, 200, 80, 255]] {
            let frame = image::Frame::from_parts(image::RgbaImage::from_pixel(120, 80, image::Rgba(c)), 0, 0, image::Delay::from_numer_denom_ms(200, 1));
            enc.encode_frame(frame).unwrap();
        }
    }
    assert!(crate::viewer::kind(&dir.join("ail-cli.desktop"), "ail-cli.desktop").is_none() || !dir.join("ail-cli.desktop").exists());
    assert!(crate::viewer::kind(&dir.join("code.tar.gz"), "code.tar.gz").is_none());
    let cfg = h.state().cfg.clone();
    h.state_mut().overlay = None;
    h.state_mut().focus = crate::app::Focus::Panes;
    h.state_mut().run(Cmd::SetView(crate::config::ViewMode::List));
    h.state_mut().pane_mut().navigate(Location::Local(work.clone()), None, &cfg);
    settle(h);
    let open = |h: &mut Harness<'static, App>, name: &str| {
        let i = h.state().pane().entries.iter().position(|e| e.name == name).unwrap_or_else(|| panic!("{name} not in {:?} at {:?} tab {} of {} dual {}", h.state().pane().entries.iter().map(|e| e.name.clone()).collect::<Vec<_>>(), h.state().pane().loc, h.state().tab, h.state().tabs.len(), h.state().cfg.dual));
        h.state_mut().pane_mut().set_cursor(i);
        press(h, &[Action::Accept]);
        for _ in 0..30 {
            settle(h);
            let ready = match h.state().cur_tab().viewer.as_ref().map(|v| &v.content) {
                Some(Content::Text(t)) => t.doc.lang.is_none() || t.doc.highlighted,
                Some(Content::Image(im)) => im.pic.pixels.is_some() || im.pic.error.is_some(),
                _ => false,
            };
            if ready {
                break;
            }
        }
        settle(h);
    };
    let text_scroll = |h: &Harness<'static, App>| match h.state().cur_tab().viewer.as_ref().map(|v| &v.content) {
        Some(Content::Text(t)) => t.scroll,
        _ => panic!("no text viewer"),
    };

    // Code with highlighting.
    open(h, "text.rs");
    assert!(h.state().cur_tab().viewer.is_some(), "viewer did not open");
    shot(h, "34-text-viewer");
    press(h, &[Action::Down, Action::Down, Action::Down, Action::RightTrigger]);
    assert!(text_scroll(h).y > 0.0, "did not scroll");
    // Settings beside the file: theme, font size, wrapping.
    press(h, &[Action::Menu]);
    assert!(matches!(h.state().overlay, Some(Overlay::ViewerSettings(_))));
    press(h, &[Action::Right]);
    assert_eq!(h.state().cfg.viewer.theme, "One Dark");
    press(h, &[Action::Down, Action::Right]);
    let font = h.state().cfg.viewer.font.clone();
    press(h, &[Action::Down, Action::Right, Action::Right]);
    assert_eq!(h.state().cfg.viewer.font_size, 17.0);
    shot(h, "35-viewer-settings");
    press(h, &[Action::Down, Action::Accept]);
    assert!(!h.state().cfg.viewer.wrap);
    press(h, &[Action::Back]);
    press(h, &[Action::Right, Action::Right]);
    assert!(text_scroll(h).x > 0.0, "no sideways scroll without wrapping");
    shot(h, "36-text-nowrap");
    eprintln!("viewer font picked: {font:?}");
    // Back to the list, on the same file.
    press(h, &[Action::Back]);
    assert!(h.state().cur_tab().viewer.is_none());
    assert_eq!(h.state().pane().current().unwrap().name, "text.rs");
    h.state_mut().cfg.viewer.wrap = true;

    open(h, "README.md");
    shot(h, "37-markdown");
    press(h, &[Action::Back]);

    // Pictures: ←/→ walks the folder, L2/R2 zoom, ✕ 1:1.
    open(h, "a-red.png");
    shot(h, "38-image");
    press(h, &[Action::Right]);
    for _ in 0..30 {
        settle(h);
        if let Some(Content::Image(im)) = h.state().cur_tab().viewer.as_ref().map(|v| &v.content) {
            if im.pic.pixels.is_some() {
                break;
            }
        }
    }
    let (full, scale, actual) = match h.state().cur_tab().viewer.as_ref().map(|v| &v.content) {
        Some(Content::Image(im)) => (im.pic.full, im.scale(), im.actual),
        _ => panic!("no image viewer"),
    };
    assert_eq!(full, Some([9000, 300]), "wide picture");
    assert!(actual > 1.0, "huge picture should be scaled down into the texture: {actual}");
    assert_eq!(h.state().pane().current().unwrap().name, "b-wide.png", "pane cursor follows");
    shot(h, "39-image-wide");
    press(h, &[Action::RightTrigger, Action::RightTrigger]);
    let zoomed = match h.state().cur_tab().viewer.as_ref().map(|v| &v.content) {
        Some(Content::Image(im)) => im.scale(),
        _ => unreachable!(),
    };
    assert!(zoomed > scale * 1.5);
    press(h, &[Action::Accept]);
    let pct = match h.state().cur_tab().viewer.as_ref().map(|v| &v.content) {
        Some(Content::Image(im)) => im.scale() / im.actual,
        _ => unreachable!(),
    };
    assert!((pct - 1.0).abs() < 1e-3, "✕ should show 1:1, got {pct}");
    shot(h, "40-image-actual");
    press(h, &[Action::Actions]);
    assert!(matches!(h.state().overlay, Some(Overlay::Menu(_))));
    shot(h, "41-viewer-actions");
    press(h, &[Action::Back, Action::Back]);
    // SVG and GIF go through egui's loaders.
    for name in ["d-logo.svg", "e-anim.gif"] {
        open(h, name);
        for _ in 0..10 {
            settle(h);
        }
        match h.state().cur_tab().viewer.as_ref().map(|v| &v.content) {
            Some(Content::Image(im)) => assert!(im.pic.error.is_none() && im.pic.pixels.is_some(), "{name}"),
            _ => panic!("{name} not shown"),
        }
        shot(h, &format!("40b-{name}"));
        press(h, &[Action::Back]);
    }
    assert!(h.state().cur_tab().viewer.is_none());

    // A text file inside an archive.
    h.state_mut().pane_mut().navigate(Location::Archive { archive: dir.join("code.tar.gz"), inner: "src".into() }, None, &cfg);
    for _ in 0..20 {
        settle(h);
        if h.state().pane().loading.is_none() {
            break;
        }
    }
    open(h, "main.rs");
    for _ in 0..30 {
        if h.state().cur_tab().viewer.is_some() {
            break;
        }
        settle(h);
    }
    assert_eq!(h.state().cur_tab().viewer.as_ref().map(|v| v.name.as_str()), Some("main.rs"));
    // Dual mode: the viewer takes both panes.
    h.state_mut().run(Cmd::ToggleDual);
    settle(h);
    shot(h, "42-viewer-dual-archive");
    press(h, &[Action::Back]);
    h.state_mut().run(Cmd::ToggleDual);
    settle(h);
}

fn key(h: &mut Harness<'static, App>, key: egui::Key, modifiers: egui::Modifiers) {
    h.event(egui::Event::Key { key, physical_key: None, pressed: true, repeat: false, modifiers });
    h.step();
    h.event(egui::Event::Key { key, physical_key: None, pressed: false, repeat: false, modifiers });
    h.step();
}

fn type_text(h: &mut Harness<'static, App>, s: &str) {
    h.event(egui::Event::Text(s.into()));
    h.step();
}

fn editing(h: &mut Harness<'static, App>) {
    use crate::app::{Cmd, Overlay};
    use crate::vfs::Location;
    use crate::viewer::Content;
    use egui::{Key, Modifiers};
    let dir = std::fs::canonicalize(std::env::var_os("POLKA_TEST_DIR").unwrap()).unwrap();
    let work = dir.join("view");
    std::fs::write(work.join("notes.txt"), "first line\nfoo bar foo\nfood fork\n").unwrap();
    let cfg = h.state().cfg.clone();
    h.state_mut().overlay = None;
    h.state_mut().pane_mut().navigate(Location::Local(work.clone()), None, &cfg);
    settle(h);
    let open = |h: &mut Harness<'static, App>, name: &str| {
        let i = h.state().pane().entries.iter().position(|e| e.name == name).unwrap();
        h.state_mut().pane_mut().set_cursor(i);
        press(h, &[Action::Accept]);
        settle(h);
    };
    let text = |h: &mut Harness<'static, App>| -> (String, bool) {
        match h.state_mut().text_mut() {
            Some(t) => (t.doc.text.clone(), t.ed.dirty),
            None => panic!("no text viewer"),
        }
    };
    let ctrl = Modifiers::COMMAND;

    // Keyboard: type at the end of the first line, then save.
    open(h, "notes.txt");
    key(h, Key::End, Modifiers::NONE);
    type_text(h, "!");
    // A space typed on the keyboard stays (the key must not act as □).
    h.event(egui::Event::Key { key: Key::Space, physical_key: None, pressed: true, repeat: false, modifiers: Modifiers::NONE });
    h.event(egui::Event::Text(" ".into()));
    h.step();
    key(h, Key::Space, Modifiers::NONE);
    settle(h);
    assert_eq!(text(h).0, "first line! \nfoo bar foo\nfood fork\n", "space");
    key(h, Key::Backspace, Modifiers::NONE);
    assert_eq!(text(h), ("first line!\nfoo bar foo\nfood fork\n".into(), true));
    settle(h);
    shot(h, "43-edit-keyboard");
    // Search: words, then a regex.
    key(h, Key::F, ctrl);
    type_text(h, "foo");
    settle(h);
    let found = |h: &mut Harness<'static, App>| h.state_mut().text_mut().and_then(|t| t.ed.find.as_ref().map(|f| f.matches.len())).unwrap_or(0);
    assert_eq!(found(h), 3);
    key(h, Key::W, Modifiers::ALT);
    assert_eq!(found(h), 2);
    key(h, Key::Enter, Modifiers::NONE);
    shot(h, "44-find");
    key(h, Key::W, Modifiers::ALT);
    key(h, Key::R, Modifiers::ALT);
    for _ in 0..3 {
        key(h, Key::Backspace, Modifiers::NONE);
    }
    type_text(h, "fo+[dr]");
    assert_eq!(found(h), 2, "regex fo+[dr] in 'food fork'");
    key(h, Key::Escape, Modifiers::NONE);
    key(h, Key::Escape, Modifiers::NONE);
    assert!(h.state_mut().text_mut().unwrap().ed.find.is_none());
    key(h, Key::S, ctrl);
    settle(h);
    assert_eq!(std::fs::read_to_string(work.join("notes.txt")).unwrap(), "first line!\nfoo bar foo\nfood fork\n");
    assert!(!text(h).1);

    // Gamepad: ✕ edits, ✕ types on the OSK, □ erases, □ held selects.
    {
        // As if picking up the pad after the keyboard was put away.
        let t = h.state_mut().text_mut().unwrap();
        t.ed.caret = 0;
        t.ed.editing = false;
    }
    press(h, &[Action::Accept]);
    assert!(h.state().text_editing());
    press(h, &[Action::Down, Action::Accept]);
    assert!(matches!(h.state().overlay, Some(Overlay::Osk(_))));
    type_and_submit(h, "ab ");
    assert!(text(h).0.contains("\nab foo bar"), "{:?}", text(h).0);
    press(h, &[Action::Select]);
    h.state_mut().handle(Input::Release(Action::Select));
    assert!(text(h).0.contains("\nabfoo bar"), "{:?}", text(h).0);
    h.state_mut().handle(Input::Press(Action::Select));
    press(h, &[Action::Right, Action::Right, Action::Right]);
    h.state_mut().handle(Input::Release(Action::Select));
    assert_eq!(h.state_mut().text_mut().unwrap().selected_text().as_deref(), Some("foo"));
    press(h, &[Action::Actions]);
    shot(h, "45-edit-menu");
    press(h, &[Action::Back]);
    // Leaving with changes asks.
    press(h, &[Action::Back, Action::Back]);
    assert!(matches!(h.state().overlay, Some(Overlay::Menu(_))), "no unsaved-changes prompt");
    shot(h, "46-unsaved");
    press(h, &[Action::Down, Action::Accept]); // don't save
    assert!(h.state().cur_tab().viewer.is_none());
    assert_eq!(std::fs::read_to_string(work.join("notes.txt")).unwrap(), "first line!\nfoo bar foo\nfood fork\n");

    // Markdown: GitHub view by default, ⧉ flips to the source.
    open(h, "README.md");
    for _ in 0..5 {
        settle(h);
    }
    shot(h, "47-md-rendered");
    press(h, &[Action::Down, Action::Down, Action::Down]);
    settle(h);
    shot(h, "48-md-rendered-scrolled");
    press(h, &[Action::RightTrigger]);
    settle(h);
    shot(h, "48a-md-lists-table-code");
    h.state_mut().viewer_link("#установка".into());
    settle(h);
    shot(h, "48b-md-anchor");
    let (scroll, anchor) = {
        let t = h.state_mut().text_mut().unwrap();
        (t.md_scroll, t.anchors.get("установка").copied())
    };
    assert!(anchor.is_some_and(|a| a > 100.0 && (scroll - a).abs() < 60.0 || scroll > 100.0), "anchor {anchor:?} scroll {scroll}");
    press(h, &[Action::View]);
    assert!(!h.state().cfg.viewer.md_rendered);
    shot(h, "49-md-source");
    press(h, &[Action::View, Action::Back]);
    assert!(h.state().cfg.viewer.md_rendered);

    // A file inside an archive is saved back into it.
    h.state_mut().pane_mut().navigate(Location::Archive { archive: dir.join("code.tar.gz"), inner: "src".into() }, None, &cfg);
    for _ in 0..20 {
        settle(h);
        if h.state().pane().loading.is_none() {
            break;
        }
    }
    open(h, "fonts.rs");
    for _ in 0..30 {
        if h.state().cur_tab().viewer.is_some() {
            break;
        }
        settle(h);
    }
    assert!(matches!(h.state().cur_tab().viewer.as_ref().map(|v| &v.content), Some(Content::Text(_))));
    key(h, Key::Home, ctrl);
    type_text(h, "// edited in Polka\n");
    assert!(h.state_mut().text_mut().unwrap().ed.dirty);
    key(h, Key::S, ctrl);
    wait_jobs(h);
    let out = dir.join("x-fonts");
    std::fs::create_dir_all(&out).unwrap();
    crate::vfs::extract(&dir.join("code.tar.gz"), &["src/fonts.rs".into()], &out, |_| true).unwrap();
    assert!(std::fs::read_to_string(out.join("fonts.rs")).unwrap().starts_with("// edited in Polka\n"));
    assert!(!h.state_mut().text_mut().unwrap().ed.dirty);
    // ○ leaves editing first, then closes.
    press(h, &[Action::Back]);
    assert!(h.state().cur_tab().viewer.is_some());
    press(h, &[Action::Back]);
    assert!(h.state().cur_tab().viewer.is_none());
    let _ = Cmd::Nothing;
}

/// Pick a menu item by its label (opening submenus) with the gamepad.
fn menu_pick(h: &mut Harness<'static, App>, label: &str) {
    use crate::app::Overlay;
    let Some(Overlay::Menu(root)) = h.state_mut().overlay.as_mut() else { panic!("no menu") };
    let depth = root.depth();
    let m = root.at_depth_mut(depth);
    let i = m.items.iter().position(|it| it.label == label).unwrap_or_else(|| panic!("no {label:?} in {:?}", m.items.iter().map(|i| i.label.clone()).collect::<Vec<_>>()));
    m.cursor = i;
    press(h, &[Action::Accept]);
}

fn folding_and_locks(h: &mut Harness<'static, App>) {
    use crate::app::{Cmd, Overlay, row};
    use crate::vfs::Location;
    let dir = std::fs::canonicalize(std::env::var_os("POLKA_TEST_DIR").unwrap()).unwrap();
    let work = dir.join("vols");
    let cfg = h.state().cfg.clone();
    h.state_mut().overlay = None;
    h.state_mut().focus = crate::app::Focus::Panes;
    h.state_mut().run(Cmd::SetView(crate::config::ViewMode::List));
    // Settings: the new rows; folding switched on from there.
    h.state_mut().run(Cmd::Settings);
    // (Files: "open in Polka" first, the volumes under it.)
    if let Some(Overlay::Settings(st)) = h.state_mut().overlay.as_mut() {
        st.go_to_row(row::OPEN_IN);
    }
    settle(h);
    press(h, &[Action::Right, Action::Accept]); // pictures: off
    assert!(!h.state().cfg.open_images);
    press(h, &[Action::Accept]); // and on again
    press(h, &[Action::Right, Action::Accept]); // music: off
    assert!(!h.state().cfg.open_music);
    press(h, &[Action::Accept]); // and on again
    assert!(h.state().cfg.open_music);
    press(h, &[Action::Right, Action::Accept]); // video: off
    assert!(!h.state().cfg.open_videos);
    press(h, &[Action::Accept]); // and on again
    assert!(h.state().cfg.open_videos);
    // (Past Sidebar places.)
    press(h, &[Action::Down, Action::Down]);
    if h.state().cfg.collapse_volumes {
        press(h, &[Action::Accept]);
    }
    press(h, &[Action::Accept]);
    assert!(h.state().cfg.collapse_volumes);
    // Pictures from the internet (Viewer, last): on by default, ✕ flips it.
    if let Some(Overlay::Settings(st)) = h.state_mut().overlay.as_mut() {
        st.go_to_row(row::WEB_IMAGES);
    }
    settle(h);
    assert!(h.state().cfg.viewer.web_images);
    press(h, &[Action::Accept]);
    assert!(!h.state().cfg.viewer.web_images);
    press(h, &[Action::Accept]);
    assert!(h.state().cfg.viewer.web_images);
    shot(h, "50-settings-open-in");
    close_settings(h);
    // Pictures off: they go to the desktop app, and the menu offers Polka.
    h.state_mut().cfg.open_images = false;
    let png = dir.join("view/a-red.png");
    assert!(crate::viewer::kind_in(&png, "a-red.png", crate::viewer::OpenIn::from(&h.state().cfg)).is_none());
    h.state_mut().cfg.open_images = true;
    assert!(crate::viewer::kind_in(&png, "a-red.png", crate::viewer::OpenIn::from(&h.state().cfg)).is_some());

    // Folding: the RAR set and the split zip are one item each.
    h.state_mut().pane_mut().navigate(Location::Local(work.clone()), None, &cfg);
    let c2 = h.state().cfg.clone();
    h.state_mut().pane_mut().refilter_with(None, &c2);
    let i = h.state().pane().entries.iter().position(|e| e.name == "notes.txt").unwrap();
    h.state_mut().pane_mut().set_cursor(i);
    settle(h);
    let names = |h: &Harness<'static, App>| h.state().pane().entries.iter().map(|e| e.name.clone()).collect::<Vec<_>>();
    let n = names(h);
    assert!(n.contains(&"pack.zip.001".to_string()) && !n.iter().any(|x| x.starts_with("multi.part") && x != "multi.part1.rar"), "{n:?}");
    let folded = h.state().pane().collapsed.get("multi.part1.rar").map(|c| (c.0.archive.clone(), c.2.len()));
    if let Some(f) = &folded {
        assert_eq!(f.0, "multi.rar");
    }
    shot(h, "51-folded");
    // The cursor on a folded set opens it; moving away folds it again.
    let i = h.state().pane().entries.iter().position(|e| e.name == "pack.zip.001").unwrap();
    h.state_mut().pane_mut().set_cursor(i);
    settle(h);
    assert!(names(h).iter().any(|x| x == "pack.zip.001"));
    let open = h.state().pane().entries.iter().filter(|e| e.name.starts_with("pack.zip.")).count();
    assert!(open >= 1);
    shot(h, "52-unfolded");
    // Whole set as the target when folded: copy names.
    let i = h.state().pane().entries.iter().position(|e| e.name == "notes.txt").unwrap();
    h.state_mut().pane_mut().set_cursor(i);
    settle(h);
    if folded.is_some() {
        let head = h.state().pane().entries.iter().position(|e| e.name == "multi.part1.rar").unwrap();
        let name = h.state().pane().entries[head].name.clone();
        h.state_mut().pane_mut().selected.insert(name);
        let t = h.state().pane().targets();
        assert_eq!(t.len(), 4, "folded set selects all volumes: {:?}", t.iter().map(|e| &e.name).collect::<Vec<_>>());
        h.state_mut().pane_mut().selected.clear();
    }

    // Lock badges on password archives (made by `passwords`).
    h.state_mut().run(Cmd::SetView(crate::config::ViewMode::Grid));
    h.state_mut().pane_mut().navigate(Location::Local(dir.clone()), None, &cfg);
    for _ in 0..20 {
        settle(h);
        let ok = ["locked.zip", "names.7z"].iter().all(|n| {
            let p = dir.join(n);
            let t = std::fs::metadata(&p).ok().and_then(|m| m.modified().ok()).and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok()).map(|d| d.as_secs() as i64);
            t.and_then(|t| crate::locks::locked(&p, t)) == Some(true)
        });
        if ok {
            break;
        }
    }
    settle(h);
    shot(h, "53-lock-badges");
    h.state_mut().run(Cmd::SetView(crate::config::ViewMode::List));
}

fn templates(h: &mut Harness<'static, App>) {
    use crate::app::{Cmd, Overlay};
    use crate::vfs::Location;
    let dir = std::fs::canonicalize(std::env::var_os("POLKA_TEST_DIR").unwrap()).unwrap();
    let tmpl = dir.join("tmpl");
    std::fs::create_dir_all(tmpl.join("Код")).unwrap();
    std::fs::write(tmpl.join("Заметка.md"), "# Заметка\n").unwrap();
    std::fs::write(tmpl.join("Код/script.sh"), "#!/bin/sh\n").unwrap();
    // dirs reads the templates folder from user-dirs.dirs.
    let conf = std::path::PathBuf::from(std::env::var_os("XDG_CONFIG_HOME").unwrap());
    std::fs::create_dir_all(&conf).unwrap();
    std::fs::write(conf.join("user-dirs.dirs"), format!("XDG_TEMPLATES_DIR=\"{}\"\n", tmpl.display())).unwrap();
    let work = dir.join("made");
    std::fs::create_dir_all(&work).unwrap();
    let cfg = h.state().cfg.clone();
    h.state_mut().overlay = None;
    h.state_mut().pane_mut().navigate(Location::Local(work.clone()), None, &cfg);
    settle(h);
    press(h, &[Action::Menu]);
    menu_pick(h, crate::i18n::tr("New document"));
    shot(h, "54-templates-menu");
    menu_pick(h, "Заметка");
    let start = match &h.state().overlay {
        Some(Overlay::Osk(k)) => (k.string(), k.caret),
        _ => panic!("no name prompt"),
    };
    assert_eq!(start, ("Заметка.md".to_string(), 7), "caret before the extension");
    h.state_mut().osk_submit();
    settle(h);
    assert_eq!(std::fs::read_to_string(work.join("Заметка.md")).unwrap(), "# Заметка\n");
    assert_eq!(h.state().pane().current().unwrap().name, "Заметка.md");
    // A subfolder is a submenu; the empty file from △.
    press(h, &[Action::Menu]);
    menu_pick(h, crate::i18n::tr("New document"));
    menu_pick(h, "Код");
    menu_pick(h, "script");
    h.state_mut().osk_submit();
    settle(h);
    assert!(work.join("script.sh").exists());
    press(h, &[Action::Actions]);
    menu_pick(h, crate::i18n::tr("New document"));
    menu_pick(h, crate::i18n::tr("Empty file"));
    h.state_mut().osk_submit();
    settle(h);
    assert_eq!(std::fs::metadata(work.join(crate::i18n::tr("New file"))).unwrap().len(), 0);
    // Taken names get a number.
    h.state_mut().run(Cmd::NewFile(Some(tmpl.join("Заметка.md"))));
    assert!(matches!(&h.state().overlay, Some(Overlay::Osk(k)) if k.string() == "Заметка (2).md"));
    h.state_mut().overlay = None;
    // Inside an archive.
    h.state_mut().pane_mut().navigate(Location::Archive { archive: dir.join("code.tar.gz"), inner: "src".into() }, None, &cfg);
    for _ in 0..20 {
        settle(h);
        if h.state().pane().loading.is_none() {
            break;
        }
    }
    h.state_mut().run(Cmd::NewFile(Some(tmpl.join("Заметка.md"))));
    h.state_mut().osk_submit();
    wait_jobs(h);
    let out = dir.join("x-tmpl");
    std::fs::create_dir_all(&out).unwrap();
    crate::vfs::extract(&dir.join("code.tar.gz"), &["src/Заметка.md".into()], &out, |_| true).unwrap();
    assert_eq!(std::fs::read_to_string(out.join("Заметка.md")).unwrap(), "# Заметка\n");
}

fn cursors(h: &mut Harness<'static, App>) {
    use crate::app::Cmd;
    use crate::vfs::Location;
    use crate::viewer::Content;
    let src = std::path::Path::new("/usr/share/icons/Adwaita/cursors");
    if !src.is_dir() {
        return;
    }
    let dir = std::fs::canonicalize(std::env::var_os("POLKA_TEST_DIR").unwrap()).unwrap();
    let cur = dir.join("theme/cursors");
    std::fs::create_dir_all(&cur).unwrap();
    for n in ["left_ptr", "hand2", "watch", "text", "crosshair", "help"] {
        let _ = std::fs::copy(src.join(n), cur.join(n));
    }
    let cfg = h.state().cfg.clone();
    h.state_mut().overlay = None;
    h.state_mut().run(Cmd::SetView(crate::config::ViewMode::Grid));
    h.state_mut().pane_mut().navigate(Location::Local(cur.clone()), None, &cfg);
    for _ in 0..10 {
        settle(h);
    }
    shot(h, "55-cursor-thumbs");
    let i = h.state().pane().entries.iter().position(|e| e.name == "watch").unwrap();
    h.state_mut().pane_mut().set_cursor(i);
    press(h, &[Action::Accept]);
    settle(h);
    match h.state().cur_tab().viewer.as_ref().map(|v| &v.content) {
        Some(Content::Image(im)) => {
            assert!(im.pic.frames.len() > 1, "watch is animated");
            assert!(!im.pic.cursor_sizes.is_empty() && im.pic.hotspot.is_some());
            assert_eq!(im.siblings.len(), 6, "←/→ walk the cursors");
        }
        _ => panic!("cursor not shown"),
    }
    shot(h, "56-cursor-view");
    press(h, &[Action::Right]);
    settle(h);
    shot(h, "57-cursor-next");
    press(h, &[Action::Back]);
    h.state_mut().run(Cmd::SetView(crate::config::ViewMode::List));
}

fn music(h: &mut Harness<'static, App>) {
    use crate::app::Overlay;
    use crate::vfs::Location;
    use crate::viewer::Content;
    let dir = std::fs::canonicalize(std::env::var_os("POLKA_TEST_DIR").unwrap()).unwrap().join("music");
    std::fs::create_dir_all(&dir).unwrap();
    let ff = |args: &[&str]| std::process::Command::new("ffmpeg").args(["-v", "quiet", "-y"]).args(args).current_dir(&dir).status().is_ok_and(|s| s.success());
    if !ff(&["-f", "lavfi", "-i", "testsrc=size=320x320:duration=1", "-frames:v", "1", "art.png"]) {
        return; // no ffmpeg
    }
    assert!(ff(&[
        "-f", "lavfi", "-i", "sine=frequency=330:duration=20", "-i", "art.png", "-map", "0:a", "-map", "1:v", "-c:a", "libmp3lame", "-b:a", "128k", "-c:v", "png",
        "-id3v2_version", "3", "-metadata", "title=Утро", "-metadata", "artist=Polka Band", "-metadata", "album=Тестовый альбом", "-metadata", "date=2024",
        "-metadata", "track=1", "-metadata:s:v", "comment=Cover (front)", "01 Утро.mp3",
    ]));
    assert!(ff(&["-f", "lavfi", "-i", "sine=frequency=440:duration=20", "-metadata", "title=Вечер", "-metadata", "artist=Polka Band", "02 Вечер.flac"]));
    assert!(ff(&["-f", "lavfi", "-i", "sine=frequency=550:duration=20", "-c:a", "libopus", "03 Ночь.opus"]));
    std::fs::remove_file(dir.join("art.png")).unwrap();

    let audio = |h: &Harness<'static, App>| match h.state().cur_tab().viewer.as_ref().map(|v| &v.content) {
        Some(Content::Audio(a)) => Some((a.index, a.cursor, a.tracks.len(), a.meta.title.clone(), a.cover.is_some(), a.playing(), a.pos().as_secs_f32())),
        _ => None,
    };
    let cfg = h.state().cfg.clone();
    h.state_mut().overlay = None;
    h.state_mut().pane_mut().navigate(Location::Local(dir.clone()), None, &cfg);
    settle(h);
    let i = h.state().pane().entries.iter().position(|e| e.name.starts_with("01")).unwrap();
    h.state_mut().pane_mut().set_cursor(i);
    press(h, &[Action::Accept]);
    for _ in 0..10 {
        settle(h);
        if audio(h).is_some_and(|a| a.4) {
            break;
        }
    }
    let launched = crate::launch::LAUNCHED.with(|l| l.borrow().clone());
    assert!(launched.iter().all(|c| !c.contains("music")), "handed to another app: {launched:?}");
    let a = audio(h).expect("music opens in the player");
    assert_eq!((a.0, a.2, a.3.as_deref(), a.4, a.5), (0, 3, Some("Утро"), true, true), "tags, cover, playing");
    shot(h, "58-music");
    // → seeks 5 s each; ✕ pauses and plays.
    press(h, &[Action::Right, Action::Right]);
    assert!(audio(h).unwrap().6 >= 10.0, "seeked: {}", audio(h).unwrap().6);
    press(h, &[Action::Accept]);
    assert!(!audio(h).unwrap().5);
    press(h, &[Action::Accept]);
    assert!(audio(h).unwrap().5);
    // ↓ ✕ plays another track of the playlist; the header follows.
    press(h, &[Action::Down, Action::Accept]);
    for _ in 0..5 {
        settle(h);
    }
    let a = audio(h).unwrap();
    assert_eq!((a.0, a.3.as_deref(), a.4), (1, Some("Вечер"), false));
    assert!(h.state().cur_tab().viewer.as_ref().unwrap().name.starts_with("02"));
    shot(h, "59-music-no-cover");
    // R2: next (Opus goes through ffmpeg).
    press(h, &[Action::RightTrigger]);
    for _ in 0..5 {
        settle(h);
    }
    let a = audio(h).unwrap();
    assert_eq!(a.0, 2);
    assert!(a.5 && a.6 > 0.0, "opus plays: {a:?}");
    shot(h, "60-music-opus");
    // □ tap: repeat; □ + ↑: volume (and no repeat change).
    let rep = h.state().cfg.viewer.repeat;
    press(h, &[Action::Select]);
    assert_eq!(h.state().cfg.viewer.repeat, (rep + 1) % 3);
    let vol = h.state().cfg.viewer.volume;
    h.state_mut().handle(Input::Press(Action::Select));
    h.state_mut().handle(Input::Press(Action::Up));
    h.state_mut().handle(Input::Release(Action::Select));
    settle(h);
    assert!((h.state().cfg.viewer.volume - (vol + 0.05).min(1.0)).abs() < 1e-3);
    assert_eq!(h.state().cfg.viewer.repeat, (rep + 1) % 3);
    shot(h, "61-music-volume");
    // Space (keyboard) pauses.
    key(h, egui::Key::Space, egui::Modifiers::NONE);
    settle(h);
    assert!(!audio(h).unwrap().5, "space pauses");
    press(h, &[Action::Actions]);
    assert!(matches!(h.state().overlay, Some(Overlay::Menu(_))));
    shot(h, "62-music-menu");
    h.state_mut().overlay = None;
    // ○ closes on the last track played; covers show as thumbnails.
    press(h, &[Action::Back]);
    assert!(h.state().cur_tab().viewer.is_none());
    assert!(h.state().pane().current().unwrap().name.starts_with("03"));
    h.state_mut().run(crate::app::Cmd::SetView(crate::config::ViewMode::Grid));
    for _ in 0..10 {
        settle(h);
    }
    shot(h, "63-music-thumbs");
    h.state_mut().run(crate::app::Cmd::SetView(crate::config::ViewMode::List));
}

/// Just the player (quick to rerun), also in a narrow window.
#[test]
#[ignore]
fn music_screens() {
    let _shared = GLOBALS.read().unwrap_or_else(|e| e.into_inner());
    let dir = std::env::var_os("POLKA_TEST_DIR").map(PathBuf::from).expect("POLKA_TEST_DIR");
    let mut h = harness(dir);
    music(&mut h);
    h.set_size(egui::vec2(760.0, 700.0));
    h.state_mut().handle(Input::Press(Action::Accept));
    h.state_mut().handle(Input::Release(Action::Accept));
    for _ in 0..5 {
        settle(&mut h);
    }
    shot(&mut h, "64-music-narrow");
}

fn video(h: &mut Harness<'static, App>) {
    use crate::app::Overlay;
    use crate::vfs::Location;
    use crate::viewer::Content;
    let dir = std::fs::canonicalize(std::env::var_os("POLKA_TEST_DIR").unwrap()).unwrap().join("video");
    std::fs::create_dir_all(&dir).unwrap();
    let ff = |args: &[&str]| std::process::Command::new("ffmpeg").args(["-v", "quiet", "-y"]).args(args).current_dir(&dir).status().is_ok_and(|s| s.success());
    std::fs::write(dir.join("s.srt"), "1\n00:00:00,000 --> 00:00:30,000\nПривет из субтитров\n").unwrap();
    if !ff(&[
        "-f", "lavfi", "-i", "testsrc2=size=640x360:rate=25:duration=30", "-f", "lavfi", "-i", "sine=f=440:d=30", "-f", "lavfi", "-i", "sine=f=660:d=30",
        "-i", "s.srt", "-map", "0", "-map", "1", "-map", "2", "-map", "3", "-c:v", "libx264", "-preset", "veryfast", "-pix_fmt", "yuv420p", "-c:a", "aac",
        "-c:s", "srt", "-metadata:s:a:0", "language=eng", "-metadata:s:a:1", "language=rus", "-metadata:s:s:0", "language=rus", "Фильм.mkv",
    ]) {
        return; // no ffmpeg
    }
    std::fs::remove_file(dir.join("s.srt")).unwrap();
    assert!(ff(&["-f", "lavfi", "-i", "smptebars=size=480x360:rate=25:duration=5", "-c:v", "libx264", "-pix_fmt", "yuv420p", "Клип.mp4"]));

    let vid = |h: &Harness<'static, App>| match h.state().cur_tab().viewer.as_ref().map(|v| &v.content) {
        Some(Content::Video(m)) => Some((m.index, m.texture.is_some(), m.playing(), m.pos(), m.full, m.subs.clone(), m.audio_track)),
        _ => None,
    };
    let cfg = h.state().cfg.clone();
    h.state_mut().overlay = None;
    h.state_mut().pane_mut().navigate(Location::Local(dir.clone()), None, &cfg);
    settle(h);
    let i = h.state().pane().entries.iter().position(|e| e.name == "Фильм.mkv").unwrap();
    h.state_mut().pane_mut().set_cursor(i);
    press(h, &[Action::Accept]);
    for _ in 0..10 {
        settle(h);
        if vid(h).is_some_and(|v| v.1) {
            break;
        }
    }
    let launched = crate::launch::LAUNCHED.with(|l| l.borrow().clone());
    assert!(launched.iter().all(|c| !c.contains("video")), "handed to another app: {launched:?}");
    let v = vid(h).expect("video opens in the player");
    assert!(v.1 && v.2, "frames and playing: {v:?}");
    assert!(matches!(v.5, crate::viewer::video::Subs::Inside(_)), "its subtitles are on");
    shot(h, "65-video");
    // → seeks 10 s; ✕ pauses.
    let before = vid(h).unwrap().3;
    press(h, &[Action::Right]);
    assert!(vid(h).unwrap().3 >= before + 9.0, "seeked: {:?}", vid(h));
    press(h, &[Action::Accept]);
    for _ in 0..3 {
        settle(h);
    }
    assert!(!vid(h).unwrap().2);
    shot(h, "66-video-paused");
    // View: full screen without the app around it; ○ leaves it.
    press(h, &[Action::View]);
    assert!(vid(h).unwrap().4 && h.state().video_full());
    shot(h, "67-video-full");
    // Playing, controls due to hide, the pointer resting on the volume
    // slider: they stay, frame after frame (they used to flicker).
    press(h, &[Action::Accept]);
    let screen = h.state().ctx.content_rect();
    let on_volume = egui::pos2(screen.max.x - 18.0 - 28.0 - 16.0 - 45.0, screen.max.y - 80.0 + 58.0);
    h.event(egui::Event::PointerMoved(on_volume));
    // (Moving shows them for a while: that settles first.)
    h.step();
    h.step();
    let tab = h.state().tab;
    if let Some(Content::Video(m)) = h.state_mut().tabs[tab].viewer.as_mut().map(|v| &mut v.content) {
        m.controls_until = std::time::Instant::now() - std::time::Duration::from_secs(1);
    }
    for _ in 0..8 {
        h.step();
        assert_ne!(h.output().platform_output.cursor_icon, egui::CursorIcon::None, "the controls hid under the pointer");
    }
    press(h, &[Action::Accept]);
    press(h, &[Action::Back]);
    assert!(!vid(h).unwrap().4 && h.state().cur_tab().viewer.is_some());
    // □ tap: subtitles off; the menu offers the audio track.
    press(h, &[Action::Select]);
    assert_eq!(vid(h).unwrap().5, crate::viewer::video::Subs::Off);
    h.state_mut().run(crate::app::Cmd::VideoAudio);
    assert_eq!(vid(h).unwrap().6, 1);
    press(h, &[Action::Actions]);
    assert!(matches!(h.state().overlay, Some(Overlay::Menu(_))));
    shot(h, "68-video-menu");
    h.state_mut().overlay = None;
    // R2: the next video of the folder.
    press(h, &[Action::RightTrigger]);
    for _ in 0..5 {
        settle(h);
    }
    assert!(h.state().cur_tab().viewer.as_ref().unwrap().name.starts_with("Клип"));
    shot(h, "69-video-next");
    press(h, &[Action::Back]);
    assert!(h.state().cur_tab().viewer.is_none());
    h.state_mut().run(crate::app::Cmd::SetView(crate::config::ViewMode::Grid));
    for _ in 0..15 {
        settle(h);
    }
    shot(h, "70-video-thumbs");
    h.state_mut().run(crate::app::Cmd::SetView(crate::config::ViewMode::List));
}

/// Just the video player (quick to rerun).
#[test]
#[ignore]
fn video_screens() {
    let _shared = GLOBALS.read().unwrap_or_else(|e| e.into_inner());
    let dir = std::env::var_os("POLKA_TEST_DIR").map(PathBuf::from).expect("POLKA_TEST_DIR");
    let mut h = harness(dir);
    video(&mut h);
}

fn replacing(h: &mut Harness<'static, App>) {
    use crate::app::Overlay;
    use crate::vfs::Location;
    use egui::{Key, Modifiers};
    let dir = std::fs::canonicalize(std::env::var_os("POLKA_TEST_DIR").unwrap()).unwrap().join("repl");
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("list.txt"), "кот кошка кот\nдата 2024-10-14\nдата 2025-01-02\n").unwrap();
    let cfg = h.state().cfg.clone();
    h.state_mut().overlay = None;
    h.state_mut().pane_mut().navigate(Location::Local(dir.clone()), None, &cfg);
    settle(h);
    let i = h.state().pane().entries.iter().position(|e| e.name == "list.txt").unwrap();
    h.state_mut().pane_mut().set_cursor(i);
    press(h, &[Action::Accept]);
    let text = |h: &mut Harness<'static, App>| h.state_mut().text_mut().unwrap().doc.text.clone();
    // Keyboard: Ctrl+F the word (the first match gets selected), Ctrl+H,
    // the replacement, Enter replaces that match; Ctrl+Enter the rest.
    key(h, Key::F, Modifiers::COMMAND);
    type_text(h, "кот");
    key(h, Key::H, Modifiers::COMMAND);
    type_text(h, "пёс");
    settle(h);
    shot(h, "71-replace-bar");
    key(h, Key::Enter, Modifiers::NONE);
    assert_eq!(text(h), "пёс кошка кот\nдата 2024-10-14\nдата 2025-01-02\n");
    key(h, Key::Enter, Modifiers::COMMAND);
    assert_eq!(text(h), "пёс кошка пёс\nдата 2024-10-14\nдата 2025-01-02\n");
    h.state_mut().text_mut().unwrap().undo();
    assert!(text(h).ends_with("кот\nдата 2024-10-14\nдата 2025-01-02\n"));
    // Gamepad: a regex with groups through the △ menu and the on-screen keyboard.
    {
        let t = h.state_mut().text_mut().unwrap();
        let f = t.ed.find.as_mut().unwrap();
        f.regex = true;
        f.query = r"(\d{4})-(\d\d)-(\d\d)".into();
        f.typing = false;
        f.typing_replace = false;
        // The keyboard starts from the last replacement; begin afresh.
        f.replace = Some(String::new());
        t.find_refresh();
    }
    press(h, &[Action::Actions]);
    menu_pick(h, crate::i18n::tr("Replace with…"));
    assert!(matches!(h.state().overlay, Some(Overlay::Osk(_))));
    if let Some(Overlay::Osk(k)) = h.state_mut().overlay.as_mut() {
        k.insert("$3.$2.$1");
    }
    h.state_mut().osk_submit();
    settle(h);
    press(h, &[Action::Actions]);
    shot(h, "72-replace-menu");
    menu_pick(h, crate::i18n::tr("Replace all"));
    assert!(text(h).contains("дата 14.10.2024\nдата 02.01.2025"), "{}", text(h));
    settle(h);
    shot(h, "73-replaced");
    // Close without saving.
    h.state_mut().text_mut().unwrap().ed.dirty = false;
    press(h, &[Action::Back, Action::Back]);
    assert!(h.state().cur_tab().viewer.is_none());
}

/// Just replacing (quick to rerun).
#[test]
#[ignore]
fn replace_screens() {
    let _shared = GLOBALS.read().unwrap_or_else(|e| e.into_inner());
    let dir = std::env::var_os("POLKA_TEST_DIR").map(PathBuf::from).expect("POLKA_TEST_DIR");
    let mut h = harness(dir);
    replacing(&mut h);
}

/// Markdown pictures from the internet (a local server stands in for it),
/// inline `data:` pictures, and the switch that keeps them all offline.
fn web_pictures(h: &mut Harness<'static, App>) {
    use crate::vfs::Location;
    use std::io::{BufRead, BufReader, Write};
    let dir = std::fs::canonicalize(std::env::var_os("POLKA_TEST_DIR").unwrap()).unwrap().join("web");
    let _ = std::fs::remove_dir_all(crate::vfs::temp_root().join("web-images"));
    std::fs::create_dir_all(&dir).unwrap();
    let mut png = Vec::new();
    image::RgbaImage::from_fn(320, 160, |x, y| image::Rgba([40 + (x % 64) as u8 * 3, 120, 200 - (y % 50) as u8 * 2, 255]))
        .write_to(&mut std::io::Cursor::new(&mut png), image::ImageFormat::Png)
        .unwrap();
    let badge = r##"<svg xmlns="http://www.w3.org/2000/svg" width="110" height="20"><rect width="60" height="20" fill="#555"/><rect x="60" width="50" height="20" fill="#4c1"/><g fill="#fff" font-family="Verdana,Geneva,DejaVu Sans,sans-serif" font-size="11"><text x="8" y="14">build</text><text x="66" y="14">passing</text></g></svg>"##;
    let server = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let port = server.local_addr().unwrap().port();
    let hits = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
    {
        let hits = hits.clone();
        std::thread::spawn(move || {
            for s in server.incoming().flatten() {
                let mut r = BufReader::new(s.try_clone().unwrap());
                let mut line = String::new();
                r.read_line(&mut line).unwrap();
                while r.read_line(&mut String::new()).map(|n| n > 2).unwrap_or(false) {}
                hits.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                let path = line.split(' ').nth(1).unwrap_or("").split('?').next().unwrap_or("").to_string();
                // No extension in the URL: the type comes from the header.
                let (status, ct, body): (&str, &str, Vec<u8>) = match path.as_str() {
                    "/shot" => ("200 OK", "image/png", png.clone()),
                    "/badge" => ("200 OK", "image/svg+xml;charset=utf-8", badge.as_bytes().to_vec()),
                    _ => ("404 Not Found", "text/plain", b"nope".to_vec()),
                };
                let mut s = s;
                let _ = write!(s, "HTTP/1.1 {status}\r\nContent-Type: {ct}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n", body.len());
                let _ = s.write_all(&body);
            }
        });
    }
    use base64::Engine;
    let mut dot = Vec::new();
    image::RgbaImage::from_pixel(48, 48, image::Rgba([230, 80, 160, 255])).write_to(&mut std::io::Cursor::new(&mut dot), image::ImageFormat::Png).unwrap();
    let data = base64::engine::general_purpose::STANDARD.encode(&dot);
    let base = format!("http://127.0.0.1:{port}");
    std::fs::write(
        dir.join("README.md"),
        format!("# Сеть\n\n[![build]({base}/badge)](https://example.org) [![tests]({base}/badge?2)](#)\n\nСкриншот:\n\n![скрин]({base}/shot)\n\n![нет такой]({base}/missing.png)\n\nВстроенная: ![точка](data:image/png;base64,{data})\n"),
    )
    .unwrap();
    std::fs::write(dir.join("offline.md"), format!("# Без сети\n\n![скрин]({base}/shot?offline)\n")).unwrap();
    let cfg = h.state().cfg.clone();
    h.state_mut().overlay = None;
    h.state_mut().pane_mut().navigate(Location::Local(dir.clone()), None, &cfg);
    settle(h);
    let open = |h: &mut Harness<'static, App>, name: &str| {
        let i = h.state().pane().entries.iter().position(|e| e.name == name).unwrap();
        h.state_mut().pane_mut().set_cursor(i);
        press(h, &[Action::Accept]);
    };
    open(h, "README.md");
    for _ in 0..10 {
        settle(h);
    }
    shot(h, "81-md-web-pictures");
    assert!(hits.load(std::sync::atomic::Ordering::SeqCst) >= 4, "pictures not fetched");
    let cached: Vec<String> = std::fs::read_dir(crate::vfs::temp_root().join("web-images")).unwrap().flatten().map(|e| e.file_name().to_string_lossy().into_owned()).collect();
    assert!(cached.iter().filter(|n| n.ends_with(".svg")).count() >= 2, "{cached:?}");
    assert!(cached.iter().any(|n| n.ends_with(".png")), "{cached:?}");
    assert!(!cached.iter().any(|n| n.ends_with(".part")), "{cached:?}");
    // Switched off: nothing is asked for.
    press(h, &[Action::Back]);
    h.state_mut().cfg.viewer.web_images = false;
    let before = hits.load(std::sync::atomic::Ordering::SeqCst);
    open(h, "offline.md");
    for _ in 0..4 {
        settle(h);
    }
    shot(h, "82-md-web-off");
    assert_eq!(hits.load(std::sync::atomic::Ordering::SeqCst), before, "fetched while switched off");
    h.state_mut().cfg.viewer.web_images = true;
    press(h, &[Action::Back]);
}

#[test]
#[ignore]
fn web_screens() {
    let _shared = GLOBALS.read().unwrap_or_else(|e| e.into_inner());
    let dir = std::env::var_os("POLKA_TEST_DIR").map(PathBuf::from).expect("POLKA_TEST_DIR");
    let mut h = harness(dir);
    web_pictures(&mut h);
}

/// Disk usage: opened from the sidebar, measured, walked with the pad in
/// every mode, shown in the panel, measured again.
fn disk_usage(h: &mut Harness<'static, App>) {
    use crate::app::{Cmd, Overlay};
    use crate::usage::{Mode, State};
    use crate::vfs::Location;
    let dir = std::fs::canonicalize(std::env::var_os("POLKA_TEST_DIR").unwrap()).unwrap().join("usage");
    let _ = std::fs::remove_dir_all(&dir);
    let file = |p: &str, kib: usize| {
        let p = dir.join(p);
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(p, vec![7u8; kib * 1024]).unwrap();
    };
    file("Games/Townfall/data.pak", 6000);
    file("Games/Townfall/game.exe", 900);
    file("Games/Other/level1.bin", 1500);
    file("Games/Other/level2.bin", 1200);
    file("Music/album/01.flac", 1800);
    file("Music/album/02.flac", 1600);
    file("Music/single.mp3", 500);
    file("Photos/2025/a.jpg", 700);
    file("Photos/2025/b.jpg", 650);
    file("Photos/2026/c.jpg", 900);
    for i in 0..80 {
        file(&format!("Code/src/m{i:02}.rs"), 4 + i % 9);
    }
    file("video.mkv", 2500);
    file("notes.txt", 8);
    let cfg = h.state().cfg.clone();
    h.state_mut().overlay = None;
    h.state_mut().cfg.usage_mode = 0;
    h.state_mut().pane_mut().navigate(Location::Local(dir.clone()), None, &cfg);
    settle(h);
    // From the sidebar's Tools section.
    h.state_mut().focus_sidebar();
    let i = h.state().side_items.iter().position(|s| s.usage).expect("no disk usage entry");
    h.state_mut().side_cursor = i;
    press(h, &[Action::Accept]);
    assert!(h.state().usage_shown());
    // The sidebar keeps the focus; → goes over to the page.
    assert!(h.state().focus == crate::app::Focus::Sidebar);
    press(h, &[Action::Right]);
    shot(h, "90-usage-start");
    let this = match &h.state().cur_tab().usage.as_ref().unwrap().state {
        State::Start { targets, .. } => targets.iter().position(|t| t.path == dir).expect("this folder not offered"),
        _ => panic!("not the start screen"),
    };
    for _ in 0..this {
        press(h, &[Action::Down]);
    }
    press(h, &[Action::Accept]);
    let ready = |h: &mut Harness<'static, App>| {
        for _ in 0..100 {
            settle(h);
            if h.state().cur_tab().usage.as_ref().unwrap().ready().is_some() {
                return;
            }
        }
        panic!("measuring never finished");
    };
    ready(h);
    let sel = |h: &Harness<'static, App>| {
        let r = h.state().cur_tab().usage.as_ref().unwrap().ready().unwrap();
        (r.tree.names(&r.center).join("/"), r.tree.names(&r.sel).join("/"))
    };
    {
        let r = h.state().cur_tab().usage.as_ref().unwrap().ready().unwrap();
        assert!(r.tree.size >= 18_000 * 1024, "{}", r.tree.size);
        assert_eq!(r.tree.children[0].name.as_ref(), "Games");
        let code = r.tree.children.iter().find(|c| c.name.as_ref() == "Code").unwrap();
        assert_eq!(code.files, 80);
    }
    assert_eq!(sel(h), (String::new(), "Games".into()));
    shot(h, "91-usage-rings");
    // Around the ring, out a ring, into a folder and back.
    press(h, &[Action::Right]);
    assert_eq!(sel(h).1, "Music");
    press(h, &[Action::Left, Action::Down]);
    assert_eq!(sel(h).1, "Games/Townfall");
    press(h, &[Action::Down]);
    assert_eq!(sel(h).1, "Games/Townfall/data.pak");
    shot(h, "92-usage-rings-deep");
    press(h, &[Action::Up, Action::Up, Action::Accept]);
    assert_eq!(sel(h), ("Games".into(), "Games/Townfall".into()));
    shot(h, "93-usage-rings-zoomed");
    press(h, &[Action::Back]);
    assert_eq!(sel(h), (String::new(), "Games".into()));
    // The mouse: a click picks a piece, a double click opens it.
    {
        let (c, r0, wr): (egui::Pos2, f32, f32) = h.ctx.data(|d| d.get_temp(egui::Id::new("usage-rings-geometry"))).expect("rings not drawn");
        // The middle of Music (the second biggest), on the first ring.
        let (f0, f1) = {
            let r = h.state().cur_tab().usage.as_ref().unwrap().ready().unwrap();
            crate::usage::frac_of(r.center_node(), &[1])
        };
        let a = ((f0 + f1) / 2.0) as f32 * std::f32::consts::TAU - std::f32::consts::FRAC_PI_2;
        let at = c + egui::vec2(a.cos(), a.sin()) * (r0 + wr / 2.0);
        h.event(egui::Event::PointerMoved(at));
        h.event(egui::Event::PointerButton { pos: at, button: egui::PointerButton::Primary, pressed: true, modifiers: Default::default() });
        h.event(egui::Event::PointerButton { pos: at, button: egui::PointerButton::Primary, pressed: false, modifiers: Default::default() });
        settle(h);
        assert_eq!(sel(h), (String::new(), "Music".into()), "one click only picks");
        for pressed in [true, false, true, false] {
            h.input_mut().events.push(egui::Event::PointerButton { pos: at, button: egui::PointerButton::Primary, pressed, modifiers: Default::default() });
        }
        h.step();
        settle(h);
        assert_eq!(sel(h).0, "Music", "a double click opens");
        press(h, &[Action::Back]);
        h.hover_at(egui::pos2(5.0, 600.0));
        press(h, &[Action::Left]);
        assert_eq!(sel(h), (String::new(), "Games".into()));
    }
    // □: tiles, then the list.
    press(h, &[Action::Select]);
    assert_eq!(h.state().cur_tab().usage.as_ref().unwrap().mode, Mode::Tiles);
    press(h, &[Action::Down]);
    shot(h, "94-usage-tiles");
    press(h, &[Action::Select]);
    assert_eq!(h.state().cfg.usage_mode, Mode::List.index());
    assert_eq!(sel(h).1, "Games", "the list shows one level");
    press(h, &[Action::Down, Action::Down]);
    assert_eq!(sel(h).1, "video.mkv");
    press(h, &[Action::Down, Action::Down]);
    assert_eq!(sel(h).1, "Code");
    press(h, &[Action::Right]);
    assert_eq!(sel(h).0, "Code");
    shot(h, "95-usage-list-code");
    press(h, &[Action::Left]);
    shot(h, "96-usage-list");
    // △: show the picked folder in the panel; the page waits in the tab.
    press(h, &[Action::Actions]);
    assert!(matches!(&h.state().overlay, Some(Overlay::Menu(_))));
    shot(h, "97-usage-menu");
    press(h, &[Action::Accept]);
    assert!(!h.state().usage_shown());
    assert_eq!(h.state().pane().loc, Location::Local(dir.join("Code")));
    h.state_mut().focus_sidebar();
    h.state_mut().side_cursor = i;
    press(h, &[Action::Accept]);
    assert!(h.state().usage_shown());
    assert_eq!(sel(h).1, "Code", "the result was kept");
    // Measured again: still in the same place; a new file shows up. (The
    // first → only leaves the sidebar.)
    press(h, &[Action::Right, Action::Right]);
    file("Code/big.dat", 9000);
    h.state_mut().run(Cmd::UsageRescan);
    ready(h);
    assert_eq!(sel(h).0, "Code");
    assert_eq!(sel(h).1, "Code/src", "the pick is found again by name");
    {
        let r = h.state().cur_tab().usage.as_ref().unwrap().ready().unwrap();
        assert_eq!(r.tree.children[0].name.as_ref(), "Code");
        assert_eq!(r.center_node().children[0].name.as_ref(), "big.dat");
    }
    h.state_mut().run(Cmd::UsageMode(0));
    shot(h, "98-usage-rings-rescanned");
    // Back to the top, the start screen, closed.
    press(h, &[Action::Back, Action::Back]);
    assert!(matches!(h.state().cur_tab().usage.as_ref().unwrap().state, State::Start { .. }));
    press(h, &[Action::Back]);
    assert!(h.state().cur_tab().usage.is_none());
}

#[test]
#[ignore]
fn usage_screens() {
    let _shared = GLOBALS.read().unwrap_or_else(|e| e.into_inner());
    let dir = std::env::var_os("POLKA_TEST_DIR").map(PathBuf::from).expect("POLKA_TEST_DIR");
    let mut h = harness(dir);
    disk_usage(&mut h);
}

/// The light look: switched from the settings with the pad, then the main
/// screens drawn in it.
fn light_look(h: &mut Harness<'static, App>) {
    use crate::app::{Cmd, Overlay, row};
    use crate::vfs::Location;
    let dir = std::fs::canonicalize(std::env::var_os("POLKA_TEST_DIR").unwrap()).unwrap();
    std::fs::write(dir.join("light.rs"), "// A comment\nfn main() {\n    let x = \"text\";\n    println!(\"{x} {}\", 42);\n}\n").unwrap();
    let cfg = h.state().cfg.clone();
    h.state_mut().overlay = None;
    h.state_mut().pane_mut().navigate(Location::Local(dir.clone()), None, &cfg);
    settle(h);
    h.state_mut().run(Cmd::Settings);
    if let Some(Overlay::Settings(st)) = h.state_mut().overlay.as_mut() {
        st.go_to_row(row::APPEARANCE);
    }
    press(h, &[Action::Right, Action::Right]);
    assert_eq!(h.state().cfg.appearance, crate::appearance::LIGHT);
    settle(h);
    assert!(!(h.state().ctx.theme() == egui::Theme::Dark), "still dark");
    shot(h, "a0-light-settings");
    close_settings(h);
    shot(h, "a1-light-list");
    h.state_mut().pane_mut().selected.insert("note.txt".into());
    press(h, &[Action::Actions]);
    shot(h, "a2-light-menu");
    press(h, &[Action::Back]);
    h.state_mut().pane_mut().selected.clear();
    h.state_mut().run(Cmd::SetView(crate::config::ViewMode::Grid));
    settle(h);
    shot(h, "a3-light-grid");
    h.state_mut().run(Cmd::SetView(crate::config::ViewMode::List));
    h.state_mut().pane_mut().reload(&cfg);
    settle(h);
    let i = h.state().pane().entries.iter().position(|e| e.name == "light.rs").unwrap();
    h.state_mut().pane_mut().set_cursor(i);
    press(h, &[Action::Accept]);
    settle(h);
    shot(h, "a4-light-text");
    press(h, &[Action::Back]);
    h.state_mut().run(Cmd::UsageOpen(Some(dir.clone())));
    for _ in 0..50 {
        settle(h);
        if h.state().cur_tab().usage.as_ref().unwrap().ready().is_some() {
            break;
        }
    }
    shot(h, "a5-light-usage");
    h.state_mut().run(Cmd::UsageMode(1));
    settle(h);
    shot(h, "a6-light-tiles");
    h.state_mut().run(Cmd::UsageClose);
    h.state_mut().run(Cmd::UsageMode(0));
    // Back to dark from the keyboard-free path: a click on the segment.
    h.state_mut().cfg.appearance = crate::appearance::DARK;
    h.state_mut().apply_appearance();
    settle(h);
    assert!((h.state().ctx.theme() == egui::Theme::Dark));
}

#[test]
#[ignore]
fn light_screens() {
    let _shared = GLOBALS.read().unwrap_or_else(|e| e.into_inner());
    let dir = std::env::var_os("POLKA_TEST_DIR").map(PathBuf::from).expect("POLKA_TEST_DIR");
    let mut h = harness(dir);
    light_look(&mut h);
}

/// The mouse: a selection rectangle, a click on empty space, dragging onto
/// a folder (a move), onto an archive with Ctrl (a copy into it) and into
/// the other pane.
fn mouse(h: &mut Harness<'static, App>) {
    use crate::app::Cmd;
    use crate::i18n::tr;
    use crate::vfs::Location;
    use egui::{Event, Modifiers, PointerButton, Pos2, pos2, vec2};
    let dir = std::fs::canonicalize(std::env::var_os("POLKA_TEST_DIR").unwrap()).unwrap().join("mouse");
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("A")).unwrap();
    std::fs::create_dir_all(dir.join("B")).unwrap();
    std::fs::write(dir.join("B/keep.txt"), "so B isn't empty\n").unwrap();
    for i in 1..=6 {
        std::fs::write(dir.join(format!("f{i}.txt")), format!("file {i}\n")).unwrap();
    }
    std::fs::write(dir.join("inner.txt"), "in the box\n").unwrap();
    let st = std::process::Command::new("tar").arg("czf").arg(dir.join("box.tar.gz")).arg("-C").arg(&dir).arg("inner.txt").status().unwrap();
    assert!(st.success());
    std::fs::remove_file(dir.join("inner.txt")).unwrap();
    let mut cfg = h.state().cfg.clone();
    cfg.dual = false;
    cfg.view = crate::config::ViewMode::List;
    h.state_mut().cfg = cfg.clone();
    h.state_mut().overlay = None;
    h.state_mut().spring_off = true;
    h.state_mut().pane_mut().navigate(Location::Local(dir.clone()), None, &cfg);
    settle(h);
    let rect_of = |h: &Harness<'static, App>, name: &str| {
        let p = h.state().pane();
        let i = p.entries.iter().position(|e| e.name == name).unwrap_or_else(|| panic!("{name} not shown"));
        let (_, row, hot) = *p.drawn.iter().find(|d| d.0 == i).expect("not drawn");
        (row, hot)
    };
    let press_at = |h: &mut Harness<'static, App>, pos: Pos2, down: bool, m: Modifiers| {
        h.event(Event::PointerMoved(pos));
        h.event(Event::ModifiersChanged(m));
        h.event(Event::PointerButton { pos, button: PointerButton::Primary, pressed: down, modifiers: m });
        h.step();
    };
    let move_to = |h: &mut Harness<'static, App>, pos: Pos2| {
        h.event(Event::PointerMoved(pos));
        h.step();
    };
    let (r2, _) = rect_of(h, "f2.txt");
    // A rectangle from the empty right side of f2 down to f4.
    let (r4, _) = rect_of(h, "f4.txt");
    let a = pos2(r2.max.x - 60.0, r2.center().y);
    let b = pos2(r4.max.x - 200.0, r4.center().y);
    press_at(h, a, true, Modifiers::NONE);
    move_to(h, a + vec2(10.0, 10.0));
    move_to(h, b);
    move_to(h, b);
    shot(h, "b0-band");
    press_at(h, b, false, Modifiers::NONE);
    let mut sel: Vec<String> = h.state().pane().selected.iter().cloned().collect();
    sel.sort();
    assert_eq!(sel, ["f2.txt", "f3.txt", "f4.txt"]);
    // All three picked up: a stack with a count; let go back in the same
    // folder nothing happens and the selection stays.
    let (_, hot3) = rect_of(h, "f3.txt");
    press_at(h, hot3.center(), true, Modifiers::NONE);
    move_to(h, hot3.center() + vec2(8.0, 8.0));
    move_to(h, hot3.center() + vec2(-200.0, 120.0));
    move_to(h, hot3.center() + vec2(-180.0, 140.0));
    assert_eq!(h.state().drag.as_ref().map(|d| d.shown.len()), Some(3));
    shot(h, "b0b-drag-three");
    press_at(h, hot3.center() + vec2(-180.0, 140.0), false, Modifiers::NONE);
    settle(h);
    assert_eq!(h.state().pane().selected.len(), 3);
    assert!(!h.state().pane().cursor_hidden);
    // A click on empty space below the entries clears it.
    let (last, _) = rect_of(h, "f6.txt");
    let empty = pos2(last.center().x, last.max.y + 60.0);
    press_at(h, empty, true, Modifiers::NONE);
    press_at(h, empty, false, Modifiers::NONE);
    settle(h);
    assert!(h.state().pane().selected.is_empty(), "click on empty space");

    // f1 by its name onto folder A: moved (same disk).
    let (_, hot1) = rect_of(h, "f1.txt");
    let (ra, _) = rect_of(h, "A");
    press_at(h, hot1.center(), true, Modifiers::NONE);
    move_to(h, hot1.center() + vec2(8.0, 8.0));
    // A quick swing sideways tilts the stack following the pointer.
    move_to(h, hot1.center() + vec2(300.0, 8.0));
    move_to(h, ra.center());
    assert!(h.state().drag.is_some(), "drag did not start");
    assert!(h.state().drag.as_ref().unwrap().angle.abs() > 0.02, "no sway: {}", h.state().drag.as_ref().unwrap().angle);
    shot(h, "b1-drag-onto-folder");
    move_to(h, ra.center());
    move_to(h, ra.center());
    shot(h, "b1b-drag-settled");
    press_at(h, ra.center(), false, Modifiers::NONE);
    // Let go: what to do? Moving comes first on the same disk.
    let menu = |h: &Harness<'static, App>| match &h.state().overlay {
        Some(crate::app::Overlay::Menu(m)) => (m.items.iter().map(|i| i.label.clone()).collect::<Vec<_>>(), m.cursor),
        _ => (Vec::new(), 0),
    };
    let (labels, cursor) = menu(h);
    assert_eq!(labels, [tr("Move here"), tr("Copy here"), tr("Create link here"), tr("Cancel")], "{labels:?}");
    assert_eq!(cursor, 0);
    shot(h, "b1c-drop-menu");
    press(h, &[Action::Accept]);
    wait_jobs(h);
    assert!(dir.join("A/f1.txt").exists() && !dir.join("f1.txt").exists(), "not moved");
    assert!(h.state().drag.is_none());
    // No cursor jumping to the top in the moved item's place; the pad's
    // first press only brings the cursor back.
    assert!(h.state().pane().cursor_hidden && h.state().pane().selected.is_empty());
    let before = h.state().pane().cursor;
    press(h, &[Action::Down]);
    assert!(!h.state().pane().cursor_hidden);
    assert_eq!(h.state().pane().cursor, before);
    // f5 with Ctrl onto the archive: copied into it.
    settle(h);
    let (_, hot5) = rect_of(h, "f5.txt");
    let (rbox, _) = rect_of(h, "box.tar.gz");
    press_at(h, hot5.center(), true, Modifiers::NONE);
    move_to(h, hot5.center() + vec2(8.0, 8.0));
    move_to(h, rbox.center());
    h.event(Event::ModifiersChanged(Modifiers::COMMAND));
    move_to(h, rbox.center());
    shot(h, "b2-drag-onto-archive");
    press_at(h, rbox.center(), false, Modifiers::COMMAND);
    h.event(Event::ModifiersChanged(Modifiers::NONE));
    wait_jobs(h);
    assert!(dir.join("f5.txt").exists(), "a copy keeps the file");
    let listed = std::process::Command::new("tar").arg("tzf").arg(dir.join("box.tar.gz")).output().unwrap();
    let listed = String::from_utf8_lossy(&listed.stdout);
    assert!(listed.contains("f5.txt") && listed.contains("inner.txt"), "{listed}");
    // Two panes: f6 from the left one onto the right one (folder B).
    h.state_mut().run(Cmd::ToggleDual);
    settle(h);
    {
        let cfg = h.state().cfg.clone();
        h.state_mut().pane_at_mut(1).navigate(Location::Local(dir.join("B")), None, &cfg);
        h.state_mut().set_side(0);
    }
    settle(h);
    // A click in the left pane reaches it (the right pane's background
    // once covered it).
    let (r3, _) = rect_of(h, "f3.txt");
    h.state_mut().set_side(1);
    press_at(h, r3.center(), true, Modifiers::NONE);
    press_at(h, r3.center(), false, Modifiers::NONE);
    assert_eq!(h.state().side(), 0);
    assert_eq!(h.state().pane().current().map(|e| e.name.as_str()), Some("f3.txt"));
    let (_, hot6) = rect_of(h, "f6.txt");
    // The right half of the window, below the tabs.
    let right = pos2(900.0, 400.0);
    press_at(h, hot6.center(), true, Modifiers::NONE);
    move_to(h, hot6.center() + vec2(8.0, 8.0));
    move_to(h, right);
    move_to(h, right);
    shot(h, "b3-drag-to-other-pane");
    press_at(h, right, false, Modifiers::NONE);
    assert_eq!(menu(h).0.first().map(String::as_str), Some(tr("Move here")));
    press(h, &[Action::Accept]);
    wait_jobs(h);
    assert!(dir.join("B/f6.txt").exists() && !dir.join("f6.txt").exists(), "not moved to the other pane");
    h.state_mut().run(Cmd::ToggleDual);
    settle(h);
    // Shift+click: everything from the clicked one to the next.
    let click = |h: &mut Harness<'static, App>, pos: Pos2, button: PointerButton, m: Modifiers| {
        h.event(Event::PointerMoved(pos));
        h.event(Event::ModifiersChanged(m));
        h.event(Event::PointerButton { pos, button, pressed: true, modifiers: m });
        h.step();
        h.event(Event::PointerButton { pos, button, pressed: false, modifiers: m });
        h.step();
        h.event(Event::ModifiersChanged(Modifiers::NONE));
        h.step();
    };
    let (r2, _) = rect_of(h, "f2.txt");
    let (r4, _) = rect_of(h, "f4.txt");
    click(h, r2.center(), PointerButton::Primary, Modifiers::NONE);
    click(h, r4.center(), PointerButton::Primary, Modifiers::SHIFT);
    let mut sel: Vec<String> = h.state().pane().selected.iter().cloned().collect();
    sel.sort();
    assert_eq!(sel, ["f2.txt", "f3.txt", "f4.txt"]);
    // Middle click: the folder in a new tab, this one stays.
    let (tabs, here) = (h.state().tabs.len(), h.state().tab);
    let (ra, _) = rect_of(h, "A");
    click(h, ra.center(), PointerButton::Middle, Modifiers::NONE);
    assert_eq!((h.state().tabs.len(), h.state().tab), (tabs + 1, here));
    assert_eq!(h.state().tabs[tabs].pane.loc, Location::Local(dir.join("A")));
    // A double click: kittest runs a frame per queued event and its clock
    // jumps between frames, so the four go into one frame directly (well
    // after the middle click, or egui counts a triple click).
    settle(h);
    for pressed in [true, false, true, false] {
        h.input_mut().events.push(Event::PointerButton { pos: ra.center(), button: PointerButton::Primary, pressed, modifiers: Modifiers::NONE });
    }
    h.step();
    settle(h);
    assert_eq!(h.state().pane().loc, Location::Local(dir.join("A")), "double click opens");
    click(h, ra.center(), PointerButton::Extra1, Modifiers::NONE);
    settle(h);
    assert_eq!(h.state().pane().loc, Location::Local(dir.clone()), "back button");
    // Grid: a rectangle from the empty space after the last item.
    h.state_mut().run(Cmd::SetView(crate::config::ViewMode::Grid));
    settle(h);
    h.state_mut().pane_mut().selected.clear();
    let (first, _) = rect_of(h, "A");
    let n = h.state().pane().entries.len();
    let last_name = h.state().pane().entries[n - 1].name.clone();
    let (last, _) = rect_of(h, &last_name);
    let from = pos2(1080.0, last.max.y + 40.0);
    press_at(h, from, true, Modifiers::NONE);
    move_to(h, from - vec2(10.0, 10.0));
    move_to(h, first.center());
    move_to(h, first.center());
    shot(h, "b4-grid-band");
    press_at(h, first.center(), false, Modifiers::NONE);
    assert_eq!(h.state().pane().selected.len(), n, "the band covers everything from the first item to after the last");
    h.state_mut().run(Cmd::SetView(crate::config::ViewMode::List));
    settle(h);
    h.state_mut().pane_mut().selected.clear();

    // Dropped on a script: it can run with the files.
    std::fs::write(dir.join("run.sh"), "#!/bin/sh\necho \"$@\"\n").unwrap();
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(dir.join("run.sh"), std::fs::Permissions::from_mode(0o755)).unwrap();
    }
    let cfg = h.state().cfg.clone();
    h.state_mut().pane_mut().reload(&cfg);
    settle(h);
    let (_, hot2) = rect_of(h, "f2.txt");
    let (rs, _) = rect_of(h, "run.sh");
    press_at(h, hot2.center(), true, Modifiers::NONE);
    move_to(h, hot2.center() + vec2(8.0, 8.0));
    move_to(h, rs.center());
    move_to(h, rs.center());
    press_at(h, rs.center(), false, Modifiers::NONE);
    let (labels, _) = menu(h);
    let run = labels.iter().position(|l| l.starts_with(tr("Open with")) && l.ends_with("run.sh")).unwrap_or_else(|| panic!("{labels:?}"));
    shot(h, "b5-drop-on-script");
    for _ in 0..run {
        press(h, &[Action::Down]);
    }
    crate::launch::LAUNCHED.with(|l| l.borrow_mut().clear());
    press(h, &[Action::Accept]);
    let launched = crate::launch::LAUNCHED.with(|l| l.borrow().clone());
    assert!(launched.iter().any(|c| c.contains("run.sh") && c.contains("f2.txt")), "{launched:?}");
    assert!(dir.join("f2.txt").exists(), "running doesn't move anything");

    // Volume sets: folded, a rectangle takes them whole.
    for i in 1..=3 {
        std::fs::write(dir.join(format!("vol.zip.{i:03}")), vec![1u8; 100]).unwrap();
    }
    h.state_mut().cfg.collapse_volumes = true;
    let cfg = h.state().cfg.clone();
    h.state_mut().pane_mut().refilter_with(None, &cfg);
    h.state_mut().pane_mut().reload(&cfg);
    settle(h);
    let folded = h.state().pane().entries.iter().filter(|e| e.name.starts_with("vol.zip")).count();
    assert_eq!(folded, 1, "the set is shown as one");
    let rep = h.state().pane().entries.iter().find(|e| e.name.starts_with("vol.zip")).unwrap().name.clone();
    let (rv, _) = rect_of(h, &rep);
    // From the row above, across the folded set (under the pointer a set
    // unfolds, but not while a rectangle is drawn).
    h.hover_at(pos2(1000.0, 620.0));
    settle(h);
    let from = pos2(rv.max.x - 40.0, rv.min.y - 10.0);
    press_at(h, from, true, Modifiers::NONE);
    move_to(h, from + vec2(-10.0, 10.0));
    move_to(h, pos2(rv.max.x - 60.0, rv.max.y - 3.0));
    move_to(h, pos2(rv.max.x - 60.0, rv.max.y - 3.0));
    press_at(h, pos2(rv.max.x - 60.0, rv.max.y - 3.0), false, Modifiers::NONE);
    settle(h);
    for i in 1..=3 {
        assert!(h.state().pane().selected.contains(&format!("vol.zip.{i:03}")), "{:?}", h.state().pane().selected);
    }
    // Opened, only what the rectangle covers; and it stays open.
    h.state_mut().pane_mut().selected.clear();
    let key = h.state().pane().volumes.get(&rep).unwrap().key.clone();
    h.state_mut().pane_mut().set_expanded(vec![key]);
    settle(h);
    let (r1, _) = rect_of(h, "vol.zip.001");
    let (r2, _) = rect_of(h, "vol.zip.002");
    let from = pos2(r1.max.x - 40.0, r1.min.y + 3.0);
    let to = pos2(r2.max.x - 60.0, r2.center().y);
    press_at(h, from, true, Modifiers::NONE);
    move_to(h, from + vec2(-10.0, 10.0));
    move_to(h, to);
    move_to(h, to);
    press_at(h, to, false, Modifiers::NONE);
    h.hover_at(pos2(1000.0, 620.0));
    h.state_mut().pane_mut().set_cursor(0);
    settle(h);
    let mut sel: Vec<String> = h.state().pane().selected.iter().cloned().collect();
    sel.sort();
    assert_eq!(sel, ["vol.zip.001", "vol.zip.002"]);
    assert_eq!(h.state().pane().entries.iter().filter(|e| e.name.starts_with("vol.zip")).count(), 3, "a partly selected set stays open");
    shot(h, "b6-volume-set-part");
    h.state_mut().pane_mut().selected.clear();
}

#[test]
#[ignore]
fn mouse_screens() {
    let _shared = GLOBALS.read().unwrap_or_else(|e| e.into_inner());
    let dir = std::env::var_os("POLKA_TEST_DIR").map(PathBuf::from).expect("POLKA_TEST_DIR");
    let mut h = harness(dir);
    mouse(&mut h);
}

/// The sidebar: drives (from a saved lsblk listing; udisks isn't really
/// called), any place's own icon, emptying the trash, the language.
fn sidebar_more(h: &mut Harness<'static, App>) {
    use crate::app::{Cmd, Overlay, row};
    use crate::i18n::tr;
    let dir = std::fs::canonicalize(std::env::var_os("POLKA_TEST_DIR").unwrap()).unwrap();
    let fixture = dir.join("lsblk.json");
    std::fs::write(
        &fixture,
        r#"{"blockdevices":[
          {"name":"sdz","path":"/dev/sdz","fstype":null,"mountpoints":[null],"rm":true,"hotplug":true,"type":"disk","rota":true,"size":32000000000,"children":[
            {"name":"sdz1","path":"/dev/sdz1","uuid":"1234-ABCD","label":"STICK","fstype":"exfat","mountpoints":[null],"rm":true,"hotplug":true,"type":"part","rota":true,"size":32000000000}]},
          {"name":"sdy","path":"/dev/sdy","fstype":null,"mountpoints":[null],"rm":false,"hotplug":false,"type":"disk","rota":true,"size":2000000000000,"children":[
            {"name":"sdy1","path":"/dev/sdy1","uuid":"9999","fstype":"ntfs","mountpoints":[null],"rm":false,"hotplug":false,"type":"part","rota":true,"size":2000000000000}]}
        ]}"#,
    )
    .unwrap();
    unsafe { std::env::set_var("POLKA_LSBLK", &fixture) };
    h.state_mut().overlay = None;
    h.state_mut().refresh_sidebar();
    let find = |h: &Harness<'static, App>, label: &str| h.state().side_items.iter().position(|s| s.label == label).unwrap_or_else(|| panic!("no {label} in the sidebar"));
    let stick = find(h, "STICK");
    let big = h.state().side_items.iter().position(|s| s.drive.as_ref().is_some_and(|d| d.dev == "/dev/sdy1")).unwrap();
    assert!(h.state().side_items[big].label.starts_with(tr("Drive")));
    // Drives come before the tools.
    let tools = h.state().side_items.iter().position(|s| s.usage).unwrap();
    assert!(stick < tools && h.state().side_items[stick].section == "Drives");
    h.state_mut().focus_sidebar();
    h.state_mut().side_cursor = stick;
    press(h, &[Action::Actions]);
    let labels = |h: &Harness<'static, App>| match &h.state().overlay {
        Some(Overlay::Menu(m)) => m.items.iter().map(|i| i.label.clone()).collect::<Vec<_>>(),
        _ => Vec::new(),
    };
    let menu = labels(h);
    assert!(menu.contains(&tr("Mount").to_string()) && menu.contains(&tr("Eject").to_string()) && menu.contains(&tr("Choose icon…").to_string()), "{menu:?}");
    shot(h, "c0-drive-menu");
    press(h, &[Action::Back]);
    // ✕ on an unmounted drive mounts it (through udisks).
    crate::drives::RAN.lock().unwrap().clear();
    press(h, &[Action::Accept]);
    for _ in 0..20 {
        settle(h);
        if !crate::drives::RAN.lock().unwrap().is_empty() {
            break;
        }
    }
    assert_eq!(crate::drives::RAN.lock().unwrap().first().map(String::as_str), Some("udisksctl mount -b /dev/sdz1"));
    h.state_mut().run(Cmd::DriveEject(stick));
    settle(h);
    assert!(crate::drives::RAN.lock().unwrap().iter().any(|c| c == "udisksctl power-off -b /dev/sdz"), "{:?}", crate::drives::RAN.lock().unwrap());
    // Mounting opened it in the pane; back to the sidebar.
    assert!(h.state().focus == crate::app::Focus::Panes);
    h.state_mut().focus_sidebar();
    // The internal disk can't be ejected.
    h.state_mut().side_cursor = big;
    press(h, &[Action::Actions]);
    let menu = labels(h);
    assert!(menu.contains(&tr("Mount").to_string()) && !menu.contains(&tr("Eject").to_string()), "{menu:?}");
    press(h, &[Action::Back]);

    // Any place takes its own icon: Home here.
    let home = find(h, tr("Home"));
    h.state_mut().side_cursor = home;
    press(h, &[Action::Actions]);
    assert!(labels(h).contains(&tr("Choose icon…").to_string()));
    press(h, &[Action::Back]);
    let home_path = dirs::home_dir().unwrap();
    h.state_mut().run(Cmd::SetPinIcon(home_path.clone(), Some("folder-red".into())));
    assert_eq!(h.state().side_items[find(h, tr("Home"))].custom_icon.as_deref(), Some("folder-red"));
    // A drive's icon sticks to its UUID.
    h.state_mut().run(Cmd::SetPinIcon("dev:1234-ABCD".into(), Some("media-flash".into())));
    assert_eq!(h.state().side_items[find(h, "STICK")].custom_icon.as_deref(), Some("media-flash"));
    settle(h);
    shot(h, "c1-sidebar-drives-icons");
    h.state_mut().run(Cmd::SetPinIcon(home_path, None));
    h.state_mut().run(Cmd::SetPinIcon("dev:1234-ABCD".into(), None));

    // The trash: a full bin, emptied after asking.
    let trash = dirs::data_dir().unwrap().join("Trash");
    assert!(trash.starts_with(std::env::temp_dir()), "not the test's own trash: {trash:?}");
    for n in ["old.txt", "older.txt"] {
        std::fs::write(trash.join("files").join(n), "x").unwrap();
        std::fs::write(trash.join("info").join(format!("{n}.trashinfo")), "[Trash Info]\n").unwrap();
    }
    std::fs::create_dir_all(trash.join("files/dir/sub")).unwrap();
    h.state_mut().refresh_sidebar();
    let bin = find(h, tr("Trash"));
    assert_eq!(h.state().side_items[bin].icon[0], "user-trash-full");
    h.state_mut().side_cursor = bin;
    press(h, &[Action::Actions]);
    let menu = labels(h);
    let at = menu.iter().position(|l| l == tr("Empty trash…")).expect("no Empty trash");
    for _ in 0..at {
        press(h, &[Action::Down]);
    }
    press(h, &[Action::Accept]);
    shot(h, "c2-empty-trash-ask");
    press(h, &[Action::Accept]);
    for _ in 0..20 {
        settle(h);
        if std::fs::read_dir(trash.join("files")).unwrap().count() == 0 {
            break;
        }
    }
    assert_eq!(std::fs::read_dir(trash.join("files")).unwrap().count(), 0);
    assert_eq!(std::fs::read_dir(trash.join("info")).unwrap().count(), 0);
    settle(h);
    assert_eq!(h.state().side_items[find(h, tr("Trash"))].icon[0], "user-trash");

    // Operations under way show their progress.
    h.state_mut().jobs.push(std::sync::Arc::new(crate::ops::Job::shown(tr("Copying"), "Music", 1_400_000_000, 3_600_000_000, "album/03 - Track.flac", 20)));
    h.state_mut().jobs.push(std::sync::Arc::new(crate::ops::Job::shown(tr("Deleting"), "", 0, 0, "", 2)));
    // A cancelled move being taken back: said plainly, no ✖.
    let back = crate::ops::Job::shown(tr("Moving"), "Videos", 12, 40, "film.mkv", 30);
    back.rolling_back.store(true, std::sync::atomic::Ordering::Relaxed);
    back.items.store(true, std::sync::atomic::Ordering::Relaxed);
    h.state_mut().jobs.push(std::sync::Arc::new(back));
    settle(h);
    {
        use egui_kittest::kittest::Queryable;
        assert!(h.query_by_label(tr("Rolling back the move")).is_some(), "rollback not shown");
        assert_eq!(h.query_all_by_label("✖").count(), 2, "the rollback has a ✖");
    }
    shot(h, "c7-progress");
    h.state_mut().jobs.clear();

    // Languages: from the settings, live.
    let before = h.state().cfg.language.clone();
    crate::i18n::set(Some("de"));
    h.state_mut().cfg.language = Some("de".into());
    h.state_mut().refresh_sidebar();
    h.state_mut().run(Cmd::Settings);
    if let Some(Overlay::Settings(st)) = h.state_mut().overlay.as_mut() {
        st.go_to_row(row::LANGUAGE);
    }
    press(h, &[Action::Right]);
    assert_eq!(h.state().cfg.language.as_deref(), Some("es"));
    assert_eq!(crate::i18n::current(), "es");
    settle(h);
    shot(h, "c3-settings-spanish");
    close_settings(h);
    h.state_mut().run(Cmd::Settings);
    settle(h);
    shot(h, "c3b-settings-spanish-again");
    press(h, &[Action::Back]);
    for code in ["zh", "ja", "ko", "uk", "fr", "de"] {
        crate::i18n::set(Some(code));
        h.state_mut().refresh_sidebar();
        settle(h);
        shot(h, &format!("c4-lang-{code}"));
    }
    // German runs long: the settings and a menu.
    h.state_mut().run(Cmd::Settings);
    if let Some(Overlay::Settings(st)) = h.state_mut().overlay.as_mut() {
        st.go(crate::app::SETTINGS_CATS - 1, 1);
    }
    h.state_mut().ctx.data_mut(|d| d.insert_temp(egui::Id::new("settings-reveal"), true));
    settle(h);
    shot(h, "c5-settings-de");
    press(h, &[Action::Back]);
    press(h, &[Action::Actions]);
    shot(h, "c6-menu-de");
    press(h, &[Action::Back]);
    h.state_mut().cfg.language = before.clone();
    crate::i18n::set(before.as_deref());
    h.state_mut().refresh_sidebar();
    unsafe { std::env::remove_var("POLKA_LSBLK") };
    h.state_mut().refresh_sidebar();
}

#[test]
#[ignore]
fn sidebar_screens() {
    // Switches the language and the drives for the whole process.
    let _alone = GLOBALS.write().unwrap_or_else(|e| e.into_inner());
    let dir = std::env::var_os("POLKA_TEST_DIR").map(PathBuf::from).expect("POLKA_TEST_DIR");
    let mut h = harness(dir);
    sidebar_more(&mut h);
}

/// What the current terminal shows (the screen, not the scrollback).
fn term_screen(h: &Harness<'static, App>) -> String {
    use alacritty_terminal::grid::Dimensions;
    use alacritty_terminal::index::{Column, Line, Point};
    let t = h.state().cur_tab().term.as_deref().expect("terminal");
    let s = t.cur().expect("shell");
    let term = s.term.lock();
    let mut out = String::new();
    for l in 0..term.screen_lines() as i32 {
        let row: String = (0..term.columns()).map(|c| term.grid()[Point::new(Line(l), Column(c))].c).collect();
        out.push_str(&row);
        out.push('\n');
    }
    out
}

/// Steps until the terminal shows `what` (`n` times).
fn term_wait(h: &mut Harness<'static, App>, what: &str, n: usize) {
    for _ in 0..150 {
        h.step();
        if term_screen(h).matches(what).count() >= n {
            return;
        }
        std::thread::sleep(std::time::Duration::from_millis(40));
    }
    let t = h.state().cur_tab().term.as_deref().unwrap();
    let s = t.cur().unwrap();
    let st = std::fs::read_to_string(format!("/proc/{}/status", s.pid)).unwrap_or_default();
    let cmd = std::fs::read_to_string(format!("/proc/{}/cmdline", s.pid)).unwrap_or_default();
    panic!("terminal never showed {what:?} x{n} (pid {} exited {} title {:?} cmd {cmd:?} {}):\n{}", s.pid, s.exited, s.title, st.lines().take(3).collect::<Vec<_>>().join(" "), term_screen(h));
}

/// The terminal page: typing, running from the pad, interrupting, history,
/// saved commands, quick keys for a program, choosing text to copy, paste,
/// its own tabs and settings, leaving it with a held ○, and exit.
fn terminal(h: &mut Harness<'static, App>) {
    use crate::app::{Cmd, Focus, Overlay};
    use egui::{Key, Modifiers};
    let dir = std::fs::canonicalize(std::env::var_os("POLKA_TEST_DIR").unwrap()).unwrap();
    // A plain shell with a plain prompt, whatever the user has.
    let sh = dir.join("test-shell.sh");
    std::fs::write(&sh, "#!/bin/sh\nexport PS1='$ ' HISTFILE=/dev/null\nexec bash --norc --noprofile\n").unwrap();
    use std::os::unix::fs::PermissionsExt;
    std::fs::set_permissions(&sh, std::fs::Permissions::from_mode(0o755)).unwrap();
    std::fs::write(dir.join("pager.txt"), (1..200).map(|i| format!("line {i}\n")).collect::<String>()).unwrap();
    h.state_mut().cfg.terminal.shell = Some(sh.display().to_string());
    let cfg = h.state().cfg.clone();
    h.state_mut().pane_mut().navigate(crate::vfs::Location::Local(dir.clone()), None, &cfg);
    settle(h);
    // From the sidebar.
    let i = h.state().side_items.iter().position(|it| it.term).expect("terminal in the sidebar");
    h.state_mut().side_cursor = i;
    h.state_mut().focus = Focus::Sidebar;
    press(h, &[Action::Accept]);
    assert!(h.state().term_shown());
    // The sidebar keeps the focus; → goes over.
    assert!(h.state().focus == Focus::Sidebar);
    press(h, &[Action::Right]);
    assert!(h.state().focus == Focus::Panes);
    term_wait(h, "$ ", 1);
    // Keyboard.
    type_text(h, "echo hel''lo");
    key(h, Key::Enter, Modifiers::NONE);
    term_wait(h, "hello", 1);
    shot(h, "t0-terminal");
    // Holding a button: △ history, ⧉ saved commands, ✕ Enter.
    let hold = |h: &mut Harness<'static, App>, a: Action| {
        h.state_mut().handle(Input::Press(a));
        for _ in 0..16 {
            h.step();
            std::thread::sleep(std::time::Duration::from_millis(40));
        }
        h.state_mut().handle(Input::Release(a));
        settle(h);
    };
    // □ erases what's typed: one character, or the part marked with □ held
    // and the arrows.
    type_text(h, "echo abcdef");
    term_wait(h, "abcdef", 1);
    press(h, &[Action::Select]);
    term_wait(h, "echo abcde ", 1);
    h.state_mut().handle(Input::Press(Action::Select));
    press(h, &[Action::Left, Action::Left]);
    h.state_mut().handle(Input::Release(Action::Select));
    settle(h);
    assert!(h.state().cur_tab().term.as_ref().unwrap().cur().unwrap().term.lock().selection.is_some(), "nothing marked");
    shot(h, "t0b-marked");
    press(h, &[Action::Select]);
    hold(h, Action::Accept);
    term_wait(h, "\nabc ", 1);
    // ✕: the pad's keyboard types straight into the shell, keys as pressed;
    // the terminal makes room for it (a full screen keeps its prompt).
    h.state_mut().run(Cmd::TermRun("seq 1 60".into()));
    term_wait(h, "\n60", 1);
    let rows = h.state().cur_tab().term.as_ref().unwrap().grid.1;
    press(h, &[Action::Accept]);
    settle(h);
    let fewer = h.state().cur_tab().term.as_ref().unwrap().grid.1;
    assert!(fewer + 5 < rows, "{rows} rows → {fewer}");
    assert!(matches!(&h.state().overlay, Some(Overlay::Osk(k)) if k.live()));
    use crate::app::OskKey;
    for c in "echo pad-runx".chars() {
        h.state_mut().osk_key(if c == ' ' { OskKey::Space } else { OskKey::Char(c) });
    }
    term_wait(h, "echo pad-runx", 1);
    // □ on the keyboard erases at once; Shift gives the key's other symbol.
    press(h, &[Action::Select]);
    term_wait(h, "echo pad-run ", 1);
    press(h, &[Action::LeftTrigger]);
    if let Some(Overlay::Osk(k)) = h.state_mut().overlay.as_mut() {
        // English: Shift+1 is "!".
        (k.row, k.col, k.layout) = (0, 1, 0);
    }
    press(h, &[Action::Accept]);
    term_wait(h, "echo pad-run!", 1);
    shot(h, "t1-live-keyboard");
    press(h, &[Action::Select]);
    press(h, &[Action::Back]);
    assert!(h.state().overlay.is_none());
    hold(h, Action::Accept);
    term_wait(h, "\npad-run", 1);
    // Interrupt from the menu.
    h.state_mut().run(Cmd::TermRun("clear".into()));
    for _ in 0..50 {
        if term_screen(h).matches("$ ").count() == 1 {
            break;
        }
        settle(h);
    }
    h.state_mut().run(Cmd::TermRun("sleep 30".into()));
    term_wait(h, "sleep 30", 1);
    press(h, &[Action::Actions]);
    shot(h, "t2-menu");
    menu_pick(h, crate::i18n::tr("Interrupt (Ctrl+C)"));
    term_wait(h, "$ ", 2);
    // History: △ held; what was run from here comes back.
    hold(h, Action::Actions);
    let Some(Overlay::Menu(m)) = h.state().overlay.as_ref() else { panic!("no history") };
    assert_eq!(m.title, crate::i18n::tr("Command history"));
    shot(h, "t3-history");
    menu_pick(h, "sleep 30");
    menu_pick(h, crate::i18n::tr("Save"));
    assert_eq!(h.state().cfg.terminal.saved, vec!["sleep 30".to_string()]);
    // Saved commands (⧉ held): a new one from the keyboard, then run.
    hold(h, Action::View);
    let Some(Overlay::Menu(m)) = h.state().overlay.as_ref() else { panic!("no saved commands") };
    assert_eq!(m.title, crate::i18n::tr("Saved commands"));
    menu_pick(h, crate::i18n::tr("Save a new command…"));
    osk_type(h, "echo saved-one");
    press(h, &[Action::Menu]);
    h.state_mut().run(Cmd::TermSavedMenu);
    shot(h, "t4-saved");
    menu_pick(h, "echo saved-one");
    // Put in, not run: Enter is ✕ held.
    menu_pick(h, crate::i18n::tr("Insert"));
    assert!(term_screen(h).matches("saved-one").count() == 1);
    hold(h, Action::Accept);
    term_wait(h, "saved-one", 2);
    // Quick keys know the pager and quit it.
    h.state_mut().run(Cmd::TermRun("less pager.txt".into()));
    term_wait(h, "line 20", 1);
    press(h, &[Action::RightTrigger]);
    // A page on: the first line shown isn't line 1 any more.
    for _ in 0..100 {
        if !term_screen(h).starts_with("line 1 ") {
            break;
        }
        settle(h);
    }
    let paged = term_screen(h);
    assert!(!paged.starts_with("line 1 "), "not paged:\n{paged}");
    press(h, &[Action::View]);
    let Some(Overlay::TermKeys(q)) = h.state().overlay.as_ref() else { panic!("no quick keys") };
    assert!(q.title.contains("less"), "{}", q.title);
    let qi = q.keys.iter().position(|k| k.label == "q").unwrap();
    shot(h, "t5-quick-keys-less");
    if let Some(Overlay::TermKeys(q)) = h.state_mut().overlay.as_mut() {
        q.cursor = qi;
    }
    press(h, &[Action::Select]);
    assert!(h.state().overlay.is_none());
    term_wait(h, "$ ", 1);
    assert!(!term_screen(h).contains(paged.lines().next().unwrap()), "{}", term_screen(h));
    // Choosing text with the pad.
    h.state_mut().run(Cmd::TermRun("echo copy-me-please".into()));
    term_wait(h, "copy-me-please", 2);
    h.state_mut().run(Cmd::TermSelect);
    press(h, &[Action::Up, Action::Home, Action::Select, Action::End]);
    shot(h, "t6-select");
    press(h, &[Action::Accept]);
    assert_eq!(h.state().text_clip.as_deref().map(str::trim), Some("copy-me-please"));
    assert!(!h.state().cur_tab().term.as_ref().unwrap().selecting);
    // Paste (what was copied here: no system clipboard in tests).
    h.state_mut().text_clip = Some("echo pasted-text".into());
    h.state_mut().run(Cmd::TermPaste);
    hold(h, Action::Accept);
    term_wait(h, "pasted-text", 2);
    // Ctrl+Insert copies what's marked (it isn't Ctrl+C), Shift+Insert pastes.
    h.state_mut().run(Cmd::TermSelect);
    press(h, &[Action::Up, Action::Home, Action::Select, Action::End]);
    h.state_mut().text_clip = None;
    insert(h, egui::Modifiers::CTRL);
    assert_eq!(h.state().text_clip.as_deref().map(str::trim), Some("pasted-text"));
    press(h, &[Action::Back]);
    h.state_mut().text_clip = Some("echo by-insert".into());
    insert(h, egui::Modifiers::SHIFT);
    hold(h, Action::Accept);
    term_wait(h, "by-insert", 2);
    // Colours and box drawing.
    h.state_mut().run(Cmd::TermRun("printf '\\e[31mred \\e[1;32mbold-green \\e[44m blue-bg \\e[0m\\n┌──┬──┐\\n│ab│cd│\\n└──┴──┘\\n▁▂▃▄▅▆▇█ ⣿⡇⠁\\n'".into()));
    term_wait(h, "blue-bg", 2);
    shot(h, "t7-colours");
    // A real full-screen program, when there is one.
    for prog in crate::terminal::installed(&["htop", "btop"]) {
        h.state_mut().run(Cmd::TermRun(prog.into()));
        for _ in 0..40 {
            h.step();
            std::thread::sleep(std::time::Duration::from_millis(50));
        }
        settle(h);
        shot(h, &format!("t7-{prog}"));
        press(h, &[Action::View]);
        let Some(Overlay::TermKeys(q)) = h.state().overlay.as_ref() else { panic!("no quick keys") };
        assert!(q.title.contains(if prog == "htop" { "htop" } else { "btop" }), "{}", q.title);
        shot(h, &format!("t7-{prog}-keys"));
        press(h, &[Action::Back]);
        h.state_mut().run(Cmd::TermType("q".into()));
        term_wait(h, "$ ", 1);
    }
    // A second shell, its own tabs.
    h.state_mut().run(Cmd::TermNew);
    term_wait(h, "$ ", 1);
    assert_eq!(h.state().cur_tab().term.as_ref().unwrap().sessions.len(), 2);
    shot(h, "t8-two-tabs");
    h.state_mut().run(Cmd::TermSwitch(0));
    settle(h);
    // Settings beside the terminal.
    h.state_mut().run(Cmd::TermSettings);
    press(h, &[Action::Right]);
    assert_ne!(h.state().cfg.terminal.scheme, "Polka");
    shot(h, "t9-settings");
    press(h, &[Action::Down, Action::Down, Action::Right]);
    assert_eq!(h.state().cfg.terminal.font_size, 15.0);
    press(h, &[Action::Back]);
    // Mouse: drag over the first line picks its text.
    let t = h.state().cur_tab().term.as_deref().unwrap();
    let (cw, ch) = t.cell;
    let _ = (cw, ch);
    // Held ○ leaves for the sidebar; the shells keep running.
    h.state_mut().handle(Input::Press(Action::Back));
    for _ in 0..16 {
        h.step();
        std::thread::sleep(std::time::Duration::from_millis(40));
    }
    h.state_mut().handle(Input::Release(Action::Back));
    assert!(h.state().focus == Focus::Sidebar);
    h.state_mut().focus = Focus::Panes;
    // Back to files and in again: the same shells.
    h.state_mut().run(Cmd::TermHide);
    settle(h);
    assert!(!h.state().term_shown());
    h.state_mut().run(Cmd::TermOpen(None));
    assert_eq!(h.state().cur_tab().term.as_ref().unwrap().sessions.len(), 2);
    // exit closes a tab; the last one closes the page.
    for _ in 0..2 {
        type_text(h, "exit");
        key(h, Key::Enter, Modifiers::NONE);
        for _ in 0..50 {
            settle(h);
            let n = h.state().cur_tab().term.as_ref().map_or(0, |t| t.sessions.len());
            if n < 2 {
                break;
            }
        }
    }
    for _ in 0..50 {
        if h.state().cur_tab().term.is_none() {
            break;
        }
        settle(h);
    }
    assert!(h.state().cur_tab().term.is_none());
}

#[test]
#[ignore]
fn terminal_screens() {
    let _shared = GLOBALS.read().unwrap_or_else(|e| e.into_inner());
    let dir = std::env::var_os("POLKA_TEST_DIR").map(PathBuf::from).expect("POLKA_TEST_DIR");
    let mut h = harness(dir);
    terminal(&mut h);
}

/// A Steam install of its own: two libraries, a game without a manifest,
/// prefixes named by a manifest, a non-Steam shortcut and the app cache.
fn fake_steam(root: &std::path::Path) {
    let w = |p: std::path::PathBuf, s: &[u8]| {
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(p, s).unwrap();
    };
    let lib2 = root.join("library2");
    w(
        root.join("steamapps/libraryfolders.vdf"),
        format!("\"libraryfolders\"\n{{\n\t\"0\"\n\t{{\n\t\t\"path\"\t\t\"{}\"\n\t}}\n\t\"1\"\n\t{{\n\t\t\"path\"\t\t\"{}\"\n\t}}\n}}\n", root.display(), lib2.display()).as_bytes(),
    );
    let manifest = |id: u32, name: &str, dir: &str| format!("\"AppState\"\n{{\n\t\"appid\"\t\t\"{id}\"\n\t\"name\"\t\t\"{name}\"\n\t\"installdir\"\t\t\"{dir}\"\n}}\n");
    w(root.join("steamapps/appmanifest_10.acf"), manifest(10, "Counter-Strike", "Counter-Strike").as_bytes());
    w(root.join("steamapps/common/Counter-Strike/hl.exe"), b"MZ");
    w(root.join("steamapps/common/Orphan Folder/readme.txt"), b"hi");
    w(lib2.join("steamapps/appmanifest_20.acf"), manifest(20, "Half-Life 2", "Half-Life 2").as_bytes());
    w(lib2.join("steamapps/common/Half-Life 2/hl2.exe"), b"MZ");
    for id in ["10", "3000000000", "555", "777", "0"] {
        std::fs::create_dir_all(root.join("steamapps/compatdata").join(id).join("pfx/drive_c/users")).unwrap();
    }
    // shortcuts.vdf: { shortcuts { 0 { appid 3000000000  AppName "My Game" } } }
    let mut b = vec![0x00];
    b.extend(b"shortcuts\0");
    b.push(0x00);
    b.extend(b"0\0");
    b.push(0x02);
    b.extend(b"appid\0");
    b.extend(3_000_000_000u32.to_le_bytes());
    b.push(0x01);
    b.extend(b"AppName\0My Game\0");
    b.extend([0x08, 0x08, 0x08]);
    w(root.join("userdata/42/config/shortcuts.vdf"), &b);
    // appinfo.vdf v29 with one app: 555 is Portal.
    let mut kv = vec![0x00];
    kv.extend(0u32.to_le_bytes()); // appinfo
    kv.push(0x00);
    kv.extend(1u32.to_le_bytes()); // common
    kv.push(0x01);
    kv.extend(2u32.to_le_bytes()); // name
    kv.extend(b"Portal\0");
    kv.extend([0x08, 0x08, 0x08]);
    let mut entry = Vec::new();
    entry.extend([0u8; 4 + 4 + 8 + 20 + 4 + 20]);
    entry.extend(&kv);
    let mut a = Vec::new();
    a.extend(0x0756_4429u32.to_le_bytes());
    a.extend(1u32.to_le_bytes());
    let table_at = 16 + 4 + 4 + entry.len() + 4;
    a.extend((table_at as u64).to_le_bytes());
    a.extend(555u32.to_le_bytes());
    a.extend((entry.len() as u32).to_le_bytes());
    a.extend(&entry);
    a.extend(0u32.to_le_bytes());
    a.extend(3u32.to_le_bytes());
    a.extend(b"appinfo\0common\0name\0");
    w(root.join("appcache/appinfo.vdf"), &a);
    // Counter-Strike's icon in the newer cache layout.
    let icon = root.join("appcache/librarycache/10/0123456789abcdef0123456789abcdef01234567.jpg");
    std::fs::create_dir_all(icon.parent().unwrap()).unwrap();
    image::RgbImage::from_fn(32, 32, |x, y| image::Rgb([200, (x * 8) as u8, (y * 8) as u8])).save(&icon).unwrap();
    // Screenshots of Half-Life 2, and Counter-Strike's recordings: a
    // background one and a clip (DASH, as Steam writes them).
    let shots = root.join("userdata/42/760/remote/20/screenshots");
    for n in ["20261025173001_1.jpg", "20261025173005_1.jpg"] {
        std::fs::create_dir_all(shots.join("thumbnails")).unwrap();
        image::RgbImage::from_fn(64, 36, |x, _| image::Rgb([(x * 4) as u8, 120, 200])).save(shots.join(n)).unwrap();
    }
    let rec = root.join("userdata/42/gamerecordings");
    for dir in ["video/bg_10_20261024_090102", "clips/clip_10_20261025_173007/video/bg_10_20261025_172900"] {
        let d = rec.join(dir);
        std::fs::create_dir_all(&d).unwrap();
        let ok = std::process::Command::new("ffmpeg")
            .args(["-loglevel", "error", "-y", "-f", "lavfi", "-i", "testsrc=size=320x180:rate=30", "-t", "2", "-c:v", "libx264", "-f", "dash", "-seg_duration", "1"])
            .arg(d.join("session.mpd"))
            .status()
            .is_ok_and(|s| s.success());
        if !ok {
            w(d.join("session.mpd"), b"<MPD/>");
        }
    }
}

/// Steam in the sidebar: its games and prefixes by name, in and back out.
fn steam(h: &mut Harness<'static, App>) {
    use crate::app::Focus;
    use crate::i18n::tr;
    use crate::steam::View;
    use crate::vfs::Location;
    let dir = std::fs::canonicalize(std::env::var_os("POLKA_TEST_DIR").unwrap()).unwrap();
    let root = dir.join("fake-steam");
    fake_steam(&root);
    // A real exe with an icon, named like the game, gives it its icon.
    let exe = dir.join("Townfall.exe");
    let game_exe = root.join("steamapps/common/Counter-Strike/Counter-Strike.exe");
    if exe.exists() {
        std::fs::copy(&exe, &game_exe).unwrap();
    }
    unsafe { std::env::set_var("POLKA_STEAM_ROOT", &root) };
    h.state_mut().refresh_sidebar();
    let i = h.state().side_items.iter().position(|it| it.loc == Location::Steam(View::Root)).expect("Steam in the sidebar");
    h.state_mut().side_cursor = i;
    h.state_mut().focus = Focus::Sidebar;
    press(h, &[Action::Accept]);
    assert!(h.state().focus == Focus::Sidebar);
    press(h, &[Action::Right]);
    let names = |h: &Harness<'static, App>| h.state().pane().entries.iter().map(|e| e.name.clone()).collect::<Vec<_>>();
    assert_eq!(h.state().pane().loc, Location::Steam(View::Root));
    assert_eq!(names(h), vec![tr("Games").to_string(), tr("Prefixes").to_string(), tr("Screenshots").to_string(), tr("Recordings").to_string()]);
    shot(h, "s0-steam");
    // Games from both libraries, one without a manifest by its folder.
    press(h, &[Action::Accept]);
    assert_eq!(h.state().pane().loc, Location::Steam(View::Games));
    assert_eq!(names(h), vec!["Counter-Strike", "Half-Life 2", "Orphan Folder"]);
    if exe.exists() {
        let cs = std::fs::canonicalize(root.join("steamapps/common/Counter-Strike")).unwrap();
        let (picked, _) = crate::steam::icon(&cs).unwrap();
        assert_eq!(picked.as_deref(), Some(std::fs::canonicalize(&game_exe).unwrap().as_path()));
        settle(h);
    }
    shot(h, "s1-games");
    press(h, &[Action::Down, Action::Accept]);
    let hl2 = std::fs::canonicalize(root.join("library2/steamapps/common/Half-Life 2")).unwrap();
    assert_eq!(h.state().pane().loc, Location::Local(hl2));
    assert_eq!(names(h), vec!["hl2.exe"]);
    // Back up lands in the games list on the game.
    press(h, &[Action::Back]);
    assert_eq!(h.state().pane().loc, Location::Steam(View::Games));
    assert_eq!(h.state().pane().current().unwrap().name, "Half-Life 2");
    press(h, &[Action::Back]);
    assert_eq!(h.state().pane().loc, Location::Steam(View::Root));
    // Prefixes by game: a manifest, a non-Steam shortcut, the app cache.
    press(h, &[Action::Down, Action::Accept]);
    assert_eq!(h.state().pane().loc, Location::Steam(View::Prefixes));
    let mut got = names(h);
    got.sort();
    let unknown = format!("{} 777", tr("Unknown game"));
    let mut want = vec!["Counter-Strike".to_string(), "My Game".into(), "Portal".into(), tr("Shared prefix").to_string(), unknown];
    want.sort();
    assert_eq!(got, want);
    shot(h, "s2-prefixes");
    let mg = h.state().pane().entries.iter().position(|e| e.name == "My Game").unwrap();
    h.state_mut().pane_mut().set_cursor(mg);
    press(h, &[Action::Accept, Action::Accept]);
    let pfx = std::fs::canonicalize(root.join("steamapps/compatdata/3000000000/pfx")).unwrap();
    assert_eq!(h.state().pane().loc, Location::Local(pfx));
    let crumbs: Vec<String> = h.state().pane().loc.crumbs().into_iter().map(|(l, _)| l).collect();
    assert_eq!(crumbs, vec!["Steam".to_string(), tr("Prefixes").to_string(), "My Game".into(), "pfx".into()]);
    shot(h, "s3-prefix-inside");
    press(h, &[Action::Back, Action::Back]);
    assert_eq!(h.state().pane().loc, Location::Steam(View::Prefixes));
    // Screenshots by game: the real folder.
    press(h, &[Action::Back]);
    press(h, &[Action::Down, Action::Accept]);
    assert_eq!(h.state().pane().loc, Location::Steam(View::Screenshots));
    assert_eq!(names(h), vec!["Half-Life 2"]);
    press(h, &[Action::Accept]);
    let shots = std::fs::canonicalize(root.join("userdata/42/760/remote/20/screenshots")).unwrap();
    assert_eq!(h.state().pane().loc, Location::Local(shots));
    settle(h);
    shot(h, "s4-screenshots");
    press(h, &[Action::Back]);
    assert_eq!(h.state().pane().loc, Location::Steam(View::Screenshots));
    // Recordings by game, then each one, newest first; one plays.
    press(h, &[Action::Back]);
    press(h, &[Action::Down, Action::Accept]);
    assert_eq!(h.state().pane().loc, Location::Steam(View::Recordings));
    assert_eq!(names(h), vec!["Counter-Strike"]);
    press(h, &[Action::Accept]);
    assert_eq!(h.state().pane().loc, Location::Steam(View::Recorded(10)));
    assert_eq!(names(h), vec![format!("2026-10-25 17:30:07 · {}", tr("Clip")), "2026-10-24 09:01:02".to_string()]);
    let crumbs: Vec<String> = h.state().pane().loc.crumbs().into_iter().map(|(l, _)| l).collect();
    assert_eq!(crumbs, vec!["Steam".to_string(), tr("Recordings").to_string(), "Counter-Strike".into()]);
    settle(h);
    shot(h, "s5-recordings");
    press(h, &[Action::Accept]);
    assert!(h.state().tabs[h.state().tab].viewer.is_some(), "the recording didn't open");
    for _ in 0..20 {
        std::thread::sleep(std::time::Duration::from_millis(50));
        h.step();
    }
    shot(h, "s6-recording-plays");
    press(h, &[Action::Back]);
    // △ → Convert…: into Videos/Steam, by game and time, as it is (MP4).
    assert_eq!(h.state().pane().loc, Location::Steam(View::Recorded(10)));
    let videos = dir.join("videos");
    let _ = std::fs::remove_dir_all(&videos);
    let cfg_home = std::env::var_os("XDG_CONFIG_HOME").map(PathBuf::from).unwrap();
    std::fs::write(cfg_home.join("user-dirs.dirs"), format!("XDG_VIDEOS_DIR=\"{}\"\n", videos.display())).unwrap();
    press(h, &[Action::Actions]);
    let labels: Vec<(String, bool)> = match &h.state().overlay {
        Some(crate::app::Overlay::Menu(m)) => m.items.iter().map(|i| (i.label.clone(), i.enabled)).collect(),
        _ => Vec::new(),
    };
    assert!(labels.iter().any(|(l, on)| l == tr("Convert…") && *on), "no Convert…: {labels:?}");
    h.state_mut().overlay = None;
    h.state_mut().run(crate::app::Cmd::ConvertAsk);
    settle(h);
    shot(h, "s7-recording-convert");
    match &h.state().overlay {
        Some(crate::app::Overlay::Convert(d)) => assert_eq!(d.groups[0].target(), crate::convert::Target::Mp4),
        _ => panic!("no convert dialog"),
    }
    h.state_mut().convert_start();
    wait_jobs(h);
    let out = videos.join(format!("Steam/Counter-Strike 2026-10-25 17-30-07 · {}.mp4", tr("Clip")));
    let probe = std::process::Command::new("ffprobe").args(["-v", "error", "-show_entries", "stream=codec_name", "-of", "csv=p=0"]).arg(&out).output().unwrap();
    assert_eq!(String::from_utf8_lossy(&probe.stdout).trim(), "h264", "{}", out.display());
    let _ = std::fs::remove_file(cfg_home.join("user-dirs.dirs"));
    press(h, &[Action::Back]);
    assert_eq!(h.state().pane().loc, Location::Steam(View::Recordings));
    unsafe { std::env::remove_var("POLKA_STEAM_ROOT") };
    h.state_mut().refresh_sidebar();
}

#[test]
#[ignore]
fn steam_screens() {
    // Points Steam at a fake one for the whole process.
    let _alone = GLOBALS.write().unwrap_or_else(|e| e.into_inner());
    let dir = std::env::var_os("POLKA_TEST_DIR").map(PathBuf::from).expect("POLKA_TEST_DIR");
    let mut h = harness(dir);
    steam(&mut h);
}

/// Drag and drop with other programs: files coming in onto a folder, a
/// drag passing by, ours leaving the window (handed to the system) and
/// coming back. The Wayland side is faked; egui gets what it would.
fn other_programs(h: &mut Harness<'static, App>) {
    use crate::dnd::Ev;
    use crate::i18n::tr;
    use crate::vfs::Location;
    use egui::{Event, Modifiers, PointerButton, Pos2, pos2, vec2};
    let base = std::fs::canonicalize(std::env::var_os("POLKA_TEST_DIR").unwrap()).unwrap();
    let dir = base.join("dnd");
    let ext = base.join("dnd-elsewhere");
    let _ = std::fs::remove_dir_all(&dir);
    let _ = std::fs::remove_dir_all(&ext);
    std::fs::create_dir_all(dir.join("In")).unwrap();
    std::fs::create_dir_all(&ext).unwrap();
    std::fs::write(dir.join("out.txt"), "going out\n").unwrap();
    for n in ["ext-a.txt", "ext b.txt"] {
        std::fs::write(ext.join(n), n).unwrap();
    }
    let (fake, tx, started) = crate::dnd::Dnd::fake();
    h.state_mut().dnd = Some(fake);
    let mut cfg = h.state().cfg.clone();
    cfg.dual = false;
    cfg.view = crate::config::ViewMode::List;
    h.state_mut().cfg = cfg.clone();
    h.state_mut().pane_mut().navigate(Location::Local(dir.clone()), None, &cfg);
    settle(h);
    // What the app would hand egui (kittest has no raw input hook).
    let feed = |h: &mut Harness<'static, App>| {
        for _ in 0..3 {
            h.step();
            let evs = std::mem::take(&mut h.state_mut().dnd_inject);
            for e in evs {
                h.event(e);
            }
            h.step();
        }
    };
    let rect_of = |h: &Harness<'static, App>, name: &str| {
        let p = h.state().pane();
        let i = p.entries.iter().position(|e| e.name == name).unwrap_or_else(|| panic!("{name} not shown"));
        let (_, row, hot) = *p.drawn.iter().find(|d| d.0 == i).expect("not drawn");
        (row, hot)
    };
    let menu = |h: &Harness<'static, App>| match &h.state().overlay {
        Some(crate::app::Overlay::Menu(m)) => (m.title.clone(), m.items.iter().map(|i| i.label.clone()).collect::<Vec<_>>()),
        _ => (String::new(), Vec::new()),
    };
    // Two files from elsewhere onto the folder: copy them in.
    let (row_in, _) = rect_of(h, "In");
    let c = row_in.center();
    tx.send(Ev::Enter { x: c.x - 150.0, y: c.y + 80.0, files: Some(vec![ext.join("ext-a.txt"), ext.join("ext b.txt")]) }).unwrap();
    feed(h);
    tx.send(Ev::Motion { x: c.x, y: c.y }).unwrap();
    feed(h);
    assert_eq!(h.state().drag.as_ref().map(|d| d.sources.len()), Some(2));
    shot(h, "d0-drag-in");
    tx.send(Ev::Drop).unwrap();
    feed(h);
    settle(h);
    let (title, labels) = menu(h);
    assert!(title.ends_with("→ In"), "{title}");
    assert_eq!(labels, [tr("Move here"), tr("Copy here"), tr("Create link here"), tr("Cancel")]);
    shot(h, "d1-drop-menu");
    menu_pick(h, tr("Copy here"));
    wait_jobs(h);
    assert!(dir.join("In/ext-a.txt").exists() && dir.join("In/ext b.txt").exists(), "not copied in");
    assert!(ext.join("ext-a.txt").exists(), "the originals stay");
    // A drag that only passes by leaves nothing behind.
    tx.send(Ev::Enter { x: c.x, y: c.y, files: Some(vec![ext.join("ext-a.txt")]) }).unwrap();
    feed(h);
    tx.send(Ev::Leave).unwrap();
    feed(h);
    settle(h);
    assert!(h.state().drag.is_none() && h.state().overlay.is_none());
    assert!(!h.ctx.input(|i| i.pointer.primary_down()), "button left down");
    // Ours pulled out of the window: the system's drag gets its path.
    let press_at = |h: &mut Harness<'static, App>, pos: Pos2, down: bool| {
        h.event(Event::PointerMoved(pos));
        h.event(Event::PointerButton { pos, button: PointerButton::Primary, pressed: down, modifiers: Modifiers::NONE });
        h.step();
    };
    let move_to = |h: &mut Harness<'static, App>, pos: Pos2| {
        h.event(Event::PointerMoved(pos));
        h.step();
    };
    let pull_out = |h: &mut Harness<'static, App>| {
        let (_, hot) = rect_of(h, "out.txt");
        press_at(h, hot.center(), true);
        move_to(h, hot.center() + vec2(8.0, 8.0));
        move_to(h, hot.center() + vec2(100.0, 40.0));
        move_to(h, pos2(1300.0, 300.0));
        move_to(h, pos2(1310.0, 305.0));
    };
    // Handed on while still over the window (another window on top of
    // ours only the compositor knows about).
    let (_, hot) = rect_of(h, "out.txt");
    press_at(h, hot.center(), true);
    move_to(h, hot.center() + vec2(8.0, 8.0));
    move_to(h, hot.center() + vec2(100.0, 40.0));
    assert!(h.ctx.content_rect().contains(hot.center() + vec2(100.0, 40.0)));
    let files = started.recv_timeout(std::time::Duration::from_secs(2)).expect("no drag started over the window");
    assert_eq!(files, vec![dir.join("out.txt")]);
    move_to(h, pos2(1300.0, 300.0));
    move_to(h, pos2(1310.0, 305.0));
    assert!(started.try_recv().is_err(), "started twice");
    // Dropped in another program: done here, the button up again.
    tx.send(Ev::OutEnded).unwrap();
    feed(h);
    assert!(h.state().drag.is_none());
    assert!(!h.ctx.input(|i| i.pointer.primary_down()), "button left down");
    assert!(dir.join("out.txt").exists());
    // Out and back in onto the folder: the usual question.
    pull_out(h);
    started.recv_timeout(std::time::Duration::from_secs(2)).expect("no drag started");
    tx.send(Ev::Enter { x: c.x + 40.0, y: c.y, files: None }).unwrap();
    tx.send(Ev::Motion { x: c.x, y: c.y }).unwrap();
    feed(h);
    tx.send(Ev::Drop).unwrap();
    tx.send(Ev::OutEnded).unwrap();
    feed(h);
    settle(h);
    let (title, labels) = menu(h);
    assert_eq!(title, "out.txt → In");
    assert_eq!(labels[0], tr("Move here"));
    press(h, &[Action::Back]);
    assert!(h.state().drag.is_none());
    // From inside an archive: unpacked first, then the system's drag gets
    // the unpacked file (another program, another Polka, copies it).
    std::fs::create_dir_all(base.join("dnd-src/pack")).unwrap();
    std::fs::write(base.join("dnd-src/pack/inner.txt"), "from the archive\n").unwrap();
    let ok = std::process::Command::new("tar").arg("czf").arg(dir.join("pack.tar.gz")).arg("-C").arg(base.join("dnd-src")).arg("pack").status().unwrap();
    assert!(ok.success());
    h.state_mut().pane_mut().navigate(Location::Archive { archive: dir.join("pack.tar.gz"), inner: "pack".into() }, None, &cfg);
    settle(h);
    let (_, hot) = rect_of(h, "inner.txt");
    press_at(h, hot.center(), true);
    move_to(h, hot.center() + vec2(8.0, 8.0));
    move_to(h, hot.center() + vec2(100.0, 40.0));
    let mut files = None;
    for i in 0..100 {
        move_to(h, pos2(1300.0 + (i % 2) as f32, 300.0));
        if let Ok(f) = started.try_recv() {
            files = Some(f);
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    let files = files.expect("no drag started from the archive");
    assert_eq!(files.len(), 1);
    assert!(files[0].ends_with("inner.txt") && !files[0].starts_with(&dir), "{files:?}");
    assert_eq!(std::fs::read_to_string(&files[0]).unwrap(), "from the archive\n");
    tx.send(Ev::OutEnded).unwrap();
    feed(h);
    assert!(h.state().drag.is_none());
    let _ = std::fs::remove_dir_all(files[0].parent().unwrap().parent().unwrap());
    h.state_mut().dnd = None;
}

#[test]
#[ignore]
fn dnd_screens() {
    let _shared = GLOBALS.read().unwrap_or_else(|e| e.into_inner());
    let dir = std::env::var_os("POLKA_TEST_DIR").map(PathBuf::from).expect("POLKA_TEST_DIR");
    let mut h = harness(dir);
    other_programs(&mut h);
}

/// Administrator rights through a fake sudo (password "testpw"; it runs the
/// command in a user namespace, where "root" may write the locked folder):
/// saving a locked file, a wrong password asked again, then rename, new
/// folder, copy, delete and a link with the password kept.
fn administrator(h: &mut Harness<'static, App>) {
    use crate::app::{Cmd, Overlay, OskPurpose};
    use crate::vfs::Location;
    use std::os::unix::fs::PermissionsExt;
    let base = std::fs::canonicalize(std::env::var_os("POLKA_TEST_DIR").unwrap()).unwrap();
    let bin = base.join("fake-sudo-bin");
    let dir = base.join("locked");
    let _ = std::process::Command::new("chmod").arg("-R").arg("u+w").arg(&dir).status();
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&bin).unwrap();
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(
        bin.join("sudo"),
        "#!/bin/sh\n# test sudo: -S -p '' then -k -v or -- cmd\nread pw\n[ \"$pw\" = testpw ] || { echo 'Sorry, try again.' >&2; exit 1; }\nwhile [ $# -gt 0 ] && [ \"$1\" != -- ]; do shift; done\n[ $# -eq 0 ] && exit 0\nshift\nexec unshare -r \"$@\"\n",
    )
    .unwrap();
    std::fs::set_permissions(bin.join("sudo"), std::fs::Permissions::from_mode(0o755)).unwrap();
    let path = std::env::var("PATH").unwrap_or_default();
    unsafe { std::env::set_var("PATH", format!("{}:{path}", bin.display())) };
    std::fs::write(dir.join("conf.txt"), "a=1\n").unwrap();
    std::fs::write(base.join("extra.txt"), "extra\n").unwrap();
    std::fs::set_permissions(dir.join("conf.txt"), std::fs::Permissions::from_mode(0o444)).unwrap();
    std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o555)).unwrap();
    let cfg = h.state().cfg.clone();
    h.state_mut().overlay = None;
    h.state_mut().pane_mut().navigate(Location::Local(dir.clone()), None, &cfg);
    settle(h);
    let sudo_asked = |h: &Harness<'static, App>| matches!(&h.state().overlay, Some(Overlay::Osk(k)) if matches!(k.purpose, OskPurpose::Sudo { .. }));
    // Edit the locked file and save: the password is asked.
    let i = h.state().pane().entries.iter().position(|e| e.name == "conf.txt").unwrap();
    h.state_mut().pane_mut().set_cursor(i);
    h.state_mut().view_current();
    settle(h);
    let tab = h.state().tab;
    if let Some(crate::viewer::Content::Text(t)) = h.state_mut().tabs[tab].viewer.as_mut().map(|v| &mut v.content) {
        t.ed.caret = t.doc.text.len();
        assert!(t.insert("b=2\n"));
    } else {
        panic!("not opened as text");
    }
    h.state_mut().run(Cmd::ViewerSave);
    settle(h);
    assert!(sudo_asked(h), "no password asked");
    // Shown as asterisks by default.
    osk_type(h, "bad");
    shot(h, "e0-sudo-password");
    press(h, &[Action::Menu]);
    wait_jobs(h);
    settle(h);
    assert!(sudo_asked(h), "a wrong password isn't asked again");
    let title = match &h.state().overlay {
        Some(Overlay::Osk(k)) => k.title.clone(),
        _ => String::new(),
    };
    assert!(title.contains(crate::i18n::tr("Wrong password — administrator password (sudo)")), "{title}");
    osk_type(h, "testpw");
    press(h, &[Action::Menu]);
    wait_jobs(h);
    settle(h);
    assert_eq!(std::fs::read_to_string(dir.join("conf.txt")).unwrap(), "a=1\nb=2\n");
    let mode = std::fs::metadata(dir.join("conf.txt")).unwrap().permissions().mode() & 0o777;
    assert_eq!(mode, 0o444, "the mode is kept");
    assert!(matches!(h.state().cur_tab().viewer.as_ref().map(|v| &v.content), Some(crate::viewer::Content::Text(t)) if !t.ed.dirty), "still unsaved");
    h.state_mut().run(Cmd::CloseViewer);
    settle(h);
    // The password is kept a while: no more asking.
    let i = h.state().pane().entries.iter().position(|e| e.name == "conf.txt").unwrap();
    h.state_mut().pane_mut().set_cursor(i);
    h.state_mut().run(Cmd::Rename);
    osk_type(h, "renamed.txt");
    press(h, &[Action::Menu]);
    wait_jobs(h);
    assert!(dir.join("renamed.txt").exists() && !dir.join("conf.txt").exists(), "not renamed");
    h.state_mut().run(Cmd::NewFolder);
    osk_type(h, "made");
    press(h, &[Action::Menu]);
    wait_jobs(h);
    assert!(dir.join("made").is_dir(), "no folder");
    h.state_mut().request_transfer(vec![Location::Local(base.join("extra.txt"))], crate::vfs::Dest::Dir(dir.clone()), false);
    wait_jobs(h);
    settle(h);
    wait_jobs(h);
    assert!(dir.join("extra.txt").exists(), "not copied");
    assert!(!sudo_asked(h));
    h.state_mut().start(crate::ops::Op::Delete { paths: vec![dir.join("extra.txt")] });
    wait_jobs(h);
    settle(h);
    wait_jobs(h);
    assert!(!dir.join("extra.txt").exists(), "not deleted");
    h.state_mut().run(Cmd::DropLink { sources: vec![base.join("extra.txt")], dir: dir.clone() });
    wait_jobs(h);
    settle(h);
    wait_jobs(h);
    assert!(dir.join("extra.txt").symlink_metadata().is_ok_and(|m| m.file_type().is_symlink()), "no link");
    // Fully hidden passwords: nothing shows as it's typed.
    h.state_mut().cfg.password_hidden = true;
    h.state_mut().sudo_pw = None;
    h.state_mut().run(Cmd::NewFolder);
    osk_type(h, "second");
    press(h, &[Action::Menu]);
    settle(h);
    assert!(sudo_asked(h));
    osk_type(h, "testpw");
    shot(h, "e1-sudo-hidden");
    press(h, &[Action::Menu]);
    wait_jobs(h);
    assert!(dir.join("second").is_dir());
    h.state_mut().cfg.password_hidden = false;
    unsafe { std::env::set_var("PATH", path) };
    let _ = std::process::Command::new("chmod").arg("-R").arg("u+w").arg(&dir).status();
}

#[test]
#[ignore]
fn admin_screens() {
    // Puts a fake sudo first in PATH for the whole process.
    let _alone = GLOBALS.write().unwrap_or_else(|e| e.into_inner());
    let dir = std::env::var_os("POLKA_TEST_DIR").map(PathBuf::from).expect("POLKA_TEST_DIR");
    let mut h = harness(dir);
    administrator(&mut h);
}

/// What the terminal window shows.
fn window_screen(h: &Harness<'static, App>) -> String {
    use alacritty_terminal::grid::Dimensions;
    use alacritty_terminal::index::{Column, Line, Point};
    let Some(t) = h.state().term_window.as_deref() else { return String::new() };
    let Some(s) = t.cur() else { return String::new() };
    let term = s.term.lock();
    let mut out = String::new();
    for l in 0..term.screen_lines() as i32 {
        out.extend((0..term.columns()).map(|c| term.grid()[Point::new(Line(l), Column(c))].c));
        out.push('\n');
    }
    out
}

/// Installing a package (a fake pacman behind a fake sudo) in a terminal
/// window that closes when done, and a failing script whose window waits.
fn packages(h: &mut Harness<'static, App>) {
    use crate::i18n::tr;
    use crate::vfs::Location;
    use std::os::unix::fs::PermissionsExt;
    let base = std::fs::canonicalize(std::env::var_os("POLKA_TEST_DIR").unwrap()).unwrap();
    let bin = base.join("fake-pkg-bin");
    let dir = base.join("downloads");
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&bin).unwrap();
    std::fs::create_dir_all(&dir).unwrap();
    let script = |name: &str, body: &str| {
        std::fs::write(bin.join(name), body).unwrap();
        std::fs::set_permissions(bin.join(name), std::fs::Permissions::from_mode(0o755)).unwrap();
    };
    script("sudo", "#!/bin/sh\nexec \"$@\"\n");
    script("pacman", "#!/bin/sh\necho \"loading $2\"\nprintf ':: Proceed with installation? [Y/n] '\nread a\n[ \"$a\" = y ] && echo installed > \"$(dirname \"$2\")/installed.flag\"\n");
    let path = std::env::var("PATH").unwrap_or_default();
    unsafe { std::env::set_var("PATH", format!("{}:{path}", bin.display())) };
    // A real-looking package (.PKGINFO inside) and a plain tar named like one.
    let src = base.join("pkg-src");
    std::fs::create_dir_all(&src).unwrap();
    std::fs::write(src.join(".PKGINFO"), "pkgname = tool\n").unwrap();
    std::fs::write(src.join("tool"), "x").unwrap();
    let tar = |out: &str, files: &[&str]| {
        let ok = std::process::Command::new("tar").arg("--zstd").arg("-cf").arg(dir.join(out)).arg("-C").arg(&src).args(files).status().unwrap();
        assert!(ok.success());
    };
    tar("tool-1.0-1-x86_64.pkg.tar.zst", &[".PKGINFO", "tool"]);
    tar("fake-1.0-1-x86_64.pkg.tar.zst", &["tool"]);
    std::fs::write(dir.join("broken.sh"), "echo going wrong\nexit 3\n").unwrap();
    let cfg = h.state().cfg.clone();
    h.state_mut().overlay = None;
    h.state_mut().pane_mut().navigate(Location::Local(dir.clone()), None, &cfg);
    settle(h);
    let wait_for = |h: &mut Harness<'static, App>, what: &str| {
        for _ in 0..150 {
            settle(h);
            if window_screen(h).contains(what) {
                return;
            }
        }
        panic!("window never showed {what:?}:\n{}", window_screen(h));
    };
    let at = |h: &Harness<'static, App>, name: &str| h.state().pane().entries.iter().position(|e| e.name == name).unwrap();
    let label = format!("{} (pacman)", tr("Install package"));
    let labels = |h: &Harness<'static, App>| match &h.state().overlay {
        Some(crate::app::Overlay::Menu(m)) => m.items.iter().map(|i| i.label.clone()).collect::<Vec<_>>(),
        _ => Vec::new(),
    };
    // Checked by what's inside: the fake gets no badge and no installing.
    for _ in 0..20 {
        settle(h);
    }
    h.state_mut().cfg.view = crate::config::ViewMode::Grid;
    settle(h);
    shot(h, "p0-badges-grid");
    h.state_mut().cfg.view = crate::config::ViewMode::List;
    settle(h);
    shot(h, "p0-badges-list");
    let fake = at(h, "fake-1.0-1-x86_64.pkg.tar.zst");
    h.state_mut().pane_mut().set_cursor(fake);
    press(h, &[Action::Actions]);
    assert!(!labels(h).contains(&label), "{:?}", labels(h));
    press(h, &[Action::Back]);
    // Not installing on ✕ (a setting): the package opens as a folder.
    h.state_mut().cfg.install_on_open = false;
    let real = at(h, "tool-1.0-1-x86_64.pkg.tar.zst");
    h.state_mut().pane_mut().set_cursor(real);
    press(h, &[Action::Accept]);
    assert!(h.state().pane().loc.is_archive(), "not opened as a folder");
    assert!(h.state().term_window.is_none());
    press(h, &[Action::Back]);
    h.state_mut().cfg.install_on_open = true;
    // △ still has opening as a folder; ✕ installs with pacman.
    let real = at(h, "tool-1.0-1-x86_64.pkg.tar.zst");
    h.state_mut().pane_mut().set_cursor(real);
    press(h, &[Action::Actions]);
    assert!(labels(h).contains(&label) && labels(h).contains(&tr("Open as folder").to_string()), "{:?}", labels(h));
    shot(h, "p0-menu");
    press(h, &[Action::Back]);
    press(h, &[Action::Accept]);
    assert!(h.state().term_window.is_some(), "no window");
    wait_for(h, "Proceed with installation?");
    assert!(window_screen(h).contains("sudo pacman -U"), "the command isn't shown");
    shot(h, "p1-installing");
    // Answered from the keyboard; done, the window goes.
    type_text(h, "y");
    key(h, egui::Key::Enter, egui::Modifiers::NONE);
    for _ in 0..100 {
        settle(h);
        if h.state().term_window.is_none() {
            break;
        }
    }
    assert!(h.state().term_window.is_none(), "window left open:\n{}", window_screen(h));
    assert!(dir.join("installed.flag").exists());
    std::fs::remove_file(dir.join("installed.flag")).ok();
    assert!(h.state().toast.as_ref().is_some_and(|t| t.0.contains(tr("Done"))));
    // A script that fails: the window waits for Enter (✕ held).
    let cfg = h.state().cfg.clone();
    h.state_mut().pane_mut().reload(&cfg);
    settle(h);
    let i = h.state().pane().entries.iter().position(|e| e.name == "broken.sh").unwrap();
    h.state_mut().pane_mut().set_cursor(i);
    press(h, &[Action::Actions]);
    menu_pick(h, tr("Run in terminal"));
    wait_for(h, "(3)");
    shot(h, "p2-script-failed");
    settle(h);
    assert!(h.state().term_window.is_some(), "a failed run closed at once");
    h.state_mut().handle(Input::Press(Action::Accept));
    for _ in 0..16 {
        h.step();
        std::thread::sleep(std::time::Duration::from_millis(40));
    }
    h.state_mut().handle(Input::Release(Action::Accept));
    for _ in 0..60 {
        settle(h);
        if h.state().term_window.is_none() {
            break;
        }
    }
    assert!(h.state().term_window.is_none(), "Enter didn't close it");
    // Failing at once, before anything is shown: the window stays to say so.
    let cfg = h.state().cfg.clone();
    let t = crate::terminal::Terminal::with_command(&cfg.terminal, &dir, &h.state().ctx, "exit 5", "x").unwrap();
    h.state_mut().term_window = Some(Box::new(t));
    h.state_mut().term_window_title = "Quick".into();
    for _ in 0..40 {
        settle(h);
        if h.state().term_window.as_ref().is_some_and(|w| w.failed) {
            break;
        }
    }
    assert!(h.state().term_window.as_ref().is_some_and(|w| w.failed), "closed without a word");
    assert!(h.state().term_window_title.contains("(5)"), "{}", h.state().term_window_title);
    shot(h, "p3-failed-at-once");
    press(h, &[Action::Back]);
    assert!(h.state().term_window.is_none());
    unsafe { std::env::set_var("PATH", path) };
}

#[test]
#[ignore]
fn package_screens() {
    // Puts fake tools first in PATH for the whole process.
    let _alone = GLOBALS.write().unwrap_or_else(|e| e.into_inner());
    let dir = std::env::var_os("POLKA_TEST_DIR").map(PathBuf::from).expect("POLKA_TEST_DIR");
    let mut h = harness(dir);
    packages(&mut h);
}

/// Keyboard layouts: chosen in the settings, ⇄ goes through them; Hangul
/// builds syllables, kana takes ゛ and Caps writes katakana.
fn layouts(h: &mut Harness<'static, App>) {
    use crate::app::{Cmd, Overlay, OskKey, row};
    let codes = crate::keyboard::CODES;
    let cfg = h.state().cfg.clone();
    let dir = std::fs::canonicalize(std::env::var_os("POLKA_TEST_DIR").unwrap()).unwrap();
    h.state_mut().pane_mut().navigate(crate::vfs::Location::Local(dir), None, &cfg);
    settle(h);
    for code in ["KO", "JA"] {
        let i = codes.iter().position(|c| *c == code).unwrap();
        if !h.state().cfg.layouts().iter().any(|c| c == code) {
            h.state_mut().settings_toggle_layout(i);
        }
    }
    h.state_mut().run(Cmd::Settings);
    if let Some(Overlay::Settings(st)) = h.state_mut().overlay.as_mut() {
        st.go_to_row(row::LAYOUTS);
    }
    h.state_mut().ctx.data_mut(|d| d.insert_temp(egui::Id::new("settings-reveal"), true));
    settle(h);
    shot(h, "k0-settings-layouts");
    close_settings(h);
    h.state_mut().run(Cmd::NewFolder);
    let to = |h: &mut Harness<'static, App>, name: &str| {
        for _ in 0..10 {
            if let Some(Overlay::Osk(k)) = h.state().overlay.as_ref() {
                if crate::keyboard::LAYOUTS[k.layout].name == name {
                    return;
                }
            }
            press(h, &[Action::View]);
        }
        panic!("no {name} layout");
    };
    let text = |h: &Harness<'static, App>| match h.state().overlay.as_ref() {
        Some(Overlay::Osk(k)) => k.string(),
        _ => String::new(),
    };
    to(h, "한");
    for c in "ㅎㅏㄴㄱㅡㄹ".chars() {
        h.state_mut().osk_key(OskKey::Char(c));
    }
    settle(h);
    assert_eq!(text(h), "한글");
    shot(h, "k1-korean");
    to(h, "あ");
    for c in "か゛".chars() {
        h.state_mut().osk_key(OskKey::Char(c));
    }
    assert_eq!(text(h), "한글が");
    h.state_mut().osk_key(OskKey::Caps);
    settle(h);
    shot(h, "k2-katakana");
    if let Some(Overlay::Osk(k)) = h.state_mut().overlay.as_mut() {
        (k.row, k.col) = (1, 5);
    }
    press(h, &[Action::Accept]);
    assert_eq!(text(h), "한글がカ");
    press(h, &[Action::Back]);
    crate::keyboard::set_last_layout(0);
    crate::keyboard::set_enabled(&cfg.layouts());
}

#[test]
#[ignore]
fn layout_screens() {
    // The keyboard's layouts are process-wide.
    let _alone = GLOBALS.write().unwrap_or_else(|e| e.into_inner());
    let dir = std::env::var_os("POLKA_TEST_DIR").map(PathBuf::from).expect("POLKA_TEST_DIR");
    let mut h = harness(dir);
    layouts(&mut h);
}

/// "Add to Steam": an .exe (with its icon and Proton) and a launcher into a
/// fake Steam's library, once; a running Steam asks first; no Steam, no
/// Steam things at all.
fn add_to_steam(h: &mut Harness<'static, App>) {
    use crate::i18n::tr;
    use crate::vfs::Location;
    let base = std::fs::canonicalize(std::env::var_os("POLKA_TEST_DIR").unwrap()).unwrap();
    let root = base.join("fake-steam-add");
    let _ = std::fs::remove_dir_all(&root);
    fake_steam(&root);
    std::fs::create_dir_all(root.join("config")).unwrap();
    std::fs::write(root.join("config/loginusers.vdf"), "\"users\"\n{\n\t\"76561197960265770\"\n\t{\n\t\t\"AccountName\"\t\t\"t\"\n\t\t\"MostRecent\"\t\t\"1\"\n\t}\n}\n").unwrap();
    std::fs::write(root.join("config/config.vdf"), "\"InstallConfigStore\"\n{\n\t\"Software\"\n\t{\n\t\t\"Valve\"\n\t\t{\n\t\t\t\"Steam\"\n\t\t\t{\n\t\t\t\t\"CompatToolMapping\"\n\t\t\t\t{\n\t\t\t\t}\n\t\t\t}\n\t\t}\n\t}\n}\n").unwrap();
    std::fs::create_dir_all(root.join("steamapps/common/Proton - Experimental")).unwrap();
    let apps = base.join("apps");
    let _ = std::fs::remove_dir_all(&apps);
    std::fs::create_dir_all(&apps).unwrap();
    let exe = std::fs::read_dir(&base).unwrap().flatten().map(|e| e.path()).find(|p| p.extension().is_some_and(|x| x.eq_ignore_ascii_case("exe"))).expect("an .exe with an icon in POLKA_TEST_DIR");
    std::fs::copy(exe, apps.join("Townfall.exe")).unwrap();
    std::fs::write(apps.join("tool.desktop"), "[Desktop Entry]\nType=Application\nName=Tool Thing\nExec=/usr/bin/tool --flag %U\nIcon=utilities-terminal\n").unwrap();
    unsafe {
        std::env::set_var("POLKA_STEAM_ROOT", &root);
        std::env::set_var("POLKA_STEAM_RUNNING", "0");
    }
    let cfg = h.state().cfg.clone();
    h.state_mut().overlay = None;
    h.state_mut().pane_mut().navigate(Location::Local(apps.clone()), None, &cfg);
    settle(h);
    let pick = |h: &mut Harness<'static, App>, name: &str| {
        let i = h.state().pane().entries.iter().position(|e| e.name == name).unwrap();
        h.state_mut().pane_mut().set_cursor(i);
        press(h, &[Action::Actions]);
    };
    let entries = || {
        let b = std::fs::read(root.join("userdata/42/config/shortcuts.vdf")).unwrap();
        let tree = crate::steam_add::parse(&b).expect("unreadable shortcuts.vdf");
        let Some((_, crate::steam_add::Node::Map(list))) = tree.into_iter().next() else { panic!() };
        list.into_iter()
            .map(|(_, e)| match e {
                crate::steam_add::Node::Map(f) => f.into_iter().filter_map(|(k, v)| match v {
                    crate::steam_add::Node::Str(s) => Some((k, s)),
                    crate::steam_add::Node::Int(i) => Some((k, i.to_string())),
                    _ => None,
                }).collect::<std::collections::HashMap<_, _>>(),
                _ => Default::default(),
            })
            .collect::<Vec<_>>()
    };
    pick(h, "Townfall.exe");
    shot(h, "g0-add-menu");
    menu_pick(h, tr("Add to Steam"));
    let list = entries();
    assert_eq!(list.len(), 2, "{list:?}");
    assert_eq!(list[0]["AppName"], "My Game", "the old one kept");
    let new = &list[1];
    assert_eq!(new["AppName"], "Townfall");
    assert_eq!(new["Exe"], format!("\"{}\"", apps.join("Townfall.exe").display()));
    assert!(std::path::Path::new(&new["icon"]).exists(), "no icon: {}", new["icon"]);
    let cfgvdf = std::fs::read_to_string(root.join("config/config.vdf")).unwrap();
    assert!(cfgvdf.contains(&format!("\"{}\"", new["appid"])) && cfgvdf.contains("proton_experimental"), "{cfgvdf}");
    // Once only.
    pick(h, "Townfall.exe");
    menu_pick(h, tr("Add to Steam"));
    assert_eq!(entries().len(), 2);
    assert!(h.state().toast.as_ref().is_some_and(|t| t.0 == tr("Already in Steam")));
    // A launcher: its program and arguments, its theme icon.
    pick(h, "tool.desktop");
    menu_pick(h, tr("Add to Steam"));
    let list = entries();
    let t = &list[2];
    assert_eq!((t["AppName"].as_str(), t["Exe"].as_str(), t["LaunchOptions"].as_str()), ("Tool Thing", "\"/usr/bin/tool\"", "--flag"));
    // Steam running: it asks.
    unsafe { std::env::set_var("POLKA_STEAM_RUNNING", "1") };
    std::fs::write(apps.join("other.exe"), b"MZ").unwrap();
    let cfg = h.state().cfg.clone();
    h.state_mut().pane_mut().reload(&cfg);
    settle(h);
    pick(h, "other.exe");
    menu_pick(h, tr("Add to Steam"));
    let labels: Vec<String> = match &h.state().overlay {
        Some(crate::app::Overlay::Menu(m)) => m.items.iter().map(|i| i.label.clone()).collect(),
        _ => Vec::new(),
    };
    assert_eq!(labels, [tr("Restart Steam and add"), tr("Add (shows after Steam restarts)"), tr("Cancel")]);
    shot(h, "g1-steam-running");
    menu_pick(h, tr("Add (shows after Steam restarts)"));
    assert_eq!(entries().len(), 4);
    // No Steam: nothing about it.
    unsafe { std::env::set_var("POLKA_STEAM_ROOT", base.join("no-steam-here")) };
    h.state_mut().refresh_sidebar();
    pick(h, "Townfall.exe");
    let labels: Vec<String> = match &h.state().overlay {
        Some(crate::app::Overlay::Menu(m)) => m.items.iter().map(|i| i.label.clone()).collect(),
        _ => Vec::new(),
    };
    assert!(!labels.contains(&tr("Add to Steam").to_string()), "{labels:?}");
    assert!(!h.state().side_items.iter().any(|it| matches!(it.loc, Location::Steam(_))));
    press(h, &[Action::Back]);
    unsafe {
        std::env::remove_var("POLKA_STEAM_ROOT");
        std::env::remove_var("POLKA_STEAM_RUNNING");
    }
    h.state_mut().refresh_sidebar();
}

#[test]
#[ignore]
fn steam_add_screens() {
    // Points Steam at a fake one for the whole process.
    let _alone = GLOBALS.write().unwrap_or_else(|e| e.into_inner());
    let dir = std::env::var_os("POLKA_TEST_DIR").map(PathBuf::from).expect("POLKA_TEST_DIR");
    let mut h = harness(dir);
    add_to_steam(&mut h);
}

/// The list: a type column, headers that sort (again: the other way), and
/// check boxes that take items in and out of the selection with the mouse.
fn list_columns(h: &mut Harness<'static, App>) {
    use crate::config::{SortKey, ViewMode};
    use crate::vfs::Location;
    use egui::{Event, Modifiers, PointerButton, Pos2};
    let dir = std::fs::canonicalize(std::env::var_os("POLKA_TEST_DIR").unwrap()).unwrap().join("columns");
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("Folder")).unwrap();
    std::fs::write(dir.join("big.txt"), "x".repeat(5000)).unwrap();
    std::fs::write(dir.join("small.md"), "# x").unwrap();
    image::RgbImage::new(8, 8).save(dir.join("picture.png")).unwrap();
    std::fs::write(dir.join("setup.exe"), b"MZ").unwrap();
    let mut cfg = h.state().cfg.clone();
    cfg.view = ViewMode::List;
    cfg.dual = false;
    cfg.sort = SortKey::Name;
    cfg.sort_reverse = false;
    h.state_mut().cfg = cfg.clone();
    h.state_mut().overlay = None;
    h.state_mut().pane_mut().navigate(Location::Local(dir.clone()), None, &cfg);
    settle(h);
    let click = |h: &mut Harness<'static, App>, pos: Pos2| {
        h.event(Event::PointerMoved(pos));
        h.step();
        h.event(Event::PointerButton { pos, button: PointerButton::Primary, pressed: true, modifiers: Modifiers::NONE });
        h.step();
        h.event(Event::PointerButton { pos, button: PointerButton::Primary, pressed: false, modifiers: Modifiers::NONE });
        h.step();
        settle(h);
    };
    let head = |h: &Harness<'static, App>, k: SortKey| h.state().pane().heads.iter().find(|(x, _)| *x == k).map(|(_, r)| r.center()).expect("no such header");
    let names = |h: &Harness<'static, App>| h.state().pane().entries.iter().map(|e| e.name.clone()).collect::<Vec<_>>();
    shot(h, "l0-type-column");
    // Size: biggest first; again: smallest first.
    click(h, head(h, SortKey::Size));
    assert_eq!((h.state().cfg.sort, h.state().cfg.sort_reverse), (SortKey::Size, false));
    let files: Vec<String> = names(h).into_iter().filter(|n| n != "Folder").collect();
    assert_eq!(files.first().map(String::as_str), Some("big.txt"), "{files:?}");
    click(h, head(h, SortKey::Size));
    assert!(h.state().cfg.sort_reverse);
    shot(h, "l1-sorted-by-size-reversed");
    click(h, head(h, SortKey::Type));
    assert_eq!((h.state().cfg.sort, h.state().cfg.sort_reverse), (SortKey::Type, false));
    click(h, head(h, SortKey::Name));
    assert_eq!(h.state().cfg.sort, SortKey::Name);
    // Check boxes: two in, then one out again; the other stays.
    let row = |h: &Harness<'static, App>, name: &str| {
        let p = h.state().pane();
        let i = p.entries.iter().position(|e| e.name == name).unwrap();
        p.drawn.iter().find(|d| d.0 == i).unwrap().1
    };
    let check = |h: &Harness<'static, App>, name: &str| {
        let r = row(h, name);
        egui::pos2(r.min.x + 6.0 + 11.0, r.center().y)
    };
    click(h, check(h, "big.txt"));
    click(h, check(h, "picture.png"));
    let mut sel: Vec<String> = h.state().pane().selected.iter().cloned().collect();
    sel.sort();
    assert_eq!(sel, ["big.txt", "picture.png"]);
    shot(h, "l2-checked");
    click(h, check(h, "big.txt"));
    let sel: Vec<String> = h.state().pane().selected.iter().cloned().collect();
    assert_eq!(sel, ["picture.png"], "unchecking took the wrong ones");
    h.state_mut().cfg.view = ViewMode::Grid;
    settle(h);
    shot(h, "l3-grid-checked");
    h.state_mut().cfg.view = ViewMode::List;
    h.state_mut().pane_mut().selected.clear();
    settle(h);
}

#[test]
#[ignore]
fn list_screens() {
    let _shared = GLOBALS.read().unwrap_or_else(|e| e.into_inner());
    let dir = std::env::var_os("POLKA_TEST_DIR").map(PathBuf::from).expect("POLKA_TEST_DIR");
    let mut h = harness(dir);
    list_columns(&mut h);
}

// ------------------------------------------------------------------ demo

/// Pictures for the README: a made-up home (no real files, names, mounts
/// or processes), English, PlayStation glyphs, 1280×800. Not part of the
/// usual run; POLKA_DEMO_HOME puts the home where it looks real (an empty
/// folder bound over /home/alex, so paths read /home/alex):
///   bwrap --dev-bind / / --tmpfs /home --bind ~ ~ --bind "$(mktemp -d)" /home/alex \
///     env POLKA_DEMO_HOME=/home/alex POLKA_DEMO_DIR=$PWD/docs/screenshots \
///     cargo test demo_shots -- --ignored
#[test]
#[ignore]
fn demo_shots() {
    let _alone = GLOBALS.write().unwrap_or_else(|e| e.into_inner());
    let out = std::env::var_os("POLKA_DEMO_DIR").map(PathBuf::from);
    let base = std::env::temp_dir().join(format!("polka-demo-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&base);
    let home = std::env::var_os("POLKA_DEMO_HOME").map(PathBuf::from).unwrap_or_else(|| base.join("home/alex"));
    demo_home(&home);
    let steam = base.join("steam");
    demo_steam(&steam);
    let bin = base.join("bin");
    demo_bin(&bin);
    let lsblk = base.join("lsblk.json");
    std::fs::write(
        &lsblk,
        r#"{"blockdevices":[
          {"name":"sdz","path":"/dev/sdz","fstype":null,"mountpoints":[null],"rm":true,"hotplug":true,"type":"disk","rota":true,"size":64000000000,"children":[
            {"name":"sdz1","path":"/dev/sdz1","uuid":"5A1E-2C3D","label":"TRAVEL","fstype":"exfat","mountpoints":[null],"rm":true,"hotplug":true,"type":"part","rota":true,"size":64000000000}]}
        ]}"#,
    )
    .unwrap();
    let saved: Vec<(&str, Option<std::ffi::OsString>)> = ["HOME", "PATH", "POLKA_STEAM_ROOT", "POLKA_LSBLK"].iter().map(|k| (*k, std::env::var_os(k))).collect();
    let path = std::env::var("PATH").unwrap_or_default();
    unsafe {
        std::env::set_var("HOME", &home);
        std::env::set_var("PATH", format!("{}:{path}", bin.display()));
        std::env::set_var("POLKA_STEAM_ROOT", &steam);
        std::env::set_var("POLKA_LSBLK", &lsblk);
    }
    crate::i18n::set(Some("en"));
    let mut h = harness_with(home.clone(), [1280.0, 800.0], "-demo");
    // Places come from the made-up user-dirs.dirs, in the harness's config.
    let xdg = PathBuf::from(std::env::var_os("XDG_CONFIG_HOME").unwrap());
    std::fs::create_dir_all(&xdg).unwrap();
    std::fs::write(
        xdg.join("user-dirs.dirs"),
        ["DESKTOP", "DOCUMENTS", "DOWNLOAD", "MUSIC", "PICTURES", "VIDEOS"]
            .iter()
            .zip(["Desktop", "Documents", "Downloads", "Music", "Pictures", "Videos"])
            .map(|(k, d)| format!("XDG_{k}_DIR=\"$HOME/{d}\"\n"))
            .collect::<String>(),
    )
    .unwrap();
    demo(&mut h, &home, &base, out.as_deref());
    let _ = std::fs::remove_file(xdg.join("user-dirs.dirs"));
    drop(h);
    crate::i18n::set(None);
    for (k, v) in saved {
        unsafe {
            match v {
                Some(v) => std::env::set_var(k, v),
                None => std::env::remove_var(k),
            }
        }
    }
    let _ = std::fs::remove_dir_all(&base);
    if std::env::var_os("POLKA_DEMO_HOME").is_some() {
        for e in std::fs::read_dir(&home).unwrap().flatten() {
            let _ = if e.path().is_dir() { std::fs::remove_dir_all(e.path()) } else { std::fs::remove_file(e.path()) };
        }
    }
}

fn demo(h: &mut Harness<'static, App>, home: &std::path::Path, base: &std::path::Path, out: Option<&std::path::Path>) {
    use crate::app::{Cmd, Focus, Overlay, row};
    use crate::config::ViewMode;
    use crate::vfs::Location;
    let snap = |h: &mut Harness<'static, App>, name: &str| {
        // Thumbnails and icons arrive from other threads.
        for _ in 0..4 {
            settle(h);
        }
        let img = h.render().expect("render");
        if let Some(dir) = out {
            std::fs::create_dir_all(dir).unwrap();
            img.save(dir.join(format!("{name}.png"))).unwrap();
        }
    };
    let go = |h: &mut Harness<'static, App>, p: &std::path::Path| {
        let cfg = h.state().cfg.clone();
        h.state_mut().pane_mut().navigate(Location::Local(p.to_path_buf()), None, &cfg);
        settle(h);
    };
    let at = |h: &Harness<'static, App>, name: &str| h.state().pane().entries.iter().position(|e| e.name == name).unwrap_or_else(|| panic!("no {name}"));
    h.state_mut().pad = crate::input::PadKind::PlayStation;
    h.state_mut().pad_seen = true;
    // The config the app read set its own language; English for these.
    crate::i18n::set(Some("en"));
    h.state_mut().cfg.language = Some("en".into());
    h.state_mut().cfg.grid_icon = 96.0;
    h.state_mut().cfg.pinned = vec![home.join("Projects")];
    h.state_mut().refresh_sidebar();
    // Only the made-up drive: nothing the machine has mounted.
    h.state_mut().side_items.retain(|s| s.section != "Drives" || s.drive.is_some());
    assert!(h.state().side_items.iter().any(|s| s.label == "TRAVEL"));
    assert!(h.state().side_items.iter().any(|s| s.label == "Steam"));

    // Home, as a list.
    go(h, home);
    let i = at(h, "Documents");
    h.state_mut().pane_mut().set_cursor(i);
    snap(h, "01-home");

    // Pictures as a grid of thumbnails.
    go(h, &home.join("Pictures"));
    h.state_mut().run(Cmd::SetView(ViewMode::Grid));
    for _ in 0..10 {
        settle(h);
    }
    let i = at(h, "lagoon.png");
    h.state_mut().pane_mut().set_cursor(i);
    snap(h, "02-pictures-grid");
    h.state_mut().run(Cmd::SetView(ViewMode::List));

    // Two panes: Downloads, and inside an archive.
    go(h, &home.join("Downloads"));
    for _ in 0..10 {
        settle(h);
    }
    press(h, &[Action::View, Action::RightTrigger]);
    go(h, &home.join("Downloads"));
    let i = at(h, "wallpapers.zip");
    h.state_mut().pane_mut().set_cursor(i);
    press(h, &[Action::Accept]);
    assert!(h.state().pane().loc.is_archive());
    press(h, &[Action::Accept]);
    snap(h, "03-dual-archive");
    press(h, &[Action::LeftTrigger, Action::View]);

    // △ on a package: installing it, or looking inside.
    go(h, &home.join("Downloads"));
    let i = at(h, "aurora-notes-2.4.1-1-x86_64.pkg.tar.zst");
    h.state_mut().pane_mut().set_cursor(i);
    press(h, &[Action::Actions]);
    assert!(matches!(h.state().overlay, Some(Overlay::Menu(_))));
    snap(h, "04-actions");
    press(h, &[Action::Back]);
    // ✕ installs it in a window (pacman and sudo are stand-ins).
    press(h, &[Action::Accept]);
    for _ in 0..150 {
        settle(h);
        if window_screen(h).contains("Proceed with installation?") {
            break;
        }
    }
    assert!(window_screen(h).contains("Proceed with installation?"), "{}", window_screen(h));
    snap(h, "05-install");
    type_text(h, "n");
    key(h, egui::Key::Enter, egui::Modifiers::NONE);
    for _ in 0..100 {
        settle(h);
        if h.state().term_window.as_ref().is_some_and(|w| w.failed) || h.state().term_window.is_none() {
            break;
        }
    }
    h.state_mut().term_window = None;

    // The viewer: code, then Markdown.
    let project = home.join("Projects/starmap");
    go(h, &project.join("src"));
    let i = at(h, "main.rs");
    h.state_mut().pane_mut().set_cursor(i);
    h.state_mut().run(Cmd::OpenInViewer);
    snap(h, "06-code");
    h.state_mut().run(Cmd::CloseViewer);
    go(h, &project);
    let i = at(h, "README.md");
    h.state_mut().pane_mut().set_cursor(i);
    h.state_mut().run(Cmd::OpenInViewer);
    snap(h, "07-markdown");
    h.state_mut().run(Cmd::CloseViewer);
    settle(h);

    // The terminal, in the project.
    // Named bash, for the tab's title; outside the home, out of the shots.
    let sh = base.join("shell/bash");
    std::fs::create_dir_all(sh.parent().unwrap()).unwrap();
    std::fs::write(
        &sh,
        "#!/bin/sh\nexport PS1='\\[\\e[1;32m\\]alex@polka\\[\\e[0m\\]:\\[\\e[1;34m\\]\\w\\[\\e[0m\\]$ ' HISTFILE=/dev/null LS_COLORS= LC_ALL=C.UTF-8\nexec /usr/bin/bash --norc --noprofile\n",
    )
    .unwrap();
    use std::os::unix::fs::PermissionsExt;
    std::fs::set_permissions(&sh, std::fs::Permissions::from_mode(0o755)).unwrap();
    h.state_mut().cfg.terminal.shell = Some(sh.display().to_string());
    let i = h.state().side_items.iter().position(|it| it.term).unwrap();
    h.state_mut().side_cursor = i;
    h.state_mut().focus = Focus::Sidebar;
    press(h, &[Action::Accept, Action::Right]);
    term_wait(h, "$ ", 1);
    for cmd in ["ls --color=always -F", "wc -l src/*.rs", "grep -n fn src/stars.rs"] {
        type_text(h, cmd);
        key(h, egui::Key::Enter, egui::Modifiers::NONE);
        settle(h);
    }
    term_wait(h, "$ ", 4);
    snap(h, "08-terminal");
    h.state_mut().run(Cmd::TermClose);
    settle(h);

    // Disk usage of the home folder.
    h.state_mut().focus_sidebar();
    let i = h.state().side_items.iter().position(|s| s.usage).unwrap();
    h.state_mut().side_cursor = i;
    press(h, &[Action::Accept, Action::Right]);
    match &h.state().cur_tab().usage.as_ref().unwrap().state {
        crate::usage::State::Start { targets, .. } => assert_eq!(targets[0].path, home),
        _ => panic!("not the start screen"),
    }
    press(h, &[Action::Accept]);
    for _ in 0..100 {
        settle(h);
        if h.state().cur_tab().usage.as_ref().unwrap().ready().is_some() {
            break;
        }
    }
    snap(h, "09-disk-usage");
    h.state_mut().run(Cmd::UsageClose);
    settle(h);

    // Steam: games by name, with their icons.
    let i = h.state().side_items.iter().position(|s| s.label == "Steam").unwrap();
    h.state_mut().focus_sidebar();
    h.state_mut().side_cursor = i;
    press(h, &[Action::Accept, Action::Right, Action::Accept]);
    assert_eq!(h.state().pane().loc, Location::Steam(crate::steam::View::Games));
    h.state_mut().run(Cmd::SetView(ViewMode::Grid));
    press(h, &[Action::Right]);
    snap(h, "10-steam");
    h.state_mut().run(Cmd::SetView(ViewMode::List));

    // The on-screen keyboard, renaming.
    go(h, &home.join("Documents"));
    let i = at(h, "trip-plan.odt");
    h.state_mut().pane_mut().set_cursor(i);
    h.state_mut().run(Cmd::Rename);
    settle(h);
    assert!(matches!(h.state().overlay, Some(Overlay::Osk(_))));
    // (The keys, as with the gamepad in use.)
    if let Some(crate::app::Overlay::Osk(k)) = h.state_mut().overlay.as_mut() {
        k.keys_open = true;
    }
    settle(h);
    snap(h, "11-keyboard");
    press(h, &[Action::Back]);

    // Settings, then the light look.
    h.state_mut().run(Cmd::Settings);
    snap(h, "12-settings");
    if let Some(Overlay::Settings(st)) = h.state_mut().overlay.as_mut() {
        st.go_to_row(row::APPEARANCE);
    }
    press(h, &[Action::Right, Action::Right]);
    assert_eq!(h.state().cfg.appearance, crate::appearance::LIGHT);
    close_settings(h);
    go(h, &home.join("Pictures"));
    let i = at(h, "dunes.png");
    h.state_mut().pane_mut().set_cursor(i);
    h.state_mut().pane_mut().selected.insert("dunes.png".into());
    h.state_mut().pane_mut().selected.insert("meadow.png".into());
    snap(h, "13-light");
}

/// A landscape: sky, sun, two ridges of hills, as a demo picture.
fn demo_picture(path: &std::path::Path, sky: [[f32; 3]; 2], hills: [[f32; 3]; 2], sun: f32) {
    let (w, hgt) = (640u32, 400u32);
    let mix = |a: [f32; 3], b: [f32; 3], t: f32| [0, 1, 2].map(|i| (a[i] + (b[i] - a[i]) * t) as u8);
    image::RgbImage::from_fn(w, hgt, |x, y| {
        let (fx, fy) = (x as f32 / w as f32, y as f32 / hgt as f32);
        let far = 0.55 + 0.08 * (fx * 7.0 + sun * 3.0).sin() + 0.04 * (fx * 17.0).sin();
        let near = 0.72 + 0.07 * (fx * 4.0 + 1.0 + sun).sin() + 0.03 * (fx * 23.0).cos();
        let d = ((fx - sun).powi(2) * 2.6 + (fy - 0.38).powi(2)).sqrt();
        if fy > near {
            image::Rgb(mix(hills[1], [10.0, 10.0, 18.0], (fy - near) * 1.5))
        } else if fy > far {
            image::Rgb(mix(hills[0], hills[1], 0.3))
        } else if d < 0.09 {
            image::Rgb([255, 236, 190])
        } else {
            let glow = (0.25 - d).max(0.0) * 1.6;
            image::Rgb(mix(mix(sky[0], sky[1], fy / far).map(f32::from), [255.0, 220.0, 170.0], glow))
        }
    })
    .save(path)
    .unwrap();
}

fn demo_home(home: &std::path::Path) {
    let w = |p: &str, s: &[u8]| {
        let p = home.join(p);
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(p, s).unwrap();
    };
    let big = |p: &str, mib: usize| w(p, &vec![0x5a; mib << 20]);
    for d in ["Desktop", "Documents", "Downloads", "Music", "Pictures", "Videos", "Projects", "Games/Saves"] {
        std::fs::create_dir_all(home.join(d)).unwrap();
    }
    w("Desktop/todo.txt", b"- water the plants\n- back up photos\n");
    w("Documents/trip-plan.odt", &[0x50; 18_000]);
    w("Documents/budget-2026.ods", &[0x50; 24_000]);
    w("Documents/recipes.md", b"# Recipes\n\n## Pancakes\n\n- flour\n- milk\n- eggs\n");
    w("Documents/manual.pdf", b"%PDF-1.4\n%demo\n");
    big("Documents/scans/passport-copy.pdf", 2);
    big("Music/Night Drive/01 - Neon Coast.flac", 9);
    big("Music/Night Drive/02 - Overpass.flac", 8);
    big("Music/Night Drive/03 - Last Exit.flac", 11);
    big("Music/podcast-episode-12.mp3", 6);
    big("Videos/summer-trip.mkv", 48);
    big("Videos/cat-vs-laser.mp4", 14);
    big("Games/Saves/backup-2026-09.tar", 5);
    w(".bashrc", b"# demo\n");
    let pics: [(&str, [[f32; 3]; 2], [[f32; 3]; 2], f32); 8] = [
        ("dunes.png", [[250.0, 170.0, 90.0], [255.0, 225.0, 160.0]], [[200.0, 120.0, 60.0], [150.0, 80.0, 40.0]], 0.7),
        ("lagoon.png", [[60.0, 150.0, 220.0], [170.0, 225.0, 245.0]], [[40.0, 140.0, 130.0], [20.0, 90.0, 80.0]], 0.25),
        ("meadow.png", [[120.0, 190.0, 240.0], [220.0, 240.0, 255.0]], [[110.0, 170.0, 70.0], [60.0, 120.0, 40.0]], 0.5),
        ("aurora.png", [[10.0, 30.0, 60.0], [40.0, 160.0, 130.0]], [[30.0, 40.0, 70.0], [15.0, 20.0, 40.0]], 0.85),
        ("sunset.png", [[90.0, 50.0, 130.0], [250.0, 140.0, 90.0]], [[70.0, 40.0, 90.0], [40.0, 20.0, 60.0]], 0.4),
        ("glacier.png", [[150.0, 190.0, 230.0], [235.0, 245.0, 255.0]], [[200.0, 220.0, 240.0], [120.0, 150.0, 190.0]], 0.15),
        ("canyon.png", [[230.0, 130.0, 80.0], [250.0, 200.0, 140.0]], [[170.0, 70.0, 40.0], [110.0, 40.0, 30.0]], 0.6),
        ("forest.png", [[90.0, 140.0, 120.0], [200.0, 220.0, 190.0]], [[40.0, 90.0, 60.0], [20.0, 50.0, 35.0]], 0.3),
    ];
    for (name, sky, hills, sun) in pics {
        demo_picture(&home.join("Pictures").join(name), sky, hills, sun);
    }
    // A project to read and to list in the terminal.
    let p = "Projects/starmap";
    w(&format!("{p}/Cargo.toml"), b"[package]\nname = \"starmap\"\nversion = \"0.3.0\"\nedition = \"2024\"\n\n[dependencies]\nserde = \"1\"\n");
    w(
        &format!("{p}/README.md"),
        b"# Starmap\n\nA tiny **night sky** planner: which constellations are up tonight, and when.\n\n> [!TIP]\n> Run it with `--city` to skip the location prompt.\n\n## Features\n\n- [x] Rise and set times\n- [x] Moon phase\n- [ ] Planet tracking\n\n| Key | Action |\n|:--|:--|\n| `n` | Next night |\n| `p` | Previous night |\n| `q` | Quit |\n\n```sh\ncargo run -- --city Lisbon\n```\n",
    );
    w(
        &format!("{p}/src/main.rs"),
        b"//! Starmap: what's up in the sky tonight.\n\nmod stars;\n\nuse std::env;\n\nuse stars::{Catalog, Sky};\n\nfn main() {\n    let city = env::args().skip_while(|a| a != \"--city\").nth(1).unwrap_or_else(|| \"Lisbon\".into());\n    let catalog = Catalog::load(\"data/stars.csv\").expect(\"no star catalog\");\n    let sky = Sky::tonight(&city);\n    // Brightest first, only what clears the horizon.\n    let mut up: Vec<_> = catalog.iter().filter(|s| sky.altitude(s) > 5.0).collect();\n    up.sort_by(|a, b| a.magnitude.total_cmp(&b.magnitude));\n    for star in up.iter().take(10) {\n        println!(\"{:<12} {:>5.1}\\u{b0}  mag {:.1}\", star.name, sky.altitude(star), star.magnitude);\n    }\n    println!(\"{} stars above {city}\", up.len());\n}\n",
    );
    w(
        &format!("{p}/src/stars.rs"),
        b"pub struct Star {\n    pub name: String,\n    pub magnitude: f32,\n}\n\npub struct Catalog(Vec<Star>);\n\nimpl Catalog {\n    pub fn load(path: &str) -> std::io::Result<Self> {\n        let text = std::fs::read_to_string(path)?;\n        Ok(Catalog(text.lines().filter_map(parse).collect()))\n    }\n    pub fn iter(&self) -> impl Iterator<Item = &Star> {\n        self.0.iter()\n    }\n}\n\nfn parse(line: &str) -> Option<Star> {\n    let (name, mag) = line.split_once(',')?;\n    Some(Star { name: name.into(), magnitude: mag.trim().parse().ok()? })\n}\n",
    );
    w(&format!("{p}/data/stars.csv"), b"Sirius,-1.46\nCanopus,-0.74\nArcturus,-0.05\nVega,0.03\n");
    // Downloads: a pacman package (the real thing, .PKGINFO inside), a
    // flatpak, a script, an archive of the pictures.
    let src = home.join(".cache/pkg-src");
    std::fs::create_dir_all(src.join("usr/bin")).unwrap();
    std::fs::write(src.join(".PKGINFO"), "pkgname = aurora-notes\npkgver = 2.4.1-1\n").unwrap();
    std::fs::write(src.join("usr/bin/aurora-notes"), "#!/bin/sh\n").unwrap();
    let dl = home.join("Downloads");
    let ok = std::process::Command::new("tar").arg("--zstd").arg("-cf").arg(dl.join("aurora-notes-2.4.1-1-x86_64.pkg.tar.zst")).arg("-C").arg(&src).args([".PKGINFO", "usr"]).status().unwrap();
    assert!(ok.success());
    std::fs::remove_dir_all(home.join(".cache")).unwrap();
    std::fs::write(dl.join("Pixel-Garden.flatpak"), vec![0x5au8; 300_000]).unwrap();
    std::fs::write(dl.join("setup-printer.sh"), "#!/bin/sh\necho configuring\n").unwrap();
    std::fs::write(dl.join("invoice-0815.pdf"), b"%PDF-1.4\n").unwrap();
    let ok = std::process::Command::new("bsdtar").arg("--format").arg("zip").arg("-cf").arg(dl.join("wallpapers.zip")).arg("-C").arg(home).arg("Pictures").status().unwrap();
    assert!(ok.success());
}

/// Stand-ins for sudo and pacman, for the install window.
fn demo_bin(bin: &std::path::Path) {
    use std::os::unix::fs::PermissionsExt;
    std::fs::create_dir_all(bin).unwrap();
    let script = |name: &str, body: &str| {
        std::fs::write(bin.join(name), body).unwrap();
        std::fs::set_permissions(bin.join(name), std::fs::Permissions::from_mode(0o755)).unwrap();
    };
    script("sudo", "#!/bin/sh\nexec \"$@\"\n");
    script(
        "pacman",
        "#!/bin/sh\necho 'loading packages...'\necho 'resolving dependencies...'\necho 'looking for conflicting packages...'\necho\necho 'Package (1)       New Version  Net Change'\necho\necho 'aurora-notes      2.4.1-1        3.21 MiB'\necho\necho 'Total Installed Size:  3.21 MiB'\necho\nprintf ':: Proceed with installation? [Y/n] '\nread a\n[ \"$a\" = n ] && exit 1\nexit 0\n",
    );
}

/// A Steam with made-up games, each with an icon.
fn demo_steam(root: &std::path::Path) {
    let w = |p: std::path::PathBuf, s: &[u8]| {
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(p, s).unwrap();
    };
    w(root.join("steamapps/libraryfolders.vdf"), format!("\"libraryfolders\"\n{{\n\t\"0\"\n\t{{\n\t\t\"path\"\t\t\"{}\"\n\t}}\n}}\n", root.display()).as_bytes());
    let games: [(u32, &str, [u8; 3], [u8; 3]); 6] = [
        (910010, "Starfall Drift", [40, 60, 160], [250, 200, 80]),
        (910020, "Hollow Lantern", [30, 30, 40], [250, 160, 60]),
        (910030, "Crimson Orbit", [120, 20, 40], [250, 120, 120]),
        (910040, "Tiny Harbor", [40, 140, 180], [250, 250, 250]),
        (910050, "Moss & Marrow", [40, 90, 50], [190, 230, 120]),
        (910060, "Neon Courier", [60, 20, 90], [80, 240, 230]),
    ];
    for (i, (id, name, bg, fg)) in games.into_iter().enumerate() {
        w(root.join(format!("steamapps/appmanifest_{id}.acf")), format!("\"AppState\"\n{{\n\t\"appid\"\t\t\"{id}\"\n\t\"name\"\t\t\"{name}\"\n\t\"installdir\"\t\t\"{name}\"\n}}\n").as_bytes());
        w(root.join(format!("steamapps/common/{name}/data.pak")), b"demo");
        std::fs::create_dir_all(root.join(format!("steamapps/compatdata/{id}/pfx/drive_c"))).unwrap();
        // An emblem: a ring, a dot, a bar, by game.
        let icon = root.join(format!("appcache/librarycache/{id}/{:040x}.jpg", id as u128 * 7919));
        std::fs::create_dir_all(icon.parent().unwrap()).unwrap();
        image::RgbImage::from_fn(128, 128, |x, y| {
            let (dx, dy) = (x as f32 - 64.0, y as f32 - 64.0);
            let r = (dx * dx + dy * dy).sqrt();
            // Distance outside the shape, in pixels: soft edges.
            let out = match i % 3 {
                0 => (r - 44.0).max(28.0 - r),
                1 => (r - 26.0).min((dy.abs() - 6.0).max(dx.abs() - 52.0)),
                _ => ((dx + dy).abs() / 1.414 - 10.0).min(r - 16.0),
            };
            let t = (0.5 - out).clamp(0.0, 1.0);
            let shade = 1.0 - y as f32 / 280.0;
            image::Rgb([0, 1, 2].map(|k| (bg[k] as f32 * shade * (1.0 - t) + fg[k] as f32 * t) as u8))
        })
        .save(&icon)
        .unwrap();
    }
}

/// A small menu, then the app menu: it shows all its items (an area once
/// kept the small one's size and the app menu showed two).
#[test]
#[ignore]
fn menu_size_screens() {
    let _shared = GLOBALS.read().unwrap_or_else(|e| e.into_inner());
    let dir = std::env::var_os("POLKA_TEST_DIR").map(PathBuf::from).expect("POLKA_TEST_DIR");
    let mut h = harness(dir);
    settle(&mut h);
    h.state_mut().focus_sidebar();
    let i = h.state().side_items.iter().position(|it| it.term).unwrap();
    h.state_mut().side_cursor = i;
    press(&mut h, &[Action::Actions]);
    press(&mut h, &[Action::Back]);
    h.state_mut().focus = crate::app::Focus::Panes;
    press(&mut h, &[Action::Menu]);
    let (id, n) = match &h.state().overlay {
        Some(o @ crate::app::Overlay::Menu(m)) => (egui::Id::new(("overlay", Some(std::mem::discriminant(o)), Some((m.title.clone(), m.items.len())))), m.items.len()),
        _ => panic!("no app menu"),
    };
    let rect = h.state().ctx.memory(|m| m.area_rect(id)).expect("no area");
    assert!(rect.height() >= n as f32 * 34.0, "app menu squeezed to {} for {n} items", rect.height());
    shot(&mut h, "m0-app-menu-after-small");
}

/// "Show in folder" from another program: the folder in a new tab with the
/// file under the cursor; several files selected; a folder already shown
/// reuses its tab; properties.
#[test]
#[ignore]
fn show_in_folder_screens() {
    use crate::fm1::Show;
    let _shared = GLOBALS.read().unwrap_or_else(|e| e.into_inner());
    let dir = std::fs::canonicalize(std::env::var_os("POLKA_TEST_DIR").expect("POLKA_TEST_DIR")).unwrap();
    let work = dir.join("shown");
    let _ = std::fs::remove_dir_all(&work);
    std::fs::create_dir_all(work.join("sub")).unwrap();
    for n in ["a.txt", "b.txt", "c.txt"] {
        std::fs::write(work.join(n), n).unwrap();
    }
    let mut h = harness(dir.clone());
    settle(&mut h);
    let tabs = h.state().tabs.len();
    h.state_mut().show_from_dbus(Show::Items(vec![work.join("b.txt")]), "");
    settle(&mut h);
    assert_eq!(h.state().tabs.len(), tabs + 1);
    assert_eq!(h.state().pane().loc, crate::vfs::Location::Local(work.clone()));
    assert_eq!(h.state().pane().current().unwrap().name, "b.txt");
    shot(&mut h, "fm0-show-item");
    // Same folder again: same tab; two files: both selected.
    h.state_mut().show_from_dbus(Show::Items(vec![work.join("c.txt"), work.join("a.txt")]), "");
    settle(&mut h);
    assert_eq!(h.state().tabs.len(), tabs + 1);
    assert_eq!(h.state().pane().current().unwrap().name, "c.txt");
    let mut sel: Vec<_> = h.state().pane().selected.iter().cloned().collect();
    sel.sort();
    assert_eq!(sel, vec!["a.txt", "c.txt"]);
    // A folder opens itself.
    h.state_mut().show_from_dbus(Show::Folders(vec![work.join("sub")]), "");
    settle(&mut h);
    assert_eq!(h.state().tabs.len(), tabs + 2);
    assert_eq!(h.state().pane().loc, crate::vfs::Location::Local(work.join("sub")));
    // Properties.
    h.state_mut().show_from_dbus(Show::Properties(vec![work.join("a.txt")]), "");
    settle(&mut h);
    assert!(matches!(h.state().overlay, Some(crate::app::Overlay::Props(_))));
    assert_eq!(h.state().pane().current().unwrap().name, "a.txt");
    shot(&mut h, "fm1-properties");
    // Started by D-Bus: the first request takes the first tab.
    let mut h = harness(dir);
    settle(&mut h);
    h.state_mut().dbus_fresh = true;
    h.state_mut().show_from_dbus(Show::Items(vec![work.join("a.txt")]), "");
    settle(&mut h);
    assert_eq!(h.state().tabs.len(), 1);
    assert_eq!(h.state().pane().current().unwrap().name, "a.txt");
}

/// A KDE-style theme with a dark grey monochrome trash. Icon themes are
/// listed once, at the first lookup, so every harness puts it in place.
fn kde_test_theme(data: &std::path::Path) {
    let theme = data.join("icons/PolkaKdeTest");
    if theme.exists() {
        return;
    }
    std::fs::create_dir_all(theme.join("places/22")).unwrap();
    std::fs::write(
        theme.join("places/22/user-trash.svg"),
        r#"<svg width="22" height="22" xmlns="http://www.w3.org/2000/svg"><defs><style id="current-color-scheme" type="text/css">.ColorScheme-Text { color:#363636; }</style></defs><rect class="ColorScheme-Text" x="5" y="4" width="12" height="15" fill="currentColor"/></svg>"#,
    )
    .unwrap();
    // An old GNOME trash family that draws a half-full bin too.
    for (n, c) in [("gnome-stock-trash-empty", "#3a3"), ("gnome-stock-trash", "#ca3"), ("gnome-stock-trash-full", "#c33")] {
        std::fs::write(theme.join(format!("places/22/{n}.svg")), format!(r#"<svg width="22" height="22" xmlns="http://www.w3.org/2000/svg"><rect x="5" y="4" width="12" height="15" fill="{c}"/></svg>"#)).unwrap();
    }
    std::fs::write(theme.join("index.theme"), "[Icon Theme]\nName=PolkaKdeTest\nInherits=hicolor\nDirectories=places/22\n\n[places/22]\nSize=22\nContext=Places\nType=Fixed\n").unwrap();
}

/// KDE's monochrome icons (ColorScheme-Text, dark grey) take the UI's text
/// colour, as Plasma gives them: the trash in Win11-like themes was dark
/// grey on the dark sidebar. POLKA_REAL_THEME also shoots an installed theme.
#[test]
#[ignore]
fn kde_icon_screens() {
    let _shared = GLOBALS.read().unwrap_or_else(|e| e.into_inner());
    let dir = std::env::var_os("POLKA_TEST_DIR").map(PathBuf::from).expect("POLKA_TEST_DIR");
    let mut h = harness(dir);
    h.state_mut().icons.set_theme(Some("PolkaKdeTest".into()));
    let text = h.state().ctx.style_of(egui::Theme::Dark).visuals.text_color();
    h.state_mut().icons.set_text_color(text);
    let u = h.state_mut().icons.named(&["user-trash"], 22).expect("no trash icon");
    let file = u.strip_prefix("file://").unwrap();
    let svg = std::fs::read_to_string(file).unwrap();
    let hex = format!("#{:02x}{:02x}{:02x}", text.r(), text.g(), text.b());
    assert!(svg.contains(&hex) && !svg.contains("#363636"), "{file}: {svg}");
    // Light: dark text, looked up again.
    let light = h.state().ctx.style_of(egui::Theme::Light).visuals.text_color();
    h.state_mut().icons.set_text_color(light);
    let u2 = h.state_mut().icons.named(&["user-trash"], 22).unwrap();
    assert_ne!(u, u2);
    if let Some(real) = std::env::var_os("POLKA_REAL_THEME") {
        h.state_mut().cfg.icon_theme = Some(real.to_string_lossy().into_owned());
        h.state_mut().icons.set_theme(Some(real.to_string_lossy().into_owned()));
        h.state_mut().icons.set_text_color(text);
        h.state_mut().refresh_sidebar();
        settle(&mut h);
        shot(&mut h, "kde-real-theme");
    }
}


/// Pasting into what's typed on the pad's keyboard: its own key, one line
/// in a field; into a terminal window as it's typed. Typing into a small
/// screen's terminal window leaves the terminal most of the lines.
#[test]
#[ignore]
fn osk_paste_screens() {
    use crate::app::{Cmd, Overlay, OskKey};
    let _shared = GLOBALS.read().unwrap_or_else(|e| e.into_inner());
    let dir = std::fs::canonicalize(std::env::var_os("POLKA_TEST_DIR").expect("POLKA_TEST_DIR")).unwrap();
    let mut h = harness_with(dir.clone(), [960.0, 600.0], "");
    settle(&mut h);
    h.state_mut().sys_clip = None;
    // A field: lines joined, at the caret.
    h.state_mut().text_clip = Some("two\nlines\n".into());
    h.state_mut().run(Cmd::NewFolder);
    settle(&mut h);
    h.state_mut().osk_key(OskKey::Char('a'));
    h.state_mut().osk_key(OskKey::Paste);
    let text = |h: &Harness<'static, App>| match &h.state().overlay {
        Some(Overlay::Osk(k)) => k.string(),
        _ => panic!("no keyboard"),
    };
    assert_eq!(text(&h), "atwo lines");
    settle(&mut h);
    shot(&mut h, "kp0-pasted");
    // Nothing to paste: said so, nothing typed.
    h.state_mut().text_clip = None;
    h.state_mut().osk_key(OskKey::Paste);
    assert_eq!(text(&h), "atwo lines");
    assert!(h.state().toast.is_some());
    press(&mut h, &[Action::Back]);
    // A command's window, typed into live: the paste goes in as typed.
    let cfg = h.state().cfg.clone();
    let t = crate::terminal::Terminal::with_command(&cfg.terminal, &dir, &h.state().ctx, "seq 1 60; printf 'Name? '; read a; echo \"got:$a\"; read b", "x").unwrap();
    h.state_mut().term_window = Some(Box::new(t));
    for _ in 0..150 {
        settle(&mut h);
        if window_screen(&h).contains("Name?") {
            break;
        }
    }
    press(&mut h, &[Action::Accept]);
    assert!(matches!(&h.state().overlay, Some(Overlay::Osk(k)) if k.live()));
    // Most of the screen stays the terminal's.
    let rows = window_screen(&h).lines().count();
    assert!(rows >= 12, "only {rows} lines while typing");
    h.state_mut().text_clip = Some("polka".into());
    h.state_mut().osk_key(OskKey::Paste);
    h.state_mut().osk_key(OskKey::Enter);
    for _ in 0..100 {
        settle(&mut h);
        if window_screen(&h).contains("got:polka") {
            break;
        }
    }
    assert!(window_screen(&h).contains("got:polka"), "{}", window_screen(&h));
    shot(&mut h, "kp1-window-typing");
    h.state_mut().overlay = None;
    h.state_mut().term_window = None;
}


/// The game mode: X11 in gamescope reports a handheld's scale from its
/// millimetres (2.25 for 1920x1200 here), which made everything huge; the
/// screen is made to look 800 points tall, and the zoom set there is the
/// game mode's own.
#[test]
#[ignore]
fn game_scale_screens() {
    let _shared = GLOBALS.read().unwrap_or_else(|e| e.into_inner());
    let dir = std::env::var_os("POLKA_TEST_DIR").map(PathBuf::from).expect("POLKA_TEST_DIR");
    let _ = harness(dir.clone());
    let mut h = Harness::builder()
        .with_size([1920.0 / 2.25, 1200.0 / 2.25])
        .with_pixels_per_point(2.25)
        .wgpu()
        .build_eframe(move |cc| {
            egui_extras::install_image_loaders(&cc.egui_ctx);
            crate::fonts::install(&cc.egui_ctx);
            App::new(cc.egui_ctx.clone(), Some(dir))
        });
    h.state_mut().game_mode = true;
    h.state_mut().cfg.zoom = 1.0;
    h.state_mut().cfg.zoom_game = 1.0;
    settle(&mut h);
    let ppp = h.state().ctx.pixels_per_point();
    assert!((ppp - 1.5).abs() < 0.01, "{ppp} pixels per point");
    let r = h.state().ctx.content_rect();
    assert!((r.height() - 800.0).abs() < 2.0 && (r.width() - 1280.0).abs() < 2.0, "{r:?}");
    shot(&mut h, "gs0-game-mode");
    // Its own zoom; the desktop's stays.
    h.state_mut().run(crate::app::Cmd::Settings);
    if let Some(crate::app::Overlay::Settings(st)) = h.state_mut().overlay.as_mut() {
        st.go_to_row(crate::app::row::ZOOM);
    }
    press(&mut h, &[Action::Right]);
    assert!(h.state().cfg.zoom_game > 1.0 && h.state().cfg.zoom == 1.0);
    settle(&mut h);
    assert!(h.state().ctx.pixels_per_point() > 1.55);
    press(&mut h, &[Action::Left]);
    close_settings(&mut h);
    // Not in the game mode: the desktop's scale as it is.
    h.state_mut().game_mode = false;
    settle(&mut h);
    assert!((h.state().ctx.pixels_per_point() - 2.25).abs() < 0.01);
}

/// Dual mode: each side on a tab of its own (marked L and R), switching
/// tabs moves only the active side and steps over the other's; "Show in
/// folder" opens on the left; the right side comes back where it was
/// (across starts too), or beside the left one if that's gone or not
/// remembered.
#[test]
#[ignore]
fn dual_tabs_screens() {
    use crate::app::Cmd;
    use crate::vfs::Location;
    // Its own config (XDG_CONFIG_HOME is the whole process's).
    let _alone = GLOBALS.write().unwrap_or_else(|e| e.into_inner());
    let dir = std::fs::canonicalize(std::env::var_os("POLKA_TEST_DIR").expect("POLKA_TEST_DIR")).unwrap().join("dualtabs");
    let _ = std::fs::remove_dir_all(&dir);
    for d in ["A", "B", "C"] {
        std::fs::create_dir_all(dir.join(d)).unwrap();
        std::fs::write(dir.join(d).join(format!("{d}.txt")), d).unwrap();
    }
    let (a, b, c) = (Location::Local(dir.join("A")), Location::Local(dir.join("B")), Location::Local(dir.join("C")));
    let mut h = harness_with(dir.join("A"), [1100.0, 680.0], "-dual");
    settle(&mut h);
    h.state_mut().cfg.dual = false;
    h.state_mut().cfg.remember_right = true;
    h.state_mut().cfg.right_dir = None;
    // On: the right side gets a tab beside the left one.
    h.state_mut().run(Cmd::ToggleDual);
    assert_eq!(h.state().tabs.len(), 2);
    assert_ne!(h.state().tab_of(0), h.state().tab_of(1));
    assert_eq!(h.state().pane_at(1).loc, a);
    let cfg = h.state().cfg.clone();
    h.state_mut().set_side(1);
    h.state_mut().pane_mut().navigate(b.clone(), None, &cfg);
    h.state_mut().set_side(0);
    // A new tab on the left; tabs back and forth leave the right alone and
    // step over its tab.
    h.state_mut().run(Cmd::OpenInNewTab(c.clone()));
    assert_eq!((h.state().tabs.len(), h.state().tab_of(0), h.state().tab_of(1)), (3, 2, 1));
    press(&mut h, &[Action::PrevTab]);
    assert_eq!(h.state().tab_of(0), 0, "the right side's tab wasn't stepped over");
    assert_eq!(h.state().pane_at(0).loc, a);
    assert_eq!(h.state().pane_at(1).loc, b);
    settle(&mut h);
    shot(&mut h, "dt0-left-and-right");
    // On the right: its tabs change, the left stays.
    h.state_mut().set_side(1);
    press(&mut h, &[Action::NextTab]);
    assert_eq!((h.state().tab_of(0), h.state().tab_of(1)), (0, 2));
    assert_eq!(h.state().pane_at(1).loc, c);
    assert_eq!(h.state().pane_at(0).loc, a);
    // The other side's tab clicked: that side becomes the active one.
    h.state_mut().pick_tab(0);
    assert_eq!(h.state().side(), 0);
    assert_eq!((h.state().tab_of(0), h.state().tab_of(1)), (0, 2));
    // "Show in folder", the right side active: a new tab on the left.
    h.state_mut().set_side(1);
    h.state_mut().show_from_dbus(crate::fm1::Show::Items(vec![dir.join("B/B.txt")]), "");
    assert_eq!(h.state().side(), 0);
    assert_eq!(h.state().pane_at(0).loc, b);
    assert_eq!(h.state().pane_at(1).loc, c, "the right pane moved");
    settle(&mut h);
    shot(&mut h, "dt1-shown-on-the-left");
    // A file shown over both sides (a page of its own, like the terminal):
    // the right side's tab clicked, the left goes back to its folder, and
    // a click on it later doesn't bring the page back.
    let t = h.state().tab;
    let shown = h.state_mut().show_viewer(t, dir.join("B/B.txt"), "B.txt".into(), 0, vec![]);
    assert!(h.state().cur_tab().page_shown());
    let right = h.state().tab_of(1);
    h.state_mut().pick_tab(right);
    assert_eq!(h.state().side(), 1);
    assert!(!h.state().tabs[h.state().tab_of(0)].page_shown(), "the left side still on the page's tab");
    assert_eq!(h.state().pane_at(0).loc, b);
    h.state_mut().set_side(0);
    assert!(!h.state().cur_tab().page_shown(), "the page came back on a click on the left");
    assert!(h.state().tabs[shown].viewer.is_some(), "the page's tab went");
    // Its tab clicked: it's shown again.
    h.state_mut().pick_tab(shown);
    assert!(h.state().cur_tab().page_shown());
    settle(&mut h);
    // Back to two tabs: the right side on its own one, at B.
    while h.state().tabs.len() > 1 {
        let n = h.state().tabs.len();
        h.state_mut().run(Cmd::CloseTabAt(n - 1));
    }
    assert!(!h.state().cfg.dual, "dual mode with one tab");
    h.state_mut().run(Cmd::ToggleDual);
    h.state_mut().set_side(1);
    h.state_mut().pane_mut().navigate(b.clone(), None, &cfg);
    h.state_mut().set_side(0);
    settle(&mut h);
    assert_eq!(h.state().cfg.right_dir.as_deref(), Some(dir.join("B").as_path()));
    // Off: the tab opened for the right side goes; on: it's back at B.
    h.state_mut().run(Cmd::ToggleDual);
    assert_eq!(h.state().tabs.len(), 1);
    h.state_mut().run(Cmd::ToggleDual);
    assert_eq!(h.state().pane_at(1).loc, b);
    // Next start: the same.
    h.state_mut().cfg.save();
    drop(h);
    let mut h = harness_with(dir.join("A"), [1100.0, 680.0], "-dual");
    settle(&mut h);
    assert!(h.state().cfg.dual);
    assert_eq!((h.state().pane_at(0).loc.clone(), h.state().pane_at(1).loc.clone()), (a.clone(), b.clone()));
    // Gone: beside the left one.
    h.state_mut().run(Cmd::ToggleDual);
    std::fs::remove_dir_all(dir.join("B")).unwrap();
    h.state_mut().run(Cmd::ToggleDual);
    assert_eq!(h.state().pane_at(1).loc, a);
    // Not remembered: beside the left one too.
    h.state_mut().set_side(1);
    h.state_mut().pane_mut().navigate(c.clone(), None, &cfg);
    h.state_mut().set_side(0);
    h.state_mut().cfg.remember_right = false;
    h.state_mut().run(Cmd::ToggleDual);
    h.state_mut().run(Cmd::ToggleDual);
    assert_eq!(h.state().pane_at(1).loc, a);
    // Leave the config as tests expect it.
    h.state_mut().cfg.remember_right = true;
    h.state_mut().cfg.dual = false;
    h.state_mut().cfg.right_dir = None;
    h.state_mut().cfg.save();
}

/// Dual mode as set: pages (a file shown, the terminal) open in a pane,
/// in the same one or the other; each pane with its own row of tabs; the
/// tabs kept for the next start.
#[test]
#[ignore]
fn dual_pages_screens() {
    use crate::app::Cmd;
    use crate::vfs::Location;
    let _alone = GLOBALS.write().unwrap_or_else(|e| e.into_inner());
    let dir = std::fs::canonicalize(std::env::var_os("POLKA_TEST_DIR").expect("POLKA_TEST_DIR")).unwrap().join("dualpages");
    let _ = std::fs::remove_dir_all(&dir);
    for d in ["A", "B", "C"] {
        std::fs::create_dir_all(dir.join(d)).unwrap();
        std::fs::write(dir.join(d).join(format!("{d}.txt")), format!("file {d}\n")).unwrap();
    }
    let (a, b, c) = (Location::Local(dir.join("A")), Location::Local(dir.join("B")), Location::Local(dir.join("C")));
    let click = |h: &mut Harness<'static, App>, at: egui::Pos2| {
        h.event(egui::Event::PointerMoved(at));
        h.step();
        h.event(egui::Event::PointerButton { pos: at, button: egui::PointerButton::Primary, pressed: true, modifiers: Default::default() });
        h.step();
        h.event(egui::Event::PointerButton { pos: at, button: egui::PointerButton::Primary, pressed: false, modifiers: Default::default() });
        settle(h);
    };
    let mut h = harness_with(dir.join("A"), [1100.0, 680.0], "-pages");
    settle(&mut h);
    h.state_mut().cfg.remember_right = false;
    h.state_mut().cfg.dual_pages = true;
    h.state_mut().cfg.pages_other = false;
    if !h.state().cfg.dual {
        h.state_mut().run(Cmd::ToggleDual);
    }
    let cfg = h.state().cfg.clone();
    h.state_mut().set_side(1);
    h.state_mut().pane_mut().navigate(b.clone(), None, &cfg);
    h.state_mut().set_side(0);
    settle(&mut h);
    // In the same pane: the file on the left, the right pane as it was.
    let i = h.state().pane().entries.iter().position(|e| e.name == "A.txt").unwrap();
    h.state_mut().pane_mut().set_cursor(i);
    h.state_mut().view_current();
    settle(&mut h);
    assert!(h.state().tabs[h.state().tab_of(0)].viewer.is_some(), "not on the left");
    assert_eq!(h.state().pane_at(1).loc, b);
    let divider = h.state().divider_x.expect("no line between the panes");
    shot(&mut h, "dp0-file-in-left-pane");
    // A click on the right pane: it's the active one, the file stays put.
    click(&mut h, egui::pos2(divider + 200.0, 400.0));
    assert_eq!(h.state().side(), 1);
    assert!(h.state().tabs[h.state().tab_of(0)].viewer.is_some(), "the file stepped aside");
    // A click into the file: the left is the active one again.
    click(&mut h, egui::pos2(divider - 200.0, 400.0));
    assert_eq!(h.state().side(), 0);
    h.state_mut().close_viewer();
    settle(&mut h);
    assert_eq!(h.state().pane_at(0).loc, a);
    assert!(!h.state().tabs[h.state().tab_of(0)].page_shown());
    // In the other pane: the file on the right (the active one now), the
    // left pane still at its folder.
    h.state_mut().cfg.pages_other = true;
    let n = h.state().tabs.len();
    h.state_mut().view_current();
    settle(&mut h);
    assert_eq!(h.state().side(), 1);
    assert!(h.state().tabs[h.state().tab_of(1)].viewer.is_some(), "not on the right");
    assert_eq!(h.state().pane_at(0).loc, a);
    shot(&mut h, "dp1-file-in-other-pane");
    // From the left again: the file shown there gives way, no new tab.
    h.state_mut().set_side(0);
    h.state_mut().view_current();
    assert_eq!(h.state().tabs.len(), n + 1);
    assert_eq!(h.state().side(), 1);
    // Closed: the right pane back on its folder.
    h.state_mut().close_viewer();
    settle(&mut h);
    assert_eq!(h.state().tabs.len(), n);
    assert_eq!((h.state().pane_at(0).loc.clone(), h.state().pane_at(1).loc.clone()), (a.clone(), b.clone()));
    // The terminal: in the other pane too.
    h.state_mut().set_side(0);
    h.state_mut().run(Cmd::TermOpen(None));
    settle(&mut h);
    assert_eq!(h.state().side(), 1);
    assert!(h.state().tabs[h.state().tab_of(1)].term.as_ref().is_some_and(|t| t.shown));
    assert_eq!(h.state().pane_at(0).loc, a);
    shot(&mut h, "dp2-terminal-in-other-pane");
    // L3 on the page: over to the other pane, and back.
    press(&mut h, &[Action::LeftStick]);
    assert_eq!(h.state().side(), 0);
    assert!(h.state().tabs[h.state().tab_of(1)].term.as_ref().is_some_and(|t| t.shown), "the terminal stepped aside");
    h.state_mut().set_side(1);
    h.state_mut().run(Cmd::TermClose);
    settle(&mut h);
    assert_eq!(h.state().tabs.len(), n);

    // Each pane with its own row of tabs.
    h.state_mut().cfg.dual_pages = false;
    h.state_mut().run(Cmd::ToggleDual);
    h.state_mut().cfg.dual_tabs = true;
    h.state_mut().run(Cmd::ToggleDual);
    while h.state().tabs.len() > 2 {
        let k = (0..h.state().tabs.len()).find(|&k| k != h.state().tab_of(0) && k != h.state().tab_of(1)).unwrap();
        h.state_mut().run(Cmd::CloseTabAt(k));
    }
    assert!(!h.state().tabs[h.state().tab_of(0)].right && h.state().tabs[h.state().tab_of(1)].right);
    h.state_mut().set_side(0);
    h.state_mut().run(Cmd::OpenInNewTab(c.clone()));
    h.state_mut().set_side(1);
    h.state_mut().run(Cmd::OpenInNewTab(a.clone()));
    let right_row: Vec<usize> = (0..h.state().tabs.len()).filter(|&k| h.state().tabs[k].right).collect();
    assert_eq!(right_row.len(), 2);
    settle(&mut h);
    shot(&mut h, "dp3-a-row-each");
    // The rows lie over their panes.
    let divider = h.state().divider_x.unwrap();
    let rects = h.state().tab_rects.clone();
    for k in 0..h.state().tabs.len() {
        let r = rects[k];
        if h.state().tabs[k].right {
            assert!(r.min.x > divider, "right tab {k} at {r:?}, the line at {divider}");
        } else {
            assert!(r.max.x < divider, "left tab {k} at {r:?}, the line at {divider}");
        }
    }
    // RB goes round the right row only; the left stays.
    let left = h.state().tab_of(0);
    for _ in 0..3 {
        press(&mut h, &[Action::NextTab]);
        assert!(h.state().tabs[h.state().tab].right);
        assert_eq!(h.state().tab_of(0), left);
    }
    // A left tab clicked: the left pane is the active one.
    let other_left = (0..h.state().tabs.len()).find(|&k| !h.state().tabs[k].right && k != left).unwrap();
    click(&mut h, rects[other_left].center());
    assert_eq!((h.state().side(), h.state().tab), (0, other_left));
    // Dragged into the right row: shown there, the left on its neighbour.
    h.state_mut().run(Cmd::TabToSide(other_left, 1));
    assert!(h.state().tabs[other_left].right);
    assert_eq!((h.state().side(), h.state().tab), (1, other_left));
    assert!(!h.state().tabs[h.state().tab_of(0)].right);
    settle(&mut h);
    shot(&mut h, "dp4-tab-moved-right");
    // The left row's last tab closed: the left pane goes.
    let l = h.state().tab_of(0);
    h.state_mut().run(Cmd::CloseTabAt(l));
    assert!(!h.state().cfg.dual, "still two panes");

    // One pane: the right's own tabs wait, hidden, and come back with it.
    h.state_mut().run(Cmd::ToggleDual);
    h.state_mut().set_side(1);
    h.state_mut().run(Cmd::OpenInNewTab(b.clone()));
    let rights: Vec<usize> = (0..h.state().tabs.len()).filter(|&k| h.state().tabs[k].right).collect();
    assert!(rights.len() >= 2, "{rights:?}");
    let n = h.state().tabs.len();
    h.state_mut().run(Cmd::ToggleDual);
    settle(&mut h);
    assert_eq!(h.state().tabs.len(), n, "the right's tabs went");
    assert!(!h.state().tabs[h.state().tab].right);
    for &k in &rights {
        assert!(h.state().tab_hidden(k));
        assert_eq!(h.state().tab_rects[k], egui::Rect::NOTHING, "right tab {k} in the row");
    }
    shot(&mut h, "dp5-one-pane-right-tabs-hidden");
    for _ in 0..3 {
        press(&mut h, &[Action::NextTab]);
        assert!(!h.state().tabs[h.state().tab].right, "RB went to a hidden tab");
    }
    // Kept for the next start, hidden still.
    let kept = crate::session::of(h.state());
    let mut h4 = harness_with(dir.join("C"), [1100.0, 680.0], "-pages");
    h4.state_mut().cfg.dual_tabs = true;
    h4.state_mut().cfg.dual = false;
    h4.state_mut().restore_tabs(kept, false);
    assert_eq!((0..h4.state().tabs.len()).filter(|&k| h4.state().tab_hidden(k)).count(), rights.len());
    drop(h4);
    h.state_mut().run(Cmd::ToggleDual);
    settle(&mut h);
    assert!(h.state().tabs[h.state().tab_of(1)].right && !h.state().tabs[h.state().tab_of(0)].right);
    assert_eq!((0..h.state().tabs.len()).filter(|&k| h.state().tabs[k].right).count(), rights.len());
    shot(&mut h, "dp6-right-tabs-back");
    // Started again (nothing kept): the right pane's tab in its own row.
    h.state_mut().cfg.save();
    let h5 = harness_with(dir.join("A"), [1100.0, 680.0], "-pages");
    assert!(h5.state().cfg.dual && h5.state().cfg.dual_tabs);
    assert!(h5.state().tabs[h5.state().tab_of(1)].right, "the right pane's tab in the left row");
    assert!(!h5.state().tabs[h5.state().tab_of(0)].right);
    drop(h5);
    // The left row's last tab closed again: one pane on the right's tabs.
    while (0..h.state().tabs.len()).filter(|&k| !h.state().tabs[k].right).count() > 1 {
        let k = (0..h.state().tabs.len()).find(|&k| !h.state().tabs[k].right && k != h.state().tab_of(0)).unwrap();
        h.state_mut().run(Cmd::CloseTabAt(k));
    }
    let l = h.state().tab_of(0);
    h.state_mut().run(Cmd::CloseTabAt(l));
    assert!(!h.state().cfg.dual);
    assert!((0..h.state().tabs.len()).all(|k| !h.state().tab_hidden(k)), "tabs hidden with no left row");

    // The tabs kept: as they were, back at the next start.
    h.state_mut().run(Cmd::ToggleDual);
    settle(&mut h);
    let kept = crate::session::of(h.state());
    let locs: Vec<_> = h.state().tabs.iter().map(|t| (t.pane.loc.clone(), t.right)).collect();
    let (t0, t1) = (h.state().tab_of(0), h.state().tab_of(1));
    let mut h2 = harness_with(dir.join("C"), [1100.0, 680.0], "-pages");
    h2.state_mut().restore_tabs(kept, false);
    settle(&mut h2);
    assert_eq!(h2.state().tabs.iter().map(|t| (t.pane.loc.clone(), t.right)).collect::<Vec<_>>(), locs);
    assert_eq!((h2.state().tab_of(0), h2.state().tab_of(1)), (t0, t1));
    // Started for a folder: it's after them, shown on the left.
    let kept = crate::session::of(h.state());
    let mut h3 = harness_with(dir.join("C"), [1100.0, 680.0], "-pages");
    h3.state_mut().restore_tabs(kept, true);
    assert_eq!(h3.state().tabs.len(), locs.len() + 1);
    assert_eq!(h3.state().pane_at(0).loc, c);
    assert_eq!(h3.state().side(), 0);
    assert_eq!(h3.state().tab_of(1), t1);
    drop((h2, h3));
    h.state_mut().cfg.dual = false;
    h.state_mut().cfg.dual_tabs = false;
    h.state_mut().cfg.remember_right = true;
    h.state_mut().cfg.save();
}

/// Pages in narrow panes (dual mode): each kept inside its own pane, the
/// other one's untouched, whatever the line between them.
#[test]
#[ignore]
fn narrow_pages_screens() {
    use crate::app::Cmd;
    use crate::vfs::Location;
    let _alone = GLOBALS.write().unwrap_or_else(|e| e.into_inner());
    let dir = std::fs::canonicalize(std::env::var_os("POLKA_TEST_DIR").expect("POLKA_TEST_DIR")).unwrap().join("narrowpages");
    let _ = std::fs::remove_dir_all(&dir);
    for (p, kib) in [("Games/Townfall/data.pak", 600), ("Music/a very long album name indeed/01.flac", 300), ("Photos/2025/a.jpg", 70), ("notes.txt", 8)] {
        let p = dir.join(p);
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(p, vec![7u8; kib * 1024]).unwrap();
    }
    std::fs::write(dir.join("long.txt"), "a line long enough to run past a narrow pane's edge, and then some more words\n".repeat(20)).unwrap();
    let mut h = harness_with(dir.clone(), [1100.0, 680.0], "-narrow");
    settle(&mut h);
    h.state_mut().cfg.dual_pages = true;
    h.state_mut().cfg.pages_other = false;
    h.state_mut().cfg.dual_tabs = false;
    if !h.state().cfg.dual {
        h.state_mut().run(Cmd::ToggleDual);
    }
    let cfg = h.state().cfg.clone();
    h.state_mut().set_side(1);
    h.state_mut().pane_mut().navigate(Location::Local(dir.clone()), None, &cfg);
    h.state_mut().set_side(0);
    for (split, side) in [(0.2_f32, 0usize), (0.8, 1)] {
        h.state_mut().cfg.dual_split = split;
        h.state_mut().set_side(side);
        h.state_mut().open_usage(Some(dir.clone()));
        for _ in 0..40 {
            settle(&mut h);
            if h.state().cur_tab().usage.as_ref().is_some_and(|u| matches!(u.state, crate::usage::State::Ready(_))) {
                break;
            }
        }
        for mode in 0..3u8 {
            if let Some(u) = h.state_mut().tabs.iter_mut().find_map(|t| t.usage.as_deref_mut()) {
                u.mode = crate::usage::Mode::from(mode);
            }
            settle(&mut h);
            shot(&mut h, &format!("np-usage-{side}-{mode}"));
        }
        h.state_mut().run(Cmd::UsageClose);
        settle(&mut h);
        let i = h.state().pane().entries.iter().position(|e| e.name == "long.txt").unwrap();
        h.state_mut().pane_mut().set_cursor(i);
        h.state_mut().view_current();
        settle(&mut h);
        shot(&mut h, &format!("np-text-{side}"));
        h.state_mut().close_viewer();
        h.state_mut().run(Cmd::TermOpen(None));
        settle(&mut h);
        shot(&mut h, &format!("np-term-{side}"));
        h.state_mut().run(Cmd::TermClose);
        h.state_mut().run(Cmd::TorrentsOpen);
        settle(&mut h);
        shot(&mut h, &format!("np-torrents-{side}"));
        h.state_mut().run(Cmd::TorrentsClose);
        settle(&mut h);
    }
    h.state_mut().cfg.dual = false;
    h.state_mut().cfg.dual_pages = false;
    h.state_mut().cfg.dual_split = 0.5;
    h.state_mut().cfg.save();
}

/// Windows installers unpacked without Wine: a self-extracting 7z, Inno
/// Setup (innoextract, when there's one and a sample), a repack told
/// apart, a plain program refused.
#[test]
#[ignore]
fn installer_screens() {
    use crate::app::Cmd;
    use crate::i18n::tr;
    use std::path::Path;
    use crate::vfs::Location;
    let _alone = GLOBALS.write().unwrap_or_else(|e| e.into_inner());
    let dir = std::fs::canonicalize(std::env::var_os("POLKA_TEST_DIR").expect("POLKA_TEST_DIR")).unwrap().join("installers");
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("repack")).unwrap();
    // innoextract from the fixtures if the system has none.
    let tools = PathBuf::from(concat!(env!("CARGO_MANIFEST_DIR"), "/target/tools/usr/bin"));
    if tools.join("innoextract").is_file() {
        let path = std::env::var_os("PATH").unwrap_or_default();
        unsafe { std::env::set_var("PATH", std::env::join_paths(std::iter::once(tools.clone()).chain(std::env::split_paths(&path))).unwrap()) };
    }
    let sfx = Path::new("/usr/lib/7zip/7zCon.sfx");
    let made = sfx.is_file() && {
        std::fs::write(dir.join("readme.txt"), "inside the installer\n").unwrap();
        std::fs::create_dir_all(dir.join("data")).unwrap();
        std::fs::write(dir.join("data/level.pak"), vec![3u8; 300_000]).unwrap();
        std::process::Command::new("7z").current_dir(&dir).args(["a", "-sfx7zCon.sfx", "-mx1", "Mod Pack Setup.exe", "readme.txt", "data"]).output().is_ok_and(|o| o.status.success())
    };
    let _ = std::fs::remove_file(dir.join("readme.txt"));
    let _ = std::fs::remove_dir_all(dir.join("data"));
    // A program that is just a program.
    if sfx.is_file() {
        std::fs::copy(sfx, dir.join("tool.exe")).unwrap();
    }
    let inno = PathBuf::from(concat!(env!("CARGO_MANIFEST_DIR"), "/target/fixtures/inno/isetup-5.5.8-unicode.exe"));
    let have_inno = inno.is_file() && crate::convert::has("innoextract");
    if inno.is_file() {
        std::fs::copy(&inno, dir.join("isetup.exe")).unwrap();
        // A repack: the same outside, FreeArc data beside it.
        std::fs::copy(&inno, dir.join("repack/setup.exe")).unwrap();
        let mut bin = b"ArC\x01".to_vec();
        bin.extend([0u8; 64]);
        std::fs::write(dir.join("repack/fg-01.bin"), bin).unwrap();
    }
    let mut h = harness(dir.clone());
    settle(&mut h);
    let cfg = h.state().cfg.clone();
    let unpack = |h: &mut Harness<'static, App>, name: &str| {
        let i = h.state().pane().entries.iter().position(|e| e.name == name).unwrap_or_else(|| panic!("no {name}"));
        h.state_mut().pane_mut().set_cursor(i);
        h.state_mut().toast = None;
        press(h, &[Action::Actions]);
        let at = match &h.state().overlay {
            Some(crate::app::Overlay::Menu(m)) => m.items.iter().position(|it| it.label == tr("Unpack installer")),
            _ => None,
        };
        assert!(at.is_some(), "no \"Unpack installer\" for {name}");
        h.state_mut().overlay = None;
        h.state_mut().run(Cmd::UnpackInstaller);
        wait_jobs(h);
        settle(h);
        h.state().toast.as_ref().map(|t| t.0.clone())
    };
    if made {
        let err = unpack(&mut h, "Mod Pack Setup.exe");
        assert_eq!(err, None, "the self-extracting 7z");
        let out = dir.join("Mod Pack Setup");
        assert_eq!(std::fs::read_to_string(out.join("readme.txt")).unwrap(), "inside the installer\n");
        assert_eq!(std::fs::metadata(out.join("data/level.pak")).unwrap().len(), 300_000);
        assert!(h.state().pane().entries.iter().any(|e| e.name == "Mod Pack Setup" && e.is_dir), "the folder isn't listed");
        shot(&mut h, "in0-sfx-unpacked");
        // Again: a folder of its own, not into the first.
        unpack(&mut h, "Mod Pack Setup.exe");
        assert!(dir.join("Mod Pack Setup (2)/readme.txt").is_file());
        let err = unpack(&mut h, "tool.exe");
        assert!(err.as_deref().is_some_and(|e| e.contains(tr("Not an installer Polka can unpack"))), "{err:?}");
        assert!(!dir.join("tool").exists(), "a folder left for nothing");
    }
    if have_inno {
        let err = unpack(&mut h, "isetup.exe");
        assert_eq!(err, None, "Inno Setup");
        assert!(dir.join("isetup/ISCC.exe").is_file(), "{:?}", std::fs::read_dir(dir.join("isetup")).map(|r| r.flatten().map(|e| e.file_name()).collect::<Vec<_>>()));
        shot(&mut h, "in1-inno-unpacked");
    }
    if inno.is_file() {
        h.state_mut().pane_mut().navigate(Location::Local(dir.join("repack")), None, &cfg);
        settle(&mut h);
        let err = unpack(&mut h, "setup.exe");
        // (A real one's installer carries unarc.dll; this stand-in doesn't.)
        assert!(err.as_deref().is_some_and(|e| e.contains("unarc.dll")), "{err:?}");
        assert!(!dir.join("repack/setup").exists());
        shot(&mut h, "in2-repack-refused");
    }
    // Something that isn't one: no such item.
    std::fs::write(dir.join("notes.txt"), "x").unwrap();
    h.state_mut().pane_mut().navigate(Location::Local(dir.clone()), None, &cfg);
    settle(&mut h);
    let i = h.state().pane().entries.iter().position(|e| e.name == "notes.txt").unwrap();
    h.state_mut().pane_mut().set_cursor(i);
    press(&mut h, &[Action::Actions]);
    if let Some(crate::app::Overlay::Menu(m)) = &h.state().overlay {
        assert!(!m.items.iter().any(|it| it.label == tr("Unpack installer")));
    }
}

/// The mouse in dual mode: an address field held a moment widens; a drag
/// resting on a crumb of the path or on a sidebar place opens it there.
#[test]
#[ignore]
fn spring_screens() {
    use crate::vfs::Location;
    use egui::{Event, PointerButton, Pos2, pos2, vec2};
    // Dual mode gets saved: others must not start meanwhile.
    let _only = GLOBALS.write().unwrap_or_else(|e| e.into_inner());
    let dir = std::fs::canonicalize(std::env::var_os("POLKA_TEST_DIR").expect("POLKA_TEST_DIR")).unwrap().join("spring");
    let _ = std::fs::remove_dir_all(&dir);
    let deep = dir.join("Projects/alpha/src/module");
    std::fs::create_dir_all(&deep).unwrap();
    std::fs::write(deep.join("lib.rs"), "fn main() {}\n").unwrap();
    std::fs::create_dir_all(dir.join("Inbox")).unwrap();
    std::fs::write(dir.join("Inbox/report.txt"), "hi\n").unwrap();
    std::fs::create_dir_all(dir.join("Pinned/Sub")).unwrap();
    std::fs::write(dir.join("Pinned/Sub/old.txt"), "old\n").unwrap();
    let zip = std::process::Command::new("python3").args(["-c", "import sys, zipfile; zipfile.ZipFile(sys.argv[1], 'w').write(sys.argv[2], 'old.txt')"]).arg(dir.join("Pinned/Sub/box.zip")).arg(dir.join("Pinned/Sub/old.txt")).status().unwrap();
    assert!(zip.success());
    let mut h = harness(deep.clone());
    settle(&mut h);
    let mut cfg = h.state().cfg.clone();
    cfg.dual = false;
    cfg.view = crate::config::ViewMode::List;
    cfg.pinned = vec![dir.join("Pinned")];
    h.state_mut().cfg = cfg.clone();
    h.state_mut().refresh_sidebar();
    h.state_mut().run(crate::app::Cmd::ToggleDual);
    h.state_mut().pane_at_mut(1).navigate(Location::Local(dir.join("Inbox")), None, &cfg);
    settle(&mut h);
    let wait = |h: &mut Harness<'static, App>, ms: u64| {
        let end = std::time::Instant::now() + std::time::Duration::from_millis(ms);
        while std::time::Instant::now() < end {
            h.step();
            std::thread::sleep(std::time::Duration::from_millis(30));
        }
    };
    let move_to = |h: &mut Harness<'static, App>, p: Pos2| {
        h.event(Event::PointerMoved(p));
        h.step();
    };
    let button = |h: &mut Harness<'static, App>, p: Pos2, down: bool| {
        h.event(Event::PointerMoved(p));
        h.event(Event::PointerButton { pos: p, button: PointerButton::Primary, pressed: down, modifiers: egui::Modifiers::NONE });
        h.step();
    };
    // Held on the left address a moment: it widens; away, it's back.
    let even = h.state().addr_mid.expect("no split address");
    let on_left = h.state().crumb_rects.iter().filter(|c| c.0 == 0).map(|c| c.1).last().unwrap();
    move_to(&mut h, on_left.center());
    wait(&mut h, 150);
    assert!((h.state().addr_mid.unwrap() - even).abs() < 2.0, "widened at once");
    wait(&mut h, 600);
    let wide = h.state().addr_mid.unwrap();
    assert!(wide > even + 150.0, "{wide} vs {even}");
    // The other folded to a square the size of a button.
    let folded = h.state().addr_rects.iter().find(|r| r.0 == 1).map(|r| r.1).unwrap();
    assert!((folded.width() - folded.height()).abs() < 3.0, "not a square: {folded:?}");
    shot(&mut h, "sp0-address-widened");
    // Clicked, it makes its pane the active one.
    h.state_mut().set_side(0);
    button(&mut h, folded.center(), true);
    button(&mut h, folded.center(), false);
    settle(&mut h);
    assert_eq!(h.state().side(), 1);
    h.state_mut().set_side(0);
    // (That click folded the left one back.)
    // Both halves as they are, or the left one widened.
    let widths = |h: &Harness<'static, App>| {
        let r = &h.state().addr_rects;
        (r[0].1.width(), r[1].1.width())
    };
    let left_wide = |h: &Harness<'static, App>| {
        let (l, r) = widths(h);
        l > r + 300.0
    };
    let even_now = |h: &Harness<'static, App>| {
        let (l, r) = widths(h);
        (l - r).abs() < 200.0
    };
    // (The mouse stays on the square: the right one may widen in turn.)
    assert!(!left_wide(&h), "the click on the square didn't fold the other");
    // Away: it stays a while; a click elsewhere folds it back at once…
    let away = pos2(on_left.min.x, 400.0);
    button(&mut h, away, true);
    button(&mut h, away, false);
    wait(&mut h, 400);
    assert!(even_now(&h), "{:?}", widths(&h));
    move_to(&mut h, on_left.center());
    wait(&mut h, 600);
    assert!(left_wide(&h));
    move_to(&mut h, away);
    wait(&mut h, 600);
    assert!(left_wide(&h), "folded straight away");
    button(&mut h, away, true);
    button(&mut h, away, false);
    wait(&mut h, 400);
    assert!(even_now(&h), "a click didn't fold it");
    // …else it does by itself after the wait.
    move_to(&mut h, on_left.center());
    wait(&mut h, 600);
    assert!(left_wide(&h));
    move_to(&mut h, away);
    wait(&mut h, 2500);
    assert!(even_now(&h), "didn't come back");
    // Drag report.txt from the right pane; rest it on the left "alpha".
    h.state_mut().set_side(1);
    settle(&mut h);
    let p = h.state().pane();
    let i = p.entries.iter().position(|e| e.name == "report.txt").unwrap();
    let (_, row, _) = *p.drawn.iter().find(|d| d.0 == i).unwrap();
    let from = pos2(row.min.x + 40.0, row.center().y);
    button(&mut h, from, true);
    for k in 1..6 {
        move_to(&mut h, from + vec2(k as f32 * 12.0, k as f32 * 6.0));
    }
    assert!(h.state().drag.is_some(), "no drag");
    // Onto the left address: dragging, it widens at once, so the crumbs
    // are still by the time the drag rests on one.
    let alpha = Location::Local(dir.join("Projects/alpha"));
    move_to(&mut h, on_left.center());
    wait(&mut h, 300);
    assert!(h.state().addr_mid.unwrap() > even + 150.0, "not widened for the drag");
    let crumb = h.state().crumb_rects.iter().find(|c| c.0 == 0 && c.2 == alpha).map(|c| c.1).expect("no alpha crumb");
    move_to(&mut h, crumb.center());
    wait(&mut h, 300);
    assert_eq!(h.state().pane_at(0).loc, Location::Local(deep.clone()), "opened before the wait");
    shot(&mut h, "sp1-resting-on-a-crumb");
    wait(&mut h, 500);
    assert_eq!(h.state().pane_at(0).loc, alpha);
    assert_eq!(h.state().side(), 0);
    assert!(h.state().drag.is_some(), "the drag ended");
    // On to a sidebar place: the active (left) pane goes there.
    let pinned = h.state().side_items.iter().position(|s| s.loc == Location::Local(dir.join("Pinned"))).unwrap();
    let row = h.state().side_rects[pinned];
    move_to(&mut h, row.center());
    wait(&mut h, 800);
    assert_eq!(h.state().pane_at(0).loc, Location::Local(dir.join("Pinned")));
    assert_eq!(h.state().pane_at(1).loc, Location::Local(dir.join("Inbox")));
    // Into a folder of the list, then into an archive there.
    let rest_on = |h: &mut Harness<'static, App>, name: &str| {
        let p = h.state().pane_at(0);
        let i = p.entries.iter().position(|e| e.name == name).unwrap_or_else(|| panic!("no {name}: {:?} {:?}", p.loc, p.entries.iter().map(|e| &e.name).collect::<Vec<_>>()));
        let row = p.drawn.iter().find(|d| d.0 == i).unwrap().1;
        move_to(h, row.center());
    };
    rest_on(&mut h, "Sub");
    wait(&mut h, 300);
    assert_eq!(h.state().pane_at(0).loc, Location::Local(dir.join("Pinned")), "opened before the wait");
    shot(&mut h, "sp2-resting-on-a-folder");
    // Off the list as soon as it opens: box.zip comes up under the pointer
    // and would open in turn.
    let end = std::time::Instant::now() + std::time::Duration::from_millis(800);
    while h.state().pane_at(0).loc != Location::Local(dir.join("Pinned/Sub")) && std::time::Instant::now() < end {
        wait(&mut h, 20);
    }
    assert_eq!(h.state().pane_at(0).loc, Location::Local(dir.join("Pinned/Sub")));
    move_to(&mut h, pos2(300.0, 660.0));
    settle(&mut h);
    rest_on(&mut h, "box.zip");
    wait(&mut h, 800);
    assert_eq!(h.state().pane_at(0).loc, crate::vfs::archive_loc(dir.join("Pinned/Sub/box.zip")));
    assert_eq!(h.state().pane_at(1).loc, Location::Local(dir.join("Inbox")));
    // A third tab: held over it, the left side switches to it.
    let left = h.state().tab;
    h.state_mut().run(crate::app::Cmd::NewTab);
    h.state_mut().pane_mut().navigate(Location::Local(dir.join("Projects")), None, &cfg);
    let third = h.state().tab;
    h.state_mut().pick_tab(left);
    settle(&mut h);
    assert_eq!(h.state().tab, left);
    let r = h.state().tab_rects[third];
    move_to(&mut h, r.center());
    wait(&mut h, 300);
    assert_eq!(h.state().tab, left, "switched before the wait");
    shot(&mut h, "sp3-resting-on-a-tab");
    wait(&mut h, 500);
    assert_eq!(h.state().tab, third);
    assert_eq!(h.state().pane_at(0).loc, Location::Local(dir.join("Projects")));
    assert_eq!(h.state().pane_at(1).loc, Location::Local(dir.join("Inbox")));
    assert!(h.state().drag.is_some(), "the drag ended");
    // Let go over nothing in particular: the drag just ends.
    h.state_mut().drag = None;
    button(&mut h, pos2(600.0, 660.0), false);
    settle(&mut h);
    assert!(std::fs::metadata(dir.join("Inbox/report.txt")).is_ok());
}

/// Out of the trash: back where it came from (a folder made again if it's
/// gone), asking when something is there now. The bin's icon on a theme
/// with an empty, a half-full and a full one.
#[test]
#[ignore]
fn trash_restore_screens() {
    use crate::app::Cmd;
    use crate::i18n::tr;
    use crate::vfs::Location;
    // The trash is the process's own, as is the one other tests empty.
    let _only = GLOBALS.write().unwrap_or_else(|e| e.into_inner());
    let dir = std::fs::canonicalize(std::env::var_os("POLKA_TEST_DIR").expect("POLKA_TEST_DIR")).unwrap().join("restore");
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let mut h = harness(dir.clone());
    let trash = dirs::data_dir().unwrap().join("Trash");
    assert!(trash.starts_with(std::env::temp_dir()), "not the test's own trash: {trash:?}");
    for sub in ["files", "info"] {
        let _ = std::fs::remove_dir_all(trash.join(sub));
        std::fs::create_dir_all(trash.join(sub)).unwrap();
    }
    // The icon: empty, a few items, many.
    h.state_mut().cfg.icon_theme = Some("PolkaKdeTest".into());
    h.state_mut().icons.set_theme(Some("PolkaKdeTest".into()));
    let bin_icon = |h: &mut Harness<'static, App>| {
        h.state_mut().refresh_sidebar();
        let it = h.state().side_items.iter().find(|s| s.label == tr("Trash")).expect("no trash");
        it.custom_icon.clone()
    };
    assert_eq!(bin_icon(&mut h).as_deref(), Some("gnome-stock-trash-empty"));
    let put = |name: &str, from: &str| {
        std::fs::write(trash.join("files").join(name), name).unwrap();
        std::fs::write(trash.join("info").join(format!("{name}.trashinfo")), format!("[Trash Info]\nPath={from}\nDeletionDate=2026-10-19T10:00:00\n")).unwrap();
    };
    let enc = |p: &std::path::Path| p.to_string_lossy().replace(' ', "%20");
    put("my note.txt", &enc(&dir.join("my note.txt")));
    put("b.txt", &enc(&dir.join("b.txt")));
    put("c.txt", &enc(&dir.join("gone/c.txt")));
    assert_eq!(bin_icon(&mut h).as_deref(), Some("gnome-stock-trash"));
    settle(&mut h);
    shot(&mut h, "tr0-half-full");
    for i in 0..crate::app::TRASH_FULL {
        put(&format!("junk{i}"), &format!("/nowhere/junk{i}"));
    }
    assert_eq!(bin_icon(&mut h).as_deref(), Some("gnome-stock-trash-full"));
    for i in 0..crate::app::TRASH_FULL {
        let _ = std::fs::remove_file(trash.join(format!("files/junk{i}")));
        let _ = std::fs::remove_file(trash.join(format!("info/junk{i}.trashinfo")));
    }
    // b.txt is back already: restoring asks.
    std::fs::write(dir.join("b.txt"), "a new one").unwrap();
    let cfg = h.state().cfg.clone();
    h.state_mut().pane_mut().navigate(Location::Local(trash.join("files")), None, &cfg);
    settle(&mut h);
    {
        let p = h.state_mut().pane_mut();
        for n in ["my note.txt", "b.txt", "c.txt"] {
            p.selected.insert(n.into());
        }
    }
    h.state_mut().handle(Input::Press(Action::Actions));
    let items: Vec<String> = match &h.state().overlay {
        Some(crate::app::Overlay::Menu(m)) => m.items.iter().map(|i| i.label.clone()).collect(),
        _ => Vec::new(),
    };
    assert!(items.iter().any(|l| l == tr("Restore")), "{items:?}");
    h.state_mut().overlay = None;
    h.state_mut().run(Cmd::RestoreAsk);
    let (title, labels) = match &h.state().overlay {
        Some(crate::app::Overlay::Menu(m)) => (m.title.clone(), m.items.iter().map(|i| i.label.clone()).collect::<Vec<_>>()),
        _ => panic!("no question"),
    };
    assert!(title.contains("b.txt"), "{title}");
    assert_eq!(labels, [tr("Keep both"), tr("Replace"), tr("Skip"), tr("Cancel")]);
    settle(&mut h);
    shot(&mut h, "tr1-restore-clash");
    press(&mut h, &[Action::Accept]);
    wait_jobs(&mut h);
    assert_eq!(std::fs::read_to_string(dir.join("my note.txt")).unwrap(), "my note.txt");
    assert_eq!(std::fs::read_to_string(dir.join("b.txt")).unwrap(), "a new one");
    assert_eq!(std::fs::read_to_string(dir.join("b (2).txt")).unwrap(), "b.txt");
    assert_eq!(std::fs::read_to_string(dir.join("gone/c.txt")).unwrap(), "c.txt");
    assert_eq!(std::fs::read_dir(trash.join("files")).unwrap().count(), 0);
    assert_eq!(std::fs::read_dir(trash.join("info")).unwrap().count(), 0);
    settle(&mut h);
    assert_eq!(bin_icon(&mut h).as_deref(), Some("gnome-stock-trash-empty"));
    shot(&mut h, "tr2-restored");
}

/// Changes made by other programs show up on their own: a file added, the
/// one under the cursor removed (the cursor keeps its place), the
/// selection kept; the trash's look follows it too.
#[test]
#[ignore]
fn outside_change_screens() {
    let _only = GLOBALS.write().unwrap_or_else(|e| e.into_inner());
    let dir = std::fs::canonicalize(std::env::var_os("POLKA_TEST_DIR").expect("POLKA_TEST_DIR")).unwrap().join("outside");
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    for n in ["a.txt", "b.txt", "c.txt", "d.txt"] {
        std::fs::write(dir.join(n), n).unwrap();
    }
    let mut h = harness(dir.clone());
    settle(&mut h);
    let names = |h: &Harness<'static, App>| h.state().pane().entries.iter().map(|e| e.name.clone()).collect::<Vec<_>>();
    let wait = |h: &mut Harness<'static, App>| {
        let end = std::time::Instant::now() + std::time::Duration::from_millis(1500);
        while std::time::Instant::now() < end {
            h.step();
            std::thread::sleep(std::time::Duration::from_millis(50));
        }
    };
    h.state_mut().pane_mut().cursor = 2;
    h.state_mut().pane_mut().selected.insert("a.txt".into());
    // The stamp has a coarse clock on some filesystems: be sure it moves.
    std::thread::sleep(std::time::Duration::from_millis(20));
    std::fs::write(dir.join("aa.txt"), "new").unwrap();
    wait(&mut h);
    assert_eq!(names(&h), ["a.txt", "aa.txt", "b.txt", "c.txt", "d.txt"]);
    assert_eq!(h.state().pane().current().unwrap().name, "c.txt", "the cursor left its item");
    assert!(h.state().pane().selected.contains("a.txt"));
    shot(&mut h, "oc0-added");
    // The item under the cursor goes: the cursor stays in its place.
    std::fs::remove_file(dir.join("c.txt")).unwrap();
    wait(&mut h);
    assert_eq!(names(&h), ["a.txt", "aa.txt", "b.txt", "d.txt"]);
    assert_eq!(h.state().pane().cursor, 3);
    assert!(h.state().pane().selected.contains("a.txt"));
    // Something put in the trash elsewhere: its icon fills.
    let trash = dirs::data_dir().unwrap().join("Trash");
    assert!(trash.starts_with(std::env::temp_dir()));
    for sub in ["files", "info"] {
        let _ = std::fs::remove_dir_all(trash.join(sub));
        std::fs::create_dir_all(trash.join(sub)).unwrap();
    }
    wait(&mut h);
    let bin = |h: &Harness<'static, App>| h.state().side_items.iter().find(|s| s.label == crate::i18n::tr("Trash")).unwrap().icon[0];
    assert_eq!(bin(&h), "user-trash");
    std::fs::write(trash.join("files/x"), "x").unwrap();
    wait(&mut h);
    assert_eq!(bin(&h), "user-trash-full");
    let _ = std::fs::remove_file(trash.join("files/x"));
}

/// A whole theme's folders in one of its colours (Papirus has many): L1/R1
/// in the theme picker, the preview following; the panes and sidebar take
/// it; the icon picker still shows each variant as it is.
#[test]
#[ignore]
fn folder_color_screens() {
    use crate::app::{Cmd, Overlay};
    let _only = GLOBALS.write().unwrap_or_else(|e| e.into_inner());
    if !std::path::Path::new("/usr/share/icons/Papirus/64x64/places/folder-green.svg").exists() {
        eprintln!("no Papirus here: skipped");
        return;
    }
    let dir = std::env::var_os("POLKA_TEST_DIR").map(PathBuf::from).expect("POLKA_TEST_DIR");
    let mut h = harness(dir);
    h.state_mut().run(Cmd::IconThemes);
    let at = match &h.state().overlay {
        Some(Overlay::Themes(t)) => t.items.iter().position(|(id, _)| id.as_deref() == Some("Papirus-Dark")).expect("no Papirus-Dark"),
        _ => panic!("no theme picker"),
    };
    if let Some(Overlay::Themes(t)) = h.state_mut().overlay.as_mut() {
        t.cursor = at;
    }
    settle(&mut h);
    let colors = match &h.state().overlay {
        Some(Overlay::Themes(t)) => t.colors.clone(),
        _ => unreachable!(),
    };
    let green = colors.iter().position(|c| c == "green").expect("no green") + 1;
    // The pad: → into the colours, along to green; ○ back to the themes
    // with the colour kept.
    press(&mut h, &[Action::Right]);
    for _ in 0..green {
        press(&mut h, &[Action::Right]);
    }
    let picked = |h: &Harness<'static, App>| match &h.state().overlay {
        Some(Overlay::Themes(t)) => (t.color.clone(), t.in_colors, t.cursor),
        _ => panic!("picker closed"),
    };
    assert_eq!(picked(&h), (Some("green".into()), true, at));
    settle(&mut h);
    shot(&mut h, "fc0b-pad-in-colours");
    press(&mut h, &[Action::Back]);
    assert_eq!(picked(&h), (Some("green".into()), false, at));
    settle(&mut h);
    shot(&mut h, "fc0-theme-green");
    // Only a preview so far.
    assert_eq!(h.state().cfg.folder_color, None);
    assert!(h.state().overlay.is_some());
    // Cancel leaves everything as it was.
    {
        use egui_kittest::kittest::Queryable;
        h.get_by_role_and_label(egui::accesskit::Role::Button, crate::i18n::tr("Cancel")).click();
    }
    settle(&mut h);
    assert!(h.state().overlay.is_none());
    assert_eq!(h.state().cfg.folder_color, None);
    assert!(!h.state_mut().icons.named(&["folder"], 64).unwrap().contains("green"));
    // Again, and Apply (the mouse's way).
    h.state_mut().run(Cmd::IconThemes);
    if let Some(Overlay::Themes(t)) = h.state_mut().overlay.as_mut() {
        t.cursor = at;
    }
    if let Some(Overlay::Themes(t)) = h.state_mut().overlay.as_mut() {
        t.color = Some("green".into());
    }
    settle(&mut h);
    {
        use egui_kittest::kittest::Queryable;
        h.get_by_role_and_label(egui::accesskit::Role::Button, crate::i18n::tr("OK")).click();
    }
    settle(&mut h);
    assert!(h.state().overlay.is_none());
    assert_eq!(h.state().cfg.folder_color.as_deref(), Some("green"));
    let u = h.state_mut().icons.named(&["folder"], 64).unwrap();
    assert!(u.contains("folder-green"), "{u}");
    let u = h.state_mut().icons.named(&["user-home"], 64).unwrap();
    assert!(u.contains("user-green-home"), "{u}");
    // Not in the icon picker: there "folder" is the theme's own.
    let u = h.state_mut().icons.named_plain(&["folder"], 64).unwrap();
    assert!(!u.contains("green"), "{u}");
    settle(&mut h);
    shot(&mut h, "fc1-applied");
    // Back to the theme's own.
    h.state_mut().run(Cmd::SetIconLook(Some("Papirus-Dark".into()), None));
    assert!(!h.state_mut().icons.named(&["folder"], 64).unwrap().contains("green"));
    // Green kept over to a theme without colours: its own folders (not
    // some other theme's folder-green outline), and no colour kept.
    h.state_mut().run(Cmd::SetIconLook(Some("Papirus-Dark".into()), Some("green".into())));
    if std::path::Path::new("/usr/share/icons/Adwaita/index.theme").exists() {
        assert!(h.state_mut().icons.folder_colors("Adwaita").is_empty());
        h.state_mut().run(Cmd::SetIconLook(Some("Adwaita".into()), Some("green".into())));
        assert_eq!(h.state().cfg.folder_color, None);
        let own = h.state_mut().icons.named_in("Adwaita", &["folder"], 64);
        assert_eq!(h.state_mut().icons.named(&["folder"], 64), own);
        // Even with the colour still in the settings (an older Polka's).
        h.state_mut().icons.folder_color = Some("green".into());
        assert_eq!(h.state_mut().icons.named(&["folder"], 64), own);
        h.state_mut().icons.folder_color = None;
    }
    h.state_mut().run(Cmd::SetIconTheme(None));
}

/// Polka's own colour schemes: stepping through them in the settings, a
/// few shot whole, the folder for one's own (with an example) and one
/// read from there.
#[test]
#[ignore]
fn scheme_screens() {
    use crate::app::{Cmd, row};
    let _only = GLOBALS.write().unwrap_or_else(|e| e.into_inner());
    let dir = std::env::var_os("POLKA_TEST_DIR").map(PathBuf::from).expect("POLKA_TEST_DIR");
    let mut h = harness(dir.clone());
    let own = crate::schemes::dir().unwrap();
    assert!(own.starts_with(std::env::temp_dir()), "not the test's config: {own:?}");
    let _ = std::fs::remove_dir_all(&own);
    // The folder: made, with an example that isn't picked up as it is.
    h.state_mut().run(Cmd::SchemesFolder);
    settle(&mut h);
    assert!(own.join("example.json.off").exists());
    assert_eq!(h.state().pane().loc, crate::vfs::Location::Local(own.clone()));
    std::fs::write(own.join("mine.json"), r##"{"name": "Mine", "background": "#202830", "surface": "#34404c", "text": "#e0f0ff", "accent": "#ff9040"}"##).unwrap();
    h.state_mut().run(Cmd::CloseTab);
    // Opening the settings reads them again.
    h.state_mut().run(Cmd::Settings);
    let ids: Vec<String> = h.state().schemes.iter().map(|s| s.id.clone()).collect();
    assert!(ids.contains(&"file:mine".to_string()) && !ids.iter().any(|i| i.contains("example")), "{ids:?}");
    if let Some(crate::app::Overlay::Settings(st)) = h.state_mut().overlay.as_mut() {
        st.go_to_row(row::SCHEME);
    }
    press(&mut h, &[Action::Right]);
    assert_eq!(h.state().cfg.scheme.as_deref(), Some("nord"));
    settle(&mut h);
    let panel = |h: &Harness<'static, App>| h.state().ctx.global_style().visuals.panel_fill;
    assert_eq!(panel(&h), egui::Color32::from_rgb(0x2e, 0x34, 0x40));
    shot(&mut h, "sc0-settings-nord");
    close_settings(&mut h);
    for id in ["gruvbox-light", "new-year", "halloween", "easter", "file:mine"] {
        h.state_mut().cfg.scheme = Some(id.into());
        h.state_mut().apply_appearance();
        settle(&mut h);
        let s = h.state().schemes.iter().find(|s| s.id == id).unwrap().clone();
        assert_eq!(panel(&h), s.background, "{id}");
        assert_eq!(h.state().ctx.global_style().visuals.dark_mode, s.dark, "{id}");
        // The highlight is the scheme's unless one was picked.
        assert_eq!(h.state().ctx.global_style().visuals.selection.bg_fill, s.accent, "{id}");
        shot(&mut h, &format!("sc1-{}", id.replace("file:", "own-")));
    }
    // Back to the standard look.
    h.state_mut().cfg.scheme = None;
    h.state_mut().apply_appearance();
    settle(&mut h);
    assert_eq!(panel(&h), egui::Visuals::dark().panel_fill);
}

/// Tags: given to two items at once (one new, typed in), a column of their
/// own in the list, dots in the grid, taken off again; looked for with
/// #tag in a search and in the quick filter.
#[test]
#[ignore]
fn tags_screens() {
    use crate::app::{Cmd, Overlay};
    use crate::vfs::Location;
    let _only = GLOBALS.write().unwrap_or_else(|e| e.into_inner());
    let dir = std::fs::canonicalize(std::env::var_os("POLKA_TEST_DIR").expect("POLKA_TEST_DIR")).unwrap().join("tagged");
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("Projects/deep")).unwrap();
    for n in ["report.txt", "notes.txt", "photo.png", "Projects/deep/plan.txt"] {
        std::fs::write(dir.join(n), n).unwrap();
    }
    let mut h = harness(dir.clone());
    settle(&mut h);
    let mut cfg = h.state().cfg.clone();
    cfg.dual = false;
    cfg.view = crate::config::ViewMode::List;
    h.state_mut().cfg = cfg.clone();
    // report.txt and Projects: a new tag for both.
    {
        let p = h.state_mut().pane_mut();
        p.selected.insert("report.txt".into());
        p.selected.insert("Projects".into());
    }
    h.state_mut().run(Cmd::TagsAsk);
    assert!(matches!(h.state().overlay, Some(Overlay::Tags(_))));
    press(&mut h, &[Action::Actions]);
    osk_type(&mut h, "work, 2026");
    h.state_mut().osk_submit();
    let tags_of = |n: &str| crate::tags::read(&dir.join(n), true).0;
    assert_eq!(tags_of("report.txt"), ["work", "2026"]);
    assert_eq!(tags_of("Projects"), ["work", "2026"]);
    assert!(tags_of("notes.txt").is_empty());
    match &h.state().overlay {
        Some(Overlay::Tags(ed)) => {
            assert!(ed.tags.contains(&"work".to_string()) && ed.tags.contains(&"2026".to_string()));
            let i = ed.tags.iter().position(|t| t == "work").unwrap();
            assert_eq!(ed.count[i], 2);
        }
        _ => panic!("the tags didn't come back"),
    }
    settle(&mut h);
    shot(&mut h, "tg0-editor");
    // "2026" off both (✕ on it).
    let at = match &h.state().overlay {
        Some(Overlay::Tags(ed)) => ed.tags.iter().position(|t| t == "2026").unwrap(),
        _ => unreachable!(),
    };
    if let Some(Overlay::Tags(ed)) = h.state_mut().overlay.as_mut() {
        ed.cursor = at;
    }
    press(&mut h, &[Action::Accept]);
    assert_eq!(tags_of("report.txt"), ["work"]);
    press(&mut h, &[Action::Back]);
    assert!(h.state().overlay.is_none());
    // photo.png gets one too, from the editor's list.
    h.state_mut().pane_mut().selected.clear();
    let i = h.state().pane().entries.iter().position(|e| e.name == "photo.png").unwrap();
    h.state_mut().pane_mut().cursor = i;
    h.state_mut().run(Cmd::TagsAsk);
    let at = match &h.state().overlay {
        Some(Overlay::Tags(ed)) => ed.tags.iter().position(|t| t == "2026").expect("known tags offered"),
        _ => unreachable!(),
    };
    if let Some(Overlay::Tags(ed)) = h.state_mut().overlay.as_mut() {
        ed.cursor = at;
    }
    press(&mut h, &[Action::Accept, Action::Back]);
    assert_eq!(tags_of("photo.png"), ["2026"]);
    // The list: a column of tags.
    settle(&mut h);
    let e = h.state().pane().entries.iter().find(|e| e.name == "report.txt").unwrap().clone();
    assert_eq!(e.tags, ["work"]);
    shot(&mut h, "tg1-list-column");
    h.state_mut().cfg.view = crate::config::ViewMode::Grid;
    settle(&mut h);
    shot(&mut h, "tg2-grid-dots");
    h.state_mut().cfg.view = crate::config::ViewMode::List;
    // The quick filter: #work.
    h.state_mut().pane_mut().set_filter(Some("#work".into()));
    let names: Vec<String> = h.state().pane().entries.iter().map(|e| e.name.clone()).collect();
    assert_eq!(names, ["Projects", "report.txt"]);
    h.state_mut().pane_mut().set_filter(None);
    // A search from the editor's 🔍 (□): everything tagged so, deep down too.
    crate::tags::write(&dir.join("Projects/deep/plan.txt"), &["work".into()]).unwrap();
    let i = h.state().pane().entries.iter().position(|e| e.name == "notes.txt").unwrap();
    h.state_mut().pane_mut().cursor = i;
    h.state_mut().run(Cmd::TagsAsk);
    let at = match &h.state().overlay {
        Some(Overlay::Tags(ed)) => ed.tags.iter().position(|t| t == "work").unwrap(),
        _ => unreachable!(),
    };
    if let Some(Overlay::Tags(ed)) = h.state_mut().overlay.as_mut() {
        ed.cursor = at;
    }
    press(&mut h, &[Action::Select]);
    assert!(h.state().overlay.is_none());
    assert!(matches!(&h.state().pane().loc, Location::Search { query, .. } if query == "#work"));
    for _ in 0..40 {
        settle(&mut h);
        if h.state().pane().loading.is_none() {
            break;
        }
    }
    let mut found: Vec<String> = h.state().pane().entries.iter().map(|e| e.name.clone()).collect();
    found.sort();
    assert_eq!(found, ["Projects", "Projects/deep/plan.txt", "report.txt"]);
    shot(&mut h, "tg3-search");
}

/// Network places: one added through the dialog (on the pad), in the
/// sidebar's Network section not connected, then connected with a stand-in
/// sshfs that first wants a password (asked for, then given on its input),
/// and opened; a kind with no tool says what to install.
#[test]
#[ignore]
fn net_screens() {
    use crate::app::{Cmd, Overlay};
    use crate::net_ui::NRow;
    let _only = GLOBALS.write().unwrap_or_else(|e| e.into_inner());
    let dir = std::fs::canonicalize(std::env::var_os("POLKA_TEST_DIR").expect("POLKA_TEST_DIR")).unwrap();
    // A stand-in sshfs: notes its arguments and input; refuses until it
    // gets a password.
    let bin = dir.join("fake-net-bin");
    let log = dir.join("fake-sshfs.log");
    let _ = std::fs::remove_dir_all(&bin);
    let _ = std::fs::remove_file(&log);
    std::fs::create_dir_all(&bin).unwrap();
    let script = format!(
        "#!/bin/sh\necho \"args: $*\" >> {log}\ncase \"$*\" in *password_stdin*) read pw; echo \"pw: $pw\" >> {log}; exit 0;; esac\necho 'user@box: Permission denied (publickey,password).' >&2\nexit 1\n",
        log = log.display()
    );
    std::fs::write(bin.join("sshfs"), script).unwrap();
    std::fs::set_permissions(bin.join("sshfs"), std::os::unix::fs::PermissionsExt::from_mode(0o755)).unwrap();
    let path = std::env::var("PATH").unwrap_or_default();
    unsafe {
        std::env::set_var("PATH", format!("{}:{path}", bin.display()));
        std::env::set_var("POLKA_NET_TOOLS", "sshfs");
    }
    let mut h = harness(dir.clone());
    settle(&mut h);
    h.state_mut().cfg.connections.clear();
    // The dialog: SFTP, the server, the user.
    h.state_mut().run(Cmd::NetAdd);
    fn dlg<'a>(h: &'a mut Harness<'static, App>) -> &'a mut crate::net_ui::NetDlg {
        match h.state_mut().overlay.as_mut() {
            Some(Overlay::Net(d)) => d,
            _ => panic!("no dialog"),
        }
    }
    assert_eq!(dlg(&mut h).row, NRow::Kind);
    press(&mut h, &[Action::Right, Action::Right]);
    assert_eq!(dlg(&mut h).conn.kind, crate::net::Kind::Sftp);
    // The server: ✕ on its row, typed in.
    press(&mut h, &[Action::Down, Action::Down]);
    assert_eq!(dlg(&mut h).row, NRow::Address);
    press(&mut h, &[Action::Accept]);
    osk_type(&mut h, "box.local");
    h.state_mut().osk_submit();
    press(&mut h, &[Action::Down]);
    press(&mut h, &[Action::Accept]);
    osk_type(&mut h, "/srv/files");
    h.state_mut().osk_submit();
    press(&mut h, &[Action::Down]);
    press(&mut h, &[Action::Accept]);
    osk_type(&mut h, "me");
    h.state_mut().osk_submit();
    let d = dlg(&mut h);
    assert_eq!((d.conn.address.as_str(), d.conn.path.as_str(), d.conn.user.as_str()), ("box.local", "/srv/files", "me"));
    assert_eq!(d.conn.tool(), Some(crate::net::Tool::Sshfs));
    settle(&mut h);
    shot(&mut h, "nt0-dialog");
    // Save only (on the buttons' row: Save).
    let d = dlg(&mut h);
    d.row = NRow::Buttons;
    d.button = 1;
    press(&mut h, &[Action::Accept]);
    assert!(h.state().overlay.is_none());
    let c = h.state().cfg.connections[0].clone();
    assert_eq!(c.name, "srv/files (box.local)");
    let side = h.state().side_items.iter().position(|s| s.net.as_ref().is_some_and(|n| n.0 == c.id)).expect("not in the sidebar");
    assert_eq!(h.state().side_items[side].section, "Network");
    assert!(h.state().side_items[side].offline());
    settle(&mut h);
    shot(&mut h, "nt1-sidebar-offline");
    // Open it: keys first (no password), refused; the password asked.
    h.state_mut().side_cursor = side;
    h.state_mut().focus = crate::app::Focus::Sidebar;
    press(&mut h, &[Action::Accept]);
    for _ in 0..30 {
        settle(&mut h);
        if matches!(h.state().overlay, Some(Overlay::Osk(_))) {
            break;
        }
    }
    assert!(matches!(&h.state().overlay, Some(Overlay::Osk(k)) if k.secret), "no password asked");
    osk_type(&mut h, "s3cret");
    h.state_mut().osk_submit();
    for _ in 0..30 {
        settle(&mut h);
        if h.state().net_busy.is_empty() {
            break;
        }
    }
    let said = std::fs::read_to_string(&log).unwrap();
    let lines: Vec<&str> = said.lines().collect();
    assert!(lines[0].contains("me@box.local:/srv/files") && lines[0].contains("BatchMode=yes"), "{said}");
    assert!(lines[1].contains("password_stdin") && lines[2] == "pw: s3cret", "{said}");
    // (Not really mounted: the stand-in mounts nothing, but Polka went there.)
    assert_eq!(h.state().pane().loc, crate::vfs::Location::Local(c.mount_dir()));
    assert_eq!(h.state().net_pw.get(&c.id).map(String::as_str), Some("s3cret"));
    // Its menu.
    let it = h.state().side_items[side].clone();
    h.state_mut().side_menu(it);
    let labels: Vec<String> = match &h.state().overlay {
        Some(Overlay::Menu(m)) => m.items.iter().map(|i| i.label.clone()).collect(),
        _ => Vec::new(),
    };
    for l in [crate::i18n::tr("Connect"), crate::i18n::tr("Edit connection…"), crate::i18n::tr("Remove connection…")] {
        assert!(labels.iter().any(|x| x == l), "{labels:?}");
    }
    h.state_mut().overlay = None;
    // WebDAV with no tool here: what to install.
    h.state_mut().run(Cmd::NetAdd);
    dlg(&mut h).conn.kind = crate::net::Kind::WebDav;
    settle(&mut h);
    assert_eq!(dlg(&mut h).conn.tool(), None);
    shot(&mut h, "nt2-no-tool");
    h.state_mut().overlay = None;
    // Removed.
    h.state_mut().run(Cmd::NetRemoveNow(c.id.clone()));
    assert!(h.state().cfg.connections.is_empty());
    assert!(!h.state().side_items.iter().any(|s| s.net.is_some()));
    unsafe {
        std::env::set_var("PATH", path);
        std::env::remove_var("POLKA_NET_TOOLS");
    }
}

/// Polish, Kazakh, Uzbek and Hindi: the interface, the settings and the
/// keyboard in each (Hindi needs its own font and shaping).
#[test]
#[ignore]
fn language_screens() {
    use crate::app::{Cmd, Osk, OskPurpose, Overlay};
    let _only = GLOBALS.write().unwrap_or_else(|e| e.into_inner());
    let dir = std::env::var_os("POLKA_TEST_DIR").map(PathBuf::from).expect("POLKA_TEST_DIR");
    let mut h = harness(dir);
    for (code, layout) in [("pl", "PL"), ("kk", "KZ"), ("uz", "UZ"), ("hi", "HI")] {
        h.state_mut().cfg.language = Some(code.into());
        crate::i18n::set(Some(code));
        assert_eq!(crate::i18n::current(), code);
        assert_ne!(crate::i18n::tr("Settings"), "Settings", "{code}");
        h.state_mut().refresh_sidebar();
        settle(&mut h);
        shot(&mut h, &format!("lang-{code}-0-main"));
        h.state_mut().run(Cmd::Settings);
        settle(&mut h);
        shot(&mut h, &format!("lang-{code}-1-settings"));
        if code == "pl" {
            // Language and input, down to the keyboard layouts (two lines
            // of them now).
            press(&mut h, &[Action::NextTab, Action::NextTab, Action::Accept, Action::Down]);
            assert!(matches!(&h.state().overlay, Some(Overlay::Settings(st)) if st.row == crate::app::row::LAYOUTS));
            settle(&mut h);
            shot(&mut h, "lang-pl-1b-layouts");
        }
        h.state_mut().overlay = None;
        let mut k = Osk::new(crate::i18n::tr("New folder"), "", OskPurpose::GoTo);
        k.layout = crate::keyboard::CODES.iter().position(|c| *c == layout).unwrap();
        h.state_mut().overlay = Some(Overlay::Osk(k));
        settle(&mut h);
        shot(&mut h, &format!("lang-{code}-2-keyboard"));
        h.state_mut().overlay = None;
    }
    crate::i18n::set(Some("en"));
    h.state_mut().cfg.language = None;
}

/// Converting a mixed bunch: pictures (iPhone's HEIC too), sound, a video
/// and archives (a multi-volume set as one; one with a password left out,
/// text left out), each kind to a format of its own; then the same
/// pictures without ImageMagick (the library and libheif's tools).
#[test]
#[ignore]
fn convert_screens() {
    use crate::app::{Cmd, Overlay};
    use crate::convert::{Group, Target};
    let _only = GLOBALS.write().unwrap_or_else(|e| e.into_inner());
    let dir = std::fs::canonicalize(std::env::var_os("POLKA_TEST_DIR").expect("POLKA_TEST_DIR")).unwrap().join("convert");
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("box")).unwrap();
    let run = |c: &mut std::process::Command| assert!(c.current_dir(&dir).stdout(std::process::Stdio::null()).stderr(std::process::Stdio::null()).status().unwrap().success(), "{c:?}");
    let ff = |args: &[&str]| run(std::process::Command::new("ffmpeg").args(["-v", "quiet", "-y"]).args(args));
    // A gradient, so the pictures aren't empty.
    let img = image::RgbImage::from_fn(64, 48, |x, y| image::Rgb([(x * 4) as u8, (y * 5) as u8, 128]));
    img.save(dir.join("a.png")).unwrap();
    img.save(dir.join("b.jpg")).unwrap();
    ff(&["-i", "a.png", "-c:v", "libwebp", "c.webp"]);
    run(std::process::Command::new("heif-enc").args(["-q", "80", "a.png", "-o", "IMG_0001.HEIC"]));
    ff(&["-f", "lavfi", "-i", "sine=frequency=440:duration=1", "tone.wav"]);
    ff(&["-f", "lavfi", "-i", "testsrc=duration=1:size=160x120:rate=10", "-f", "lavfi", "-i", "sine=duration=1", "-shortest", "-c:v", "libx264", "-c:a", "aac", "clip.mov"]);
    std::fs::write(dir.join("box/inside.txt"), "packed").unwrap();
    run(std::process::Command::new("7z").args(["a", "-tzip", "plain.zip", "box"]));
    // Random, so it doesn't shrink below one volume.
    let noise: Vec<u8> = (0..60_000u32).map(|i| (i.wrapping_mul(2654435761) >> 13) as u8).collect();
    std::fs::write(dir.join("box/noise.bin"), &noise).unwrap();
    run(std::process::Command::new("7z").args(["a", "-v20k", "-mx0", "parts.7z", "box"]));
    run(std::process::Command::new("7z").args(["a", "-tzip", "-psecret", "locked.zip", "box/inside.txt"]));
    std::fs::remove_dir_all(dir.join("box")).unwrap();
    std::fs::write(dir.join("notes.txt"), "text").unwrap();
    let mut h = harness(dir.clone());
    settle(&mut h);
    let mut cfg = h.state().cfg.clone();
    cfg.dual = false;
    cfg.view = crate::config::ViewMode::List;
    h.state_mut().cfg = cfg;
    h.state_mut().run(Cmd::SelectAll);
    h.state_mut().run(Cmd::ConvertAsk);
    settle(&mut h);
    let groups = |h: &Harness<'static, App>| match &h.state().overlay {
        Some(Overlay::Convert(d)) => d.groups.iter().map(|g| (g.group, g.items.len())).collect::<Vec<_>>(),
        _ => panic!("no dialog"),
    };
    assert_eq!(groups(&h), [(Group::Image, 4), (Group::Audio, 1), (Group::Video, 1), (Group::Archive, 2)]);
    match &h.state().overlay {
        Some(Overlay::Convert(d)) => {
            // Left out, at the end: the locked archive and the text.
            let mut out: Vec<String> = d.refused.iter().map(|(p, _)| p.file_name().unwrap().to_string_lossy().into_owned()).collect();
            out.sort();
            assert_eq!(out, ["locked.zip", "notes.txt"], "{:?}", d.refused);
        }
        _ => unreachable!(),
    }
    // Pictures → PNG (a.png stays), sound → Opus, the video's sound →
    // MP3, archives → 7z.
    let pick = |h: &mut Harness<'static, App>, g: Group, t: Target| {
        if let Some(Overlay::Convert(d)) = h.state_mut().overlay.as_mut() {
            let r = d.groups.iter_mut().find(|r| r.group == g).unwrap();
            r.pick = r.targets.iter().position(|x| *x == t).unwrap();
        }
    };
    pick(&mut h, Group::Image, Target::Png);
    pick(&mut h, Group::Audio, Target::Opus);
    pick(&mut h, Group::Video, Target::Mp3);
    // Archives: the archive dialog's own rows, the format first (the pad).
    if let Some(Overlay::Convert(d)) = h.state_mut().overlay.as_mut() {
        d.row = crate::convert_ui::CRow::Format;
    }
    for _ in 0..5 {
        let f = match &h.state().overlay {
            Some(Overlay::Convert(d)) => d.arch.format,
            _ => unreachable!(),
        };
        if f == crate::ops::ArchiveFormat::SevenZ {
            break;
        }
        press(&mut h, &[Action::Right]);
    }
    match &h.state().overlay {
        Some(Overlay::Convert(d)) => {
            assert_eq!(d.arch.format, crate::ops::ArchiveFormat::SevenZ);
            assert_eq!(d.groups.iter().find(|g| g.group == Group::Archive).unwrap().target(), Target::Archive(crate::ops::ArchiveFormat::SevenZ));
            assert!(d.rows().contains(&crate::convert_ui::CRow::Method) && d.rows().contains(&crate::convert_ui::CRow::Password));
        }
        _ => unreachable!(),
    }
    settle(&mut h);
    shot(&mut h, "cv0-dialog");
    if let Some(Overlay::Convert(d)) = h.state_mut().overlay.as_mut() {
        d.row = crate::convert_ui::CRow::Trash;
    }
    // Down with the pad: the list scrolls to what's left out, at the end.
    press(&mut h, &[Action::Up, Action::Down]);
    settle(&mut h);
    shot(&mut h, "cv0b-dialog-end");
    press(&mut h, &[Action::Menu]);
    assert!(h.state().overlay.is_none());
    wait_jobs(&mut h);
    for (name, w) in [("b.png", 64), ("c.png", 64), ("IMG_0001.png", 64)] {
        let i = image::open(dir.join(name)).unwrap_or_else(|e| panic!("{name}: {e}"));
        assert_eq!((i.width(), i.height()), (w, 48), "{name}");
    }
    assert!(!dir.join("a (2).png").exists(), "a.png was converted to itself");
    let probe = |f: &str| {
        let out = std::process::Command::new("ffprobe").args(["-v", "error", "-show_entries", "stream=codec_name", "-of", "csv=p=0"]).arg(dir.join(f)).output().unwrap();
        String::from_utf8_lossy(&out.stdout).trim().to_string()
    };
    assert_eq!(probe("tone.opus"), "opus");
    assert_eq!(probe("clip.mp3"), "mp3");
    let list = |f: &str| {
        let out = std::process::Command::new("7z").args(["l", "-ba"]).arg(dir.join(f)).output().unwrap();
        String::from_utf8_lossy(&out.stdout).to_string()
    };
    assert!(list("plain.7z").contains("inside.txt"));
    let whole = list("parts.7z");
    assert!(whole.contains("noise.bin") && whole.contains("inside.txt"), "{whole}");
    assert!(!dir.join("locked.7z").exists());
    settle(&mut h);
    shot(&mut h, "cv1-done");
    // A zip again as a zip, with a password (typed on the keyboard).
    h.state_mut().pane_mut().selected.clear();
    let i = h.state().pane().entries.iter().position(|e| e.name == "plain.zip").unwrap();
    h.state_mut().pane_mut().cursor = i;
    h.state_mut().run(Cmd::ConvertAsk);
    settle(&mut h);
    if let Some(Overlay::Convert(d)) = h.state_mut().overlay.as_mut() {
        d.arch.format = crate::ops::ArchiveFormat::Zip;
        d.row = crate::convert_ui::CRow::Password;
    }
    press(&mut h, &[Action::Accept]);
    osk_type(&mut h, "pw");
    h.state_mut().osk_submit();
    match &h.state().overlay {
        Some(Overlay::Convert(d)) => assert_eq!(d.arch.password.as_deref(), Some("pw")),
        _ => panic!("the dialog didn't come back"),
    }
    press(&mut h, &[Action::Menu]);
    wait_jobs(&mut h);
    let test = |pw: &str| std::process::Command::new("7z").args(["t", &format!("-p{pw}")]).arg(dir.join("plain (2).zip")).stdout(std::process::Stdio::null()).stderr(std::process::Stdio::null()).status().unwrap().success();
    assert!(test("pw") && !test("wrong"), "not packed with the password");
    // The video to MP4 (H.264), the quality small, the original to the trash.
    h.state_mut().pane_mut().selected.clear();
    let i = h.state().pane().entries.iter().position(|e| e.name == "clip.mov").unwrap();
    h.state_mut().pane_mut().cursor = i;
    h.state_mut().run(Cmd::ConvertAsk);
    settle(&mut h);
    pick(&mut h, Group::Video, Target::Mp4);
    if let Some(Overlay::Convert(d)) = h.state_mut().overlay.as_mut() {
        d.groups[0].quality = crate::convert::Quality::Small;
        d.trash = true;
    }
    press(&mut h, &[Action::Menu]);
    wait_jobs(&mut h);
    assert_eq!(probe("clip.mp4").lines().next(), Some("h264"));
    assert!(!dir.join("clip.mov").exists(), "the original stayed");
    // No ImageMagick: the library writes JPEG, libheif reads HEIC.
    unsafe { std::env::set_var("POLKA_CONVERT_TOOLS", "heif-dec,heif-enc,ffmpeg,ffprobe") };
    let heic = image::open(dir.join("IMG_0001.png")).unwrap();
    let again = crate::convert::decode(&dir.join("IMG_0001.HEIC")).unwrap();
    assert_eq!((again.width(), again.height()), (heic.width(), heic.height()));
    h.state_mut().pane_mut().selected.clear();
    let i = h.state().pane().entries.iter().position(|e| e.name == "IMG_0001.HEIC").unwrap();
    h.state_mut().pane_mut().cursor = i;
    h.state_mut().run(Cmd::ConvertAsk);
    settle(&mut h);
    pick(&mut h, Group::Image, Target::Jpg);
    press(&mut h, &[Action::Menu]);
    wait_jobs(&mut h);
    let j = image::open(dir.join("IMG_0001.jpg")).unwrap();
    assert_eq!((j.width(), j.height()), (64, 48));
    unsafe { std::env::remove_var("POLKA_CONVERT_TOOLS") };
}

/// Phones on USB (a stand-in sysfs like the real Redmi's, stand-in
/// tools): the Phones section, an Android phone mounted and opened, an
/// iPhone that waits for "Trust", one that's only charging.
#[test]
#[ignore]
fn phone_screens() {
    use crate::app::Focus;
    let _only = GLOBALS.write().unwrap_or_else(|e| e.into_inner());
    let dir = std::fs::canonicalize(std::env::var_os("POLKA_TEST_DIR").expect("POLKA_TEST_DIR")).unwrap();
    let usb = dir.join("fake-usb");
    let bin = dir.join("fake-phone-bin");
    let log = dir.join("fake-phone.log");
    for d in [&usb, &bin] {
        let _ = std::fs::remove_dir_all(d);
        std::fs::create_dir_all(d).unwrap();
    }
    let _ = std::fs::remove_file(&log);
    let dev = |name: &str, files: &[(&str, &str)]| {
        let d = usb.join(name);
        std::fs::create_dir_all(&d).unwrap();
        for (f, v) in files {
            std::fs::write(d.join(f), format!("{v}\n")).unwrap();
        }
    };
    dev("3-10", &[("idVendor", "2717"), ("product", "Redmi Note 14 Pro+ 5G"), ("manufacturer", "Xiaomi"), ("serial", "9f3bcb68"), ("busnum", "3"), ("devnum", "13")]);
    dev("3-10:1.0", &[("bInterfaceClass", "06"), ("bInterfaceSubClass", "01"), ("bInterfaceProtocol", "01"), ("interface", "MTP")]);
    dev("3-11", &[("idVendor", "05ac"), ("product", "iPhone"), ("serial", "00008030001A35E83E8A802E"), ("busnum", "3"), ("devnum", "14")]);
    dev("3-12", &[("idVendor", "18d1"), ("product", "Pixel 7"), ("serial", "ABC"), ("busnum", "3"), ("devnum", "15")]);
    dev("3-12:1.0", &[("bInterfaceClass", "ff"), ("bInterfaceSubClass", "42"), ("bInterfaceProtocol", "01")]);
    let tool = |name: &str, body: &str| {
        let p = bin.join(name);
        std::fs::write(&p, format!("#!/bin/sh\necho \"{name} $*\" >> {}\n{body}\n", log.display())).unwrap();
        std::fs::set_permissions(&p, std::os::unix::fs::PermissionsExt::from_mode(0o755)).unwrap();
    };
    tool("aft-mtp-mount", "exit 0");
    tool("ifuse", "exit 0");
    tool("idevice_id", "echo 00008030-001A35E83E8A802E");
    tool("idevicepair", "echo 'ERROR: Please accept the trust dialog on the screen of device 00008030-001A35E83E8A802E, then attempt to pair again.' >&2; exit 1");
    let path = std::env::var("PATH").unwrap_or_default();
    unsafe {
        std::env::set_var("POLKA_SYSFS_USB", &usb);
        std::env::set_var("PATH", format!("{}:{path}", bin.display()));
        std::env::set_var("POLKA_PHONE_TOOLS", "aft-mtp-mount,ifuse");
    }
    let mut h = harness(dir.clone());
    settle(&mut h);
    h.state_mut().refresh_sidebar();
    let phones: Vec<(String, bool)> = h.state().side_items.iter().filter(|s| s.section == "Phones").map(|s| (s.label.clone(), s.offline())).collect();
    assert_eq!(phones, [("Redmi Note 14 Pro+ 5G".to_string(), true), ("iPhone".to_string(), true), ("Pixel 7".to_string(), true)]);
    settle(&mut h);
    shot(&mut h, "ph0-sidebar");
    let open = |h: &mut Harness<'static, App>, label: &str| {
        let i = h.state().side_items.iter().position(|s| s.label == label).unwrap();
        h.state_mut().side_cursor = i;
        h.state_mut().focus = Focus::Sidebar;
        press(h, &[Action::Accept]);
        for _ in 0..30 {
            settle(h);
            if h.state().net_busy.is_empty() {
                break;
            }
        }
    };
    // The Redmi: mounted by its serial, opened.
    open(&mut h, "Redmi Note 14 Pro+ 5G");
    let redmi = h.state().phones[0].clone();
    assert_eq!(h.state().pane().loc, crate::vfs::Location::Local(redmi.mount_dir()));
    let said = std::fs::read_to_string(&log).unwrap();
    assert!(said.contains(&format!("aft-mtp-mount {}", redmi.mount_dir().display())), "{said}");
    // The iPhone: not trusted yet.
    open(&mut h, "iPhone");
    let toast = h.state().toast.as_ref().map(|t| t.0.clone()).unwrap_or_default();
    assert_eq!(toast, crate::i18n::tr("Unlock the iPhone and tap Trust, then open it again"));
    assert!(std::fs::read_to_string(&log).unwrap().contains("idevicepair -u 00008030-001A35E83E8A802E pair"));
    settle(&mut h);
    shot(&mut h, "ph1-trust");
    // The Pixel: only charging.
    open(&mut h, "Pixel 7");
    let toast = h.state().toast.as_ref().map(|t| t.0.clone()).unwrap_or_default();
    assert_eq!(toast, crate::i18n::tr("On the phone, choose USB use: File transfer"));
    unsafe {
        std::env::remove_var("POLKA_SYSFS_USB");
        std::env::set_var("PATH", path);
        std::env::remove_var("POLKA_PHONE_TOOLS");
    }
}

/// Insert with a modifier, through what the window does to its events.
fn insert(h: &mut Harness<'static, App>, m: egui::Modifiers) {
    let mut ev = vec![egui::Event::Key { key: egui::Key::Insert, physical_key: None, pressed: true, repeat: false, modifiers: m }];
    h.state_mut().insert_keys(&mut ev);
    for e in ev {
        h.event(e);
    }
    h.step();
}

/// The keyboard as on other file managers: Ctrl+C / Ctrl+V (they come as
/// clipboard events), Ctrl+← → through the tabs, Ctrl+Shift+T bringing a
/// closed one back; Esc held leaving the terminal (a tap stays in it);
/// "Open with…" listing the programs for the type and launching one.
#[test]
#[ignore]
fn hotkey_screens() {
    use crate::app::{Cmd, Focus, Overlay};
    use crate::vfs::Location;
    use egui::{Event, Key, Modifiers};
    let _only = GLOBALS.write().unwrap_or_else(|e| e.into_inner());
    let dir = std::fs::canonicalize(std::env::var_os("POLKA_TEST_DIR").expect("POLKA_TEST_DIR")).unwrap().join("keys");
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("into")).unwrap();
    std::fs::write(dir.join("doc.txt"), "x").unwrap();
    image::RgbImage::new(4, 4).save(dir.join("pic.png")).unwrap();
    let mut h = harness(dir.clone());
    settle(&mut h);
    let mut cfg = h.state().cfg.clone();
    cfg.dual = false;
    h.state_mut().cfg = cfg.clone();
    let key = |h: &mut Harness<'static, App>, k: Key, m: Modifiers| {
        h.event(Event::Key { key: k, physical_key: None, pressed: true, repeat: false, modifiers: m });
        h.event(Event::Key { key: k, physical_key: None, pressed: false, repeat: false, modifiers: m });
        h.step();
    };
    // Ctrl+C on doc.txt, into the folder, Ctrl+V.
    let i = h.state().pane().entries.iter().position(|e| e.name == "doc.txt").unwrap();
    h.state_mut().pane_mut().cursor = i;
    h.event(Event::Copy);
    h.step();
    assert!(h.state().clip.is_some(), "Ctrl+C copied nothing");
    h.state_mut().pane_mut().navigate(Location::Local(dir.join("into")), None, &cfg);
    h.event(Event::Paste(String::new()));
    h.step();
    wait_jobs(&mut h);
    assert!(dir.join("into/doc.txt").exists(), "Ctrl+V pasted nothing");
    // The same with Ctrl+Insert and Shift+Insert.
    std::fs::create_dir_all(dir.join("into2")).unwrap();
    h.state_mut().clip = None;
    insert(&mut h, Modifiers::CTRL);
    assert!(h.state().clip.is_some(), "Ctrl+Insert copied nothing");
    h.state_mut().pane_mut().navigate(Location::Local(dir.join("into2")), None, &cfg);
    insert(&mut h, Modifiers::SHIFT);
    wait_jobs(&mut h);
    assert!(dir.join("into2/doc.txt").exists(), "Shift+Insert pasted nothing");
    h.state_mut().pane_mut().navigate(Location::Local(dir.join("into")), None, &cfg);
    // Tabs: two more, Ctrl+← →, closed and back.
    h.state_mut().run(Cmd::NewTab);
    h.state_mut().run(Cmd::NewTab);
    assert_eq!(h.state().tab, 2);
    key(&mut h, Key::ArrowLeft, Modifiers::COMMAND);
    assert_eq!(h.state().tab, 1);
    key(&mut h, Key::ArrowRight, Modifiers::COMMAND);
    assert_eq!(h.state().tab, 2);
    h.state_mut().pane_mut().navigate(Location::Local(dir.clone()), None, &cfg);
    key(&mut h, Key::W, Modifiers::COMMAND);
    assert_eq!(h.state().tabs.len(), 2);
    key(&mut h, Key::T, Modifiers::COMMAND | Modifiers::SHIFT);
    assert_eq!(h.state().tabs.len(), 3);
    assert_eq!(h.state().pane().loc, Location::Local(dir.clone()));
    // The terminal: a tap of Esc stays, held it leaves for the sidebar.
    h.state_mut().run(Cmd::TermOpen(Some(dir.clone())));
    settle(&mut h);
    h.state_mut().focus = Focus::Panes;
    key(&mut h, Key::Escape, Modifiers::NONE);
    for _ in 0..10 {
        h.step();
        std::thread::sleep(std::time::Duration::from_millis(60));
    }
    assert_eq!(h.state().focus, Focus::Panes, "a tap left the terminal");
    h.event(Event::Key { key: Key::Escape, physical_key: None, pressed: true, repeat: false, modifiers: Modifiers::NONE });
    // A real key held repeats: those mustn't bring the focus back.
    for _ in 0..20 {
        h.event(Event::Key { key: Key::Escape, physical_key: None, pressed: true, repeat: true, modifiers: Modifiers::NONE });
        h.step();
        std::thread::sleep(std::time::Duration::from_millis(60));
    }
    h.event(Event::Key { key: Key::Escape, physical_key: None, pressed: false, repeat: false, modifiers: Modifiers::NONE });
    h.step();
    assert_eq!(h.state().focus, Focus::Sidebar, "holding Esc didn't leave the terminal");
    h.state_mut().run(Cmd::TermClose);
    settle(&mut h);
    // Open with: a stand-in viewer for PNG, chosen, launched.
    let apps = dir.join("apps");
    std::fs::create_dir_all(&apps).unwrap();
    std::fs::write(apps.join("test.picviewer.desktop"), "[Desktop Entry]\nType=Application\nName=Test Picture Viewer\nExec=testview %f\nMimeType=image/png;image/jpeg;\n").unwrap();
    std::fs::write(apps.join("test.music.desktop"), "[Desktop Entry]\nType=Application\nName=Test Music\nExec=testmusic %f\nMimeType=audio/mpeg;\n").unwrap();
    unsafe { std::env::set_var("POLKA_APPS_DIR", &apps) };
    h.state_mut().focus = Focus::Panes;
    h.state_mut().pane_mut().selected.clear();
    let i = h.state().pane().entries.iter().position(|e| e.name == "pic.png").unwrap();
    h.state_mut().pane_mut().cursor = i;
    h.state_mut().run(Cmd::OpenExternal);
    let (names, at) = match &h.state().overlay {
        Some(Overlay::OpenWith(d)) => {
            assert_eq!(d.mime, "image/png");
            let names: Vec<String> = d.list.iter().map(|p| p.name.clone()).collect();
            let at = names.iter().position(|n| n == "Test Picture Viewer");
            (names, at)
        }
        _ => panic!("no dialog"),
    };
    let at = at.unwrap_or_else(|| panic!("{names:?}"));
    assert!(!names.iter().any(|n| n == "Test Music"), "{names:?}");
    if let Some(Overlay::OpenWith(d)) = h.state_mut().overlay.as_mut() {
        d.cursor = at;
    }
    settle(&mut h);
    shot(&mut h, "hk0-open-with");
    crate::launch::LAUNCHED.with(|l| l.borrow_mut().clear());
    press(&mut h, &[Action::Accept]);
    assert!(h.state().overlay.is_none());
    let launched = crate::launch::LAUNCHED.with(|l| l.borrow().clone());
    assert!(launched.iter().any(|l| l.contains("testview") && l.contains("pic.png")), "{launched:?}");
    // "All programs" shows the music player too.
    h.state_mut().run(Cmd::OpenExternal);
    press(&mut h, &[Action::Actions]);
    match &h.state().overlay {
        Some(Overlay::OpenWith(d)) => assert!(d.list.iter().any(|p| p.name == "Test Music")),
        _ => unreachable!(),
    }
    h.state_mut().overlay = None;
    unsafe { std::env::remove_var("POLKA_APPS_DIR") };
    h.state_mut().run(Cmd::Help);
    settle(&mut h);
    shot(&mut h, "hk1-help");
}

/// A click into a pane with nothing in it (an empty folder) makes it the
/// active side too; a right click there gives its menu.
#[test]
#[ignore]
fn empty_pane_click_screens() {
    use crate::vfs::Location;
    use egui::{Event, Modifiers, PointerButton, pos2};
    let _only = GLOBALS.write().unwrap_or_else(|e| e.into_inner());
    let dir = std::fs::canonicalize(std::env::var_os("POLKA_TEST_DIR").expect("POLKA_TEST_DIR")).unwrap().join("emptyclick");
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("nothing")).unwrap();
    std::fs::write(dir.join("a.txt"), "x").unwrap();
    let mut h = harness(dir.clone());
    settle(&mut h);
    let cfg = h.state().cfg.clone();
    h.state_mut().run(crate::app::Cmd::ToggleDual);
    h.state_mut().pane_at_mut(1).navigate(Location::Local(dir.join("nothing")), None, &cfg);
    h.state_mut().set_side(0);
    settle(&mut h);
    assert_eq!(h.state().side(), 0);
    let click = |h: &mut Harness<'static, App>, button: PointerButton| {
        let p = pos2(850.0, 400.0);
        h.event(Event::PointerMoved(p));
        h.event(Event::PointerButton { pos: p, button, pressed: true, modifiers: Modifiers::NONE });
        h.step();
        h.event(Event::PointerButton { pos: p, button, pressed: false, modifiers: Modifiers::NONE });
        h.step();
        h.step();
    };
    click(&mut h, PointerButton::Primary);
    assert_eq!(h.state().side(), 1, "the empty pane didn't take the click");
    h.state_mut().set_side(0);
    settle(&mut h);
    click(&mut h, PointerButton::Secondary);
    assert_eq!(h.state().side(), 1);
    assert!(matches!(h.state().overlay, Some(crate::app::Overlay::Menu(_))), "no menu on a right click");
    h.state_mut().overlay = None;
    h.state_mut().run(crate::app::Cmd::ToggleDual);
}

/// The touch screen: a tap opens a folder, a finger moved up scrolls, a
/// long press gives the menu, held and moved it carries a file onto a
/// folder, a swipe goes back, two fingers apart make the icons bigger.
#[test]
#[ignore]
fn touch_screens() {
    use crate::app::Overlay;
    use crate::touch::finger;
    use crate::vfs::Location;
    use egui::{Event, TouchPhase};
    let _only = GLOBALS.write().unwrap_or_else(|e| e.into_inner());
    let dir = std::fs::canonicalize(std::env::var_os("POLKA_TEST_DIR").expect("POLKA_TEST_DIR")).unwrap().join("touch");
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("Album")).unwrap();
    std::fs::create_dir_all(dir.join("Box")).unwrap();
    for i in 0..60 {
        std::fs::write(dir.join(format!("file{i:02}.txt")), "x").unwrap();
    }
    let mut h = harness(dir.clone());
    settle(&mut h);
    let mut cfg = h.state().cfg.clone();
    cfg.dual = false;
    cfg.view = crate::config::ViewMode::List;
    // (Opening on one tap; two further down.)
    cfg.touch_double = false;
    h.state_mut().cfg = cfg;
    settle(&mut h);
    // What the window system gives for a finger, through the gestures.
    let feed = |h: &mut Harness<'static, App>, evs: Vec<Event>| {
        // egui-winit makes a mouse of the first finger too.
        let mut all = Vec::new();
        for e in evs {
            if let Event::Touch { phase, pos, .. } = &e {
                let (phase, pos) = (*phase, *pos);
                all.push(e);
                match phase {
                    TouchPhase::Start => {
                        all.push(Event::PointerMoved(pos));
                        all.push(Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed: true, modifiers: egui::Modifiers::NONE });
                    }
                    TouchPhase::Move => all.push(Event::PointerMoved(pos)),
                    _ => {
                        all.push(Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed: false, modifiers: egui::Modifiers::NONE });
                        all.push(Event::PointerGone);
                    }
                }
            } else {
                all.push(e);
            }
        }
        let out = h.state_mut().touch_feed(all);
        if std::env::var_os("POLKA_TOUCH_DEBUG").is_some() {
            eprintln!("{out:?}");
        }
        for e in out {
            h.event(e);
        }
        h.step();
    };
    let idle = |h: &mut Harness<'static, App>, ms: u64| {
        let end = std::time::Instant::now() + std::time::Duration::from_millis(ms);
        while std::time::Instant::now() < end {
            let out = h.state_mut().touch_feed(Vec::new());
            for e in out {
                h.event(e);
            }
            h.step();
            std::thread::sleep(std::time::Duration::from_millis(30));
        }
    };
    let row_of = |h: &Harness<'static, App>, name: &str| {
        let p = h.state().pane();
        let i = p.entries.iter().position(|e| e.name == name).unwrap();
        p.drawn.iter().find(|d| d.0 == i).unwrap().1
    };
    // A finger moved up: the list scrolls (and glides on).
    let before = h.state().pane().scroll_y;
    let r = row_of(&h, "file05.txt");
    let (x, y) = (r.center().x, r.center().y + 200.0);
    feed(&mut h, vec![finger(1, TouchPhase::Start, x, y)]);
    for k in 1..=6 {
        std::thread::sleep(std::time::Duration::from_millis(16));
        feed(&mut h, vec![finger(1, TouchPhase::Move, x, y - k as f32 * 40.0)]);
    }
    feed(&mut h, vec![finger(1, TouchPhase::End, x, y - 240.0)]);
    // (Gliding on till it stops.)
    idle(&mut h, 1800);
    let after = h.state().pane().scroll_y;
    assert!(after > before + 200.0, "didn't scroll: {before} → {after}");
    assert!(h.state().pane().selected.is_empty() && h.state().drag.is_none(), "the drag selected or picked up");
    // A long press on a file in view: its menu.
    let (held, r) = {
        let p = h.state().pane();
        let d = p.drawn[p.drawn.len() / 2];
        (p.entries[d.0].name.clone(), d.1)
    };
    feed(&mut h, vec![finger(1, TouchPhase::Start, r.center().x, r.center().y)]);
    idle(&mut h, 650);
    shot(&mut h, "tc0-hold");
    feed(&mut h, vec![finger(1, TouchPhase::End, r.center().x, r.center().y)]);
    idle(&mut h, 100);
    assert!(matches!(h.state().overlay, Some(Overlay::Menu(_))), "no menu on a long press");
    assert_eq!(h.state().pane().current().unwrap().name, held);
    h.state_mut().overlay = None;
    // Back to the top: a tap on Album opens it.
    h.state_mut().pane_mut().scroll_y = 0.0;
    h.state_mut().pane_mut().cursor = 0;
    h.state_mut().pane_mut().scroll_to_cursor = true;
    settle(&mut h);
    // Held and moved: file00.txt carried onto Box.
    let from = row_of(&h, "file00.txt");
    let onto = row_of(&h, "Box");
    let start = egui::pos2(from.min.x + 60.0, from.center().y);
    feed(&mut h, vec![finger(1, TouchPhase::Start, start.x, start.y)]);
    idle(&mut h, 650);
    for k in 1..=5 {
        let p = start + (onto.center() - start) * (k as f32 / 5.0);
        feed(&mut h, vec![finger(1, TouchPhase::Move, p.x, p.y)]);
    }
    assert!(h.state().drag.is_some(), "nothing picked up");
    feed(&mut h, vec![finger(1, TouchPhase::End, onto.center().x, onto.center().y)]);
    idle(&mut h, 100);
    let labels: Vec<String> = match &h.state().overlay {
        Some(Overlay::Menu(m)) => m.items.iter().map(|i| i.label.clone()).collect(),
        _ => Vec::new(),
    };
    assert!(labels.iter().any(|l| l == crate::i18n::tr("Move here")), "no drop menu: {labels:?}");
    h.state_mut().overlay = None;
    h.state_mut().drag = None;
    settle(&mut h);
    let r = row_of(&h, "Album");
    feed(&mut h, vec![finger(1, TouchPhase::Start, r.center().x, r.center().y)]);
    feed(&mut h, vec![finger(1, TouchPhase::End, r.center().x + 2.0, r.center().y)]);
    idle(&mut h, 100);
    assert_eq!(h.state().pane().loc, Location::Local(dir.join("Album")), "a tap didn't open it");
    // A swipe to the right: back.
    let mid = egui::pos2(700.0, 400.0);
    feed(&mut h, vec![finger(1, TouchPhase::Start, mid.x, mid.y)]);
    feed(&mut h, vec![finger(1, TouchPhase::Move, mid.x + 80.0, mid.y + 4.0)]);
    feed(&mut h, vec![finger(1, TouchPhase::End, mid.x + 200.0, mid.y + 6.0)]);
    settle(&mut h);
    assert_eq!(h.state().pane().loc, Location::Local(dir.clone()), "a swipe didn't go back");
    // Two fingers apart: bigger icons.
    let icon = h.state().cfg.list_icon;
    feed(&mut h, vec![finger(1, TouchPhase::Start, 600.0, 400.0), finger(2, TouchPhase::Start, 700.0, 400.0)]);
    for k in 1..=4 {
        feed(&mut h, vec![finger(2, TouchPhase::Move, 700.0 + k as f32 * 30.0, 400.0)]);
    }
    feed(&mut h, vec![finger(2, TouchPhase::End, 820.0, 400.0), finger(1, TouchPhase::End, 600.0, 400.0)]);
    idle(&mut h, 100);
    assert!(h.state().cfg.list_icon > icon, "pinching didn't grow the icons");
    assert!(h.state().overlay.is_none() && h.state().pane().loc == Location::Local(dir.clone()), "the pinch tapped something");
    shot(&mut h, "tc1-pinched");

    // Opening on two taps: a tap points at an item, one on its check box
    // (big, always shown with a finger) chooses it; two taps open.
    h.state_mut().cfg.touch_double = true;
    h.state_mut().cfg.list_icon = icon;
    settle(&mut h);
    let tap = |h: &mut Harness<'static, App>, p: egui::Pos2| {
        feed(h, vec![finger(1, TouchPhase::Start, p.x, p.y)]);
        feed(h, vec![finger(1, TouchPhase::End, p.x, p.y)]);
        idle(h, 60);
    };
    let name_at = |r: egui::Rect| egui::pos2(r.min.x + 110.0, r.center().y);
    let box_at = |r: egui::Rect| egui::pos2(r.min.x + 26.0, r.center().y);
    let p = name_at(row_of(&h, "Album"));
    tap(&mut h, p);
    assert_eq!(h.state().pane().loc, Location::Local(dir.clone()), "one tap opened it");
    assert_eq!(h.state().pane().current().unwrap().name, "Album");
    assert!(h.state().pane().selected.is_empty());
    idle(&mut h, 500);
    let p = box_at(row_of(&h, "Box"));
    tap(&mut h, p);
    idle(&mut h, 500);
    let p = box_at(row_of(&h, "file00.txt"));
    tap(&mut h, p);
    let sel = |h: &Harness<'static, App>| {
        let mut v: Vec<String> = h.state().pane().selected.iter().cloned().collect();
        v.sort();
        v
    };
    assert_eq!(sel(&h), ["Box", "file00.txt"]);
    shot(&mut h, "tc2-chosen");
    idle(&mut h, 500);
    // A tap elsewhere only points.
    let p = name_at(row_of(&h, "file01.txt"));
    tap(&mut h, p);
    assert_eq!(sel(&h), ["Box", "file00.txt"]);
    assert_eq!(h.state().pane().current().unwrap().name, "file01.txt");
    idle(&mut h, 500);
    let p = box_at(row_of(&h, "file00.txt"));
    tap(&mut h, p);
    assert_eq!(sel(&h), ["Box"]);
    idle(&mut h, 500);
    // Two taps on Album: opened, and not left chosen.
    let p = name_at(row_of(&h, "Album"));
    // (Real time: a slow test machine can take longer than a finger
    // would between the taps; the window's wider for this one.)
    h.state_mut().touch.double_time = std::time::Duration::from_secs(3);
    tap(&mut h, p);
    tap(&mut h, p);
    settle(&mut h);
    h.state_mut().touch.double_time = crate::touch::DOUBLE_TIME;
    assert_eq!(h.state().pane().loc, Location::Local(dir.join("Album")), "two taps didn't open it");
    let cfg = h.state().cfg.clone();
    h.state_mut().pane_mut().go_up(&cfg);
    settle(&mut h);
    assert!(!h.state().pane().selected.contains("Album"), "the double tap chose it");
    // The grid with a finger: big boxes, the row's spare room between
    // the columns.
    h.state_mut().cfg.view = crate::config::ViewMode::Grid;
    settle(&mut h);
    shot(&mut h, "tc2-grid");
    let p = h.state().pane();
    let (a, b) = (p.drawn[0].1, p.drawn[1].1);
    let cols = p.cols as f32;
    let spare = (a.min.x + cols * (b.min.x - a.min.x)) - (a.min.x + (cols - 1.0) * (b.min.x - a.min.x) + a.width());
    assert!(spare < 12.0, "room left over on the right: {spare}");
    h.state_mut().cfg.view = crate::config::ViewMode::List;
    settle(&mut h);

    // The sidebar's edge pulled left: it folds; tapped: it unfolds.
    assert!(!h.state().cfg.sidebar_collapsed);
    let grip = h.state().touch.grips[0];
    let at = grip.center();
    feed(&mut h, vec![finger(1, TouchPhase::Start, at.x, at.y)]);
    for k in 1..=5 {
        feed(&mut h, vec![finger(1, TouchPhase::Move, at.x - k as f32 * 30.0, at.y)]);
    }
    shot(&mut h, "tc3-pulling");
    feed(&mut h, vec![finger(1, TouchPhase::End, at.x - 150.0, at.y)]);
    settle(&mut h);
    assert!(h.state().cfg.sidebar_collapsed, "pulling didn't fold the sidebar");
    let at = h.state().touch.grips[0].center();
    idle(&mut h, 500);
    tap(&mut h, at);
    settle(&mut h);
    assert!(!h.state().cfg.sidebar_collapsed, "a tap on the edge didn't unfold it");

    // No system title bar: the window's buttons on Polka's top bar.
    h.state_mut().cfg.system_titlebar = false;
    settle(&mut h);
    shot(&mut h, "tc4-titlebar");
    // Their looks in the settings, previewed; ↓ to the order, → steps it.
    h.state_mut().run(crate::app::Cmd::Settings);
    settle(&mut h);
    // (RB to Window, ✕ into it: the title bar, then the buttons' look.)
    h.state_mut().handle(crate::input::Input::Press(crate::input::Action::NextTab));
    h.state_mut().handle(crate::input::Input::Press(crate::input::Action::Accept));
    h.state_mut().handle(crate::input::Input::Press(crate::input::Action::Down));
    settle(&mut h);
    assert!(matches!(&h.state().overlay, Some(Overlay::Settings(st)) if st.row == crate::app::row::WIN_STYLE));
    h.state_mut().handle(crate::input::Input::Press(crate::input::Action::Right));
    settle(&mut h);
    assert_eq!(h.state().cfg.win_style, crate::titlebar::Style::Breeze);
    let pick = crate::titlebar::STYLES.iter().position(|s| *s == crate::titlebar::Style::Macos).unwrap();
    for _ in 1..pick {
        h.state_mut().handle(crate::input::Input::Press(crate::input::Action::Right));
    }
    h.state_mut().handle(crate::input::Input::Press(crate::input::Action::Down));
    h.state_mut().handle(crate::input::Input::Press(crate::input::Action::Accept));
    h.state_mut().handle(crate::input::Input::Press(crate::input::Action::Down));
    h.state_mut().handle(crate::input::Input::Press(crate::input::Action::Right));
    settle(&mut h);
    shot(&mut h, "tc5-win-settings");
    let c = &h.state().cfg;
    assert!(c.win_style == crate::titlebar::Style::Macos && c.win_left && c.win_order == 1, "{:?} {} {}", c.win_style, c.win_left, c.win_order);
    h.state_mut().overlay = None;
    settle(&mut h);
    shot(&mut h, "tc6-mac-left");
}

/// The status bar's figures: the disk and what the folder holds, each on
/// hover saying what it is; View → Status bar hides them one by one.
#[test]
#[ignore]
fn status_screens() {
    use crate::status::Figure;
    use egui_kittest::kittest::Queryable;
    let _only = GLOBALS.write().unwrap_or_else(|e| e.into_inner());
    let dir = std::fs::canonicalize(std::env::var_os("POLKA_TEST_DIR").expect("POLKA_TEST_DIR")).unwrap().join("status");
    let _ = std::fs::remove_dir_all(&dir);
    for d in ["Album", "Box"] {
        std::fs::create_dir_all(dir.join(d)).unwrap();
    }
    for f in ["a.jpg", "b.PNG", "c.heic", "clip.mkv", "pack.zip", "notes.txt"] {
        std::fs::write(dir.join(f), "x").unwrap();
    }
    let mut h = harness(dir.clone());
    let mut cfg = h.state().cfg.clone();
    cfg.dual = false;
    cfg.status = crate::status::Shown::default();
    h.state_mut().cfg = cfg;
    settle(&mut h);
    // (The disk is looked at off the UI thread.)
    for _ in 0..20 {
        std::thread::sleep(std::time::Duration::from_millis(50));
        h.step();
    }
    assert_eq!(h.state().status_counts.as_ref().map(|c| c.2), Some(crate::status::Counts { folders: 2, pictures: 3, videos: 1, archives: 1, ..Default::default() }));
    let tip = format!("{}: 3", crate::i18n::tr("Pictures"));
    let hovered = {
        let n = h.get_by_label("3");
        n.rect()
    };
    h.event(egui::Event::PointerMoved(hovered.center()));
    for _ in 0..30 {
        std::thread::sleep(std::time::Duration::from_millis(30));
        h.step();
    }
    shot(&mut h, "st0-status");
    assert!(h.query_by_label(&tip).is_some(), "no tooltip");
    h.state_mut().run(crate::app::Cmd::ToggleStatus(Figure::Pictures));
    settle(&mut h);
    assert!(!h.state().cfg.status.pictures);
    assert!(h.query_by_label("3").is_none(), "pictures still shown");
    drop(h);

    // A narrow window: the hints keep their room, the figures give way
    // from the last.
    let mut h = harness_with(dir.clone(), [760.0, 500.0], "");
    let mut cfg = h.state().cfg.clone();
    cfg.dual = false;
    cfg.status = crate::status::Shown::default();
    h.state_mut().cfg = cfg;
    settle(&mut h);
    for _ in 0..20 {
        std::thread::sleep(std::time::Duration::from_millis(50));
        h.step();
    }
    shot(&mut h, "st1-narrow");
    let menu = crate::i18n::tr("Menu");
    assert!(h.query_by_label(menu).is_some(), "the hints gave way");
    assert!(h.query_by_label("2").is_some(), "the folders went first");
    // (How many fit depends on the disk's figures too; the last ones, the
    // video and the archive, give way first.)
    assert!(h.query_by_label("1").is_none(), "nothing gave way");
}

/// Tables: two CSVs (a semicolon one, a comma one, its columns in another
/// order and case) and a workbook, previewed, glued into one and cut into
/// parts; a CSV into a workbook, numbers as numbers.
#[test]
#[ignore]
fn tables_screens() {
    use crate::app::{Cmd, Overlay};
    use crate::convert::Target;
    use crate::table::{Delim, Format};
    let _only = GLOBALS.write().unwrap_or_else(|e| e.into_inner());
    let dir = std::fs::canonicalize(std::env::var_os("POLKA_TEST_DIR").expect("POLKA_TEST_DIR")).unwrap().join("tables");
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("a.csv"), "Name;Age;City\nАнна;30;Москва\nBob;41;\"Paris; France\"\nCid;007;Oslo\n").unwrap();
    std::fs::write(dir.join("b.csv"), "city,NAME,age\nRome,Dan,25\nKyiv,Eve,33\n").unwrap();
    std::fs::write(dir.join("e.csv"), "1;2\n3;4\n5;6\n").unwrap();
    std::fs::write(dir.join("f.csv"), "7;8\n").unwrap();
    std::fs::write(dir.join("d.csv"), "Id;Sum;When;Note\n007;1 000,5;01.03.2024;ok\n012;12,25;15.04.2024 10:30;x\n3;oops;never;\n").unwrap();
    {
        let mut wb = rust_xlsxwriter::Workbook::new();
        let ws = wb.add_worksheet();
        for (c, h) in ["name", "Age", "CITY"].iter().enumerate() {
            ws.write_string(0, c as u16, *h).unwrap();
        }
        ws.write_string(1, 0, "Fay").unwrap();
        ws.write_number(1, 1, 52).unwrap();
        ws.write_string(1, 2, "Riga").unwrap();
        wb.save(dir.join("c.xlsx")).unwrap();
    }
    let mut h = harness(dir.clone());
    h.state_mut().cfg.dual = false;
    settle(&mut h);
    for n in ["a.csv", "b.csv", "c.xlsx"] {
        h.state_mut().pane_mut().selected.insert(n.to_string());
    }
    h.state_mut().run(Cmd::ConvertAsk);
    settle(&mut h);
    {
        let Some(Overlay::Convert(d)) = &h.state().overlay else { panic!("no dialog") };
        assert_eq!(tb(d).found, Some(Delim::Semicolon));
        assert_eq!(tb(d).preview.as_ref().unwrap().rows[2].iter().map(|c| c.text()).collect::<Vec<_>>(), vec!["Bob", "41", "Paris; France"]);
        assert!(tb(d).mergeable.is_ok(), "{:?}", tb(d).mergeable);
        assert_eq!(d.groups[0].target(), Target::Table(Format::Xlsx));
    }
    shot(&mut h, "tb0-dialog");
    // The separator chosen by hand: the preview reads with it.
    if let Some(Overlay::Convert(d)) = h.state_mut().overlay.as_mut() {
        d.row = crate::convert_ui::CRow::DelimIn(0);
    }
    press(&mut h, &[Action::Right]);
    {
        let Some(Overlay::Convert(d)) = &h.state().overlay else { panic!() };
        assert_eq!(tb(d).opts.delim_in, Delim::Comma);
        assert_eq!(tb(d).preview.as_ref().unwrap().rows[0].iter().map(|c| c.text()).collect::<Vec<_>>(), vec!["Name;Age;City"]);
    }
    shot(&mut h, "tb1-comma");
    // Back to automatic; glued, cut every 2 rows, as CSV with semicolons.
    press(&mut h, &[Action::Left]);
    if let Some(Overlay::Convert(d)) = h.state_mut().overlay.as_mut() {
        d.groups[0].pick = d.groups[0].targets.iter().position(|t| *t == Target::Table(Format::Csv)).unwrap();
        tbm(d).opts.merge = true;
        tbm(d).opts.split = Some(2);
        tbm(d).opts.delim_out = Delim::Semicolon;
        tbm(d).opts.numbering = crate::table::Numbering::Underscore;
    }
    settle(&mut h);
    shot(&mut h, "tb2-glue");
    h.state_mut().convert_start();
    wait_jobs(&mut h);
    let merged = crate::i18n::tr("merged");
    let parts: Vec<String> = (1..=3).map(|k| std::fs::read_to_string(dir.join(format!("a ({merged})_{k}.csv"))).unwrap_or_else(|e| panic!("part {k}: {e}"))).collect();
    assert_eq!(parts[0], "Name;Age;City\nАнна;30;Москва\nBob;41;\"Paris; France\"\n");
    assert_eq!(parts[1], "Name;Age;City\nCid;007;Oslo\nDan;25;Rome\n");
    assert_eq!(parts[2], "Name;Age;City\nEve;33;Kyiv\nFay;52;Riga\n");
    // A CSV into a workbook: numbers as numbers, "007" as it is.
    h.state_mut().pane_mut().selected.clear();
    settle(&mut h);
    h.state_mut().pane_mut().selected.insert("a.csv".to_string());
    h.state_mut().run(Cmd::ConvertAsk);
    settle(&mut h);
    // (The last choice, CSV, is kept for tables.)
    if let Some(Overlay::Convert(d)) = h.state_mut().overlay.as_mut() {
        assert_eq!(d.groups[0].target(), Target::Table(Format::Csv));
        d.groups[0].pick = d.groups[0].targets.iter().position(|t| *t == Target::Table(Format::Xlsx)).unwrap();
    }
    h.state_mut().convert_start();
    wait_jobs(&mut h);
    let back = crate::table::read(&dir.join("a.xlsx"), Delim::Auto).unwrap();
    use crate::table::Cell;
    assert_eq!(back[0].rows[1], vec![Cell::Text("Анна".into()), Cell::Num(30.0), Cell::Text("Москва".into())]);
    assert_eq!(back[0].rows[3][1], Cell::Text("007".into()));
    // Columns given types by hand: ids kept as text, sums written the
    // Russian way as numbers, dates as dates.
    h.state_mut().pane_mut().selected.clear();
    settle(&mut h);
    h.state_mut().pane_mut().selected.insert("d.csv".to_string());
    h.state_mut().run(Cmd::ConvertAsk);
    settle(&mut h);
    use crate::convert_ui::CRow;
    use crate::table::ColType;
    if let Some(Overlay::Convert(d)) = h.state_mut().overlay.as_mut() {
        assert_eq!(tb(d).opts.cols, vec![ColType::Auto; 4]);
        // (The numbering kept from last time.)
        assert_eq!(tb(d).opts.numbering, crate::table::Numbering::Underscore);
        d.groups[0].pick = d.groups[0].targets.iter().position(|t| *t == Target::Table(Format::Xlsx)).unwrap();
        // The columns folded at first.
        assert!(!d.rows().contains(&CRow::Col(0, 0)));
        d.row = CRow::ColsAll(0);
    }
    shot(&mut h, "tb3-folded");
    // Unfolded; Id → Text; ↓ Sum → Number; ↓ When → Date.
    press(&mut h, &[Action::Accept, Action::Down, Action::Right, Action::Down, Action::Right, Action::Right, Action::Down, Action::Right, Action::Right, Action::Right]);
    {
        let Some(Overlay::Convert(d)) = &h.state().overlay else { panic!() };
        assert_eq!(tb(d).opts.cols, vec![ColType::Text, ColType::Number, ColType::Date, ColType::Auto]);
        assert_eq!(d.row, CRow::Col(0, 2));
    }
    shot(&mut h, "tb4-columns");
    h.state_mut().convert_start();
    wait_jobs(&mut h);
    let back = crate::table::read(&dir.join("d.xlsx"), Delim::Auto).unwrap();
    let day = |y, m, dd, hh, mm| chrono::NaiveDate::from_ymd_opt(y, m, dd).unwrap().and_hms_opt(hh, mm, 0).unwrap();
    assert_eq!(back[0].rows[1], vec![Cell::Text("007".into()), Cell::Num(1000.5), Cell::Date(day(2024, 3, 1, 0, 0)), Cell::Text("ok".into())]);
    assert_eq!(back[0].rows[2][2], Cell::Date(day(2024, 4, 15, 10, 30)));
    // What didn't read stays as it was.
    assert_eq!(back[0].rows[3][1], Cell::Text("oops".into()));
    // And into ODS the same.
    h.state_mut().pane_mut().selected.insert("d.csv".to_string());
    h.state_mut().run(Cmd::ConvertAsk);
    settle(&mut h);
    if let Some(Overlay::Convert(d)) = h.state_mut().overlay.as_mut() {
        d.groups[0].pick = d.groups[0].targets.iter().position(|t| *t == Target::Table(Format::Ods)).unwrap();
        tbm(d).opts.cols = vec![ColType::Text, ColType::Number, ColType::Date, ColType::Auto];
    }
    h.state_mut().convert_start();
    wait_jobs(&mut h);
    let back = crate::table::read(&dir.join("d.ods"), Delim::Auto).unwrap();
    assert_eq!(back[0].rows[1][1], Cell::Num(1000.5));
    assert!(matches!(back[0].rows[1][2], Cell::Date(_)), "{:?}", back[0].rows[1][2]);
    assert_eq!(back[0].rows[1][0], Cell::Text("007".into()));
    // Tables with other columns: a group each, with its own settings and
    // preview.
    for n in ["a.csv", "d.csv", "b.csv"] {
        h.state_mut().pane_mut().selected.insert(n.to_string());
    }
    h.state_mut().run(Cmd::ConvertAsk);
    // (At first, still looking: Convert waits.)
    match &h.state().overlay {
        Some(Overlay::Convert(d)) => assert!(d.busy()),
        _ => panic!("no dialog at once"),
    }
    h.state_mut().convert_start();
    assert!(matches!(h.state().overlay, Some(Overlay::Convert(_))), "started while looking");
    settle(&mut h);
    {
        let Some(Overlay::Convert(d)) = &h.state().overlay else { panic!() };
        assert!(!d.busy());
        let sets: Vec<Vec<String>> = d.groups.iter().map(|g| g.items.iter().map(|p| p.file_name().unwrap().to_string_lossy().into_owned()).collect()).collect();
        assert_eq!(sets, vec![vec!["a.csv".to_string(), "b.csv".to_string()], vec!["d.csv".to_string()]]);
        assert_eq!(d.groups[1].table.as_ref().unwrap().header, Some(vec!["Id".to_string(), "Sum".into(), "When".into(), "Note".into()]));
        let rows = d.rows();
        assert!(rows.contains(&CRow::Merge(0)) && !rows.contains(&CRow::Merge(1)) && rows.contains(&CRow::ColsAll(1)));
    }
    shot(&mut h, "tb5-groups-top");
    // The second group's own separator: the first one's stays.
    if let Some(Overlay::Convert(d)) = h.state_mut().overlay.as_mut() {
        d.row = CRow::DelimIn(1);
    }
    press(&mut h, &[Action::Right]);
    {
        let Some(Overlay::Convert(d)) = &h.state().overlay else { panic!() };
        assert_eq!(d.groups[0].table.as_ref().unwrap().opts.delim_in, Delim::Auto);
        assert_eq!(d.groups[1].table.as_ref().unwrap().opts.delim_in, Delim::Comma);
    }
    shot(&mut h, "tb5-two-groups");
    // Tables without a header row: together, never glued, cut all the same.
    h.state_mut().overlay = None;
    h.state_mut().pane_mut().selected.clear();
    for n in ["e.csv", "f.csv"] {
        h.state_mut().pane_mut().selected.insert(n.to_string());
    }
    h.state_mut().run(Cmd::ConvertAsk);
    settle(&mut h);
    {
        let Some(Overlay::Convert(d)) = &h.state().overlay else { panic!() };
        assert_eq!(d.groups.len(), 1);
        assert!(tb(d).mergeable.is_err() && tb(d).header.is_none());
        let rows = d.rows();
        assert!(!rows.contains(&CRow::Merge(0)) && rows.contains(&CRow::SplitRows(0)));
    }
    crate::convert_ui::clicked(h.state_mut(), CRow::Merge(0), 0);
    if let Some(Overlay::Convert(d)) = h.state_mut().overlay.as_mut() {
        assert!(!tb(d).opts.merge);
        d.groups[0].pick = d.groups[0].targets.iter().position(|t| *t == Target::Table(Format::Csv)).unwrap();
        tbm(d).opts.split = Some(100);
        d.row = CRow::Numbering(0);
    }
    press(&mut h, &[Action::Right]);
    shot(&mut h, "tb6-no-header");
    // A size of one's own: ← from "No" comes round to it, typed on the
    // keyboard; too small is taken as the least.
    if let Some(Overlay::Convert(d)) = h.state_mut().overlay.as_mut() {
        tbm(d).opts.split = None;
        d.row = CRow::SplitRows(0);
    }
    press(&mut h, &[Action::Left]);
    assert!(matches!(h.state().overlay, Some(Overlay::Osk(_))), "no keyboard for the size");
    osk_type(&mut h, "50");
    h.state_mut().osk_submit();
    settle(&mut h);
    {
        let Some(Overlay::Convert(d)) = &h.state().overlay else { panic!("the dialog didn't come back") };
        assert!(tb(d).own_on);
        assert_eq!(tb(d).opts.split, Some(100));
    }
    // A again: typed anew.
    press(&mut h, &[Action::Accept]);
    osk_type(&mut h, "2 500");
    h.state_mut().osk_submit();
    settle(&mut h);
    {
        let Some(Overlay::Convert(d)) = &h.state().overlay else { panic!() };
        assert_eq!((tb(d).own, tb(d).opts.split), (Some(2500), Some(2500)));
    }
    shot(&mut h, "tb7-own-size");
    // → leaves it for "No" and ← finds it again as it was.
    press(&mut h, &[Action::Right, Action::Left]);
    {
        let Some(Overlay::Convert(d)) = &h.state().overlay else { panic!() };
        assert_eq!(tb(d).opts.split, Some(2500));
    }
    if let Some(Overlay::Convert(d)) = h.state_mut().overlay.as_mut() {
        tbm(d).opts.split = Some(2);
        tbm(d).opts.numbering = crate::table::Numbering::Paren;
    }
    h.state_mut().convert_start();
    wait_jobs(&mut h);
    assert_eq!(std::fs::read_to_string(dir.join("e (1).csv")).unwrap(), "1,2\n3,4\n");
    assert_eq!(std::fs::read_to_string(dir.join("e (2).csv")).unwrap(), "5,6\n");
}

/// Polka's versions: a stand-in list of releases (a newer one, this one,
/// one from before the section, a draft left out) and a stand-in Flatpak
/// repository keeping the two newest; the old one asked about twice, then
/// downloaded and installed from its file, the newest by `flatpak update`
/// (a stand-in flatpak answering and noting what it was told).
#[test]
#[ignore]
fn versions_screens() {
    use crate::app::{Cmd, Overlay};
    use crate::updates::{Load, current, shown};
    use std::os::unix::fs::PermissionsExt;
    let _only = GLOBALS.write().unwrap_or_else(|e| e.into_inner());
    let base = std::fs::canonicalize(std::env::var_os("POLKA_TEST_DIR").expect("POLKA_TEST_DIR")).unwrap().join("versions");
    let _ = std::fs::remove_dir_all(&base);
    std::fs::create_dir_all(base.join("bin")).unwrap();
    let _ = std::fs::remove_dir_all(crate::vfs::temp_root().join("updates"));
    let now = current();
    let newer = (now.0, now.1 + 1, 0);
    let mut releases = Vec::new();
    for (v, date, notes, draft) in [
        (newer, "2026-11-02T10:00:00Z", "- Something new\n- And a fix", false),
        ((now.0, now.1 + 2, 0), "2026-11-09T10:00:00Z", "- Not out yet", true),
        (now, "2026-10-27T10:00:00Z", "- Versions and updates", false),
        ((0, 40, 0), "2026-10-25T10:00:00Z", "- Steam screenshots\n- Recordings", false),
    ] {
        let name = format!("polka-{}-{}.flatpak", shown(v), std::env::consts::ARCH);
        let body = format!("bundle {}", shown(v));
        std::fs::write(base.join(&name), &body).unwrap();
        releases.push(serde_json::json!({
            "tag_name": format!("v{}", shown(v)),
            "draft": draft,
            "prerelease": false,
            "published_at": date,
            "body": notes,
            "html_url": format!("https://github.com/sendement/polka/releases/tag/v{}", shown(v)),
            "assets": [
                {"name": format!("polka-{}-1-{}.pkg.tar.zst", shown(v), std::env::consts::ARCH), "browser_download_url": "file:///nonexistent", "size": 1},
                {"name": name, "browser_download_url": format!("file://{}", base.join(&name).display()), "size": body.len()},
            ],
        }));
    }
    std::fs::write(base.join("releases.json"), serde_json::to_string(&releases).unwrap()).unwrap();
    // The repository: the newest two kept.
    std::fs::create_dir_all(base.join("site")).unwrap();
    std::fs::write(base.join("site/versions.json"), format!(r#"[{{"version": "{}", "commit": "c0ffee"}}, {{"version": "{}", "commit": "abc"}}]"#, shown(now), shown(newer))).unwrap();
    // A stand-in flatpak: installed from the repository; it notes the rest.
    let said = base.join("flatpak-said");
    std::fs::write(
        base.join("bin/flatpak"),
        format!(
            "#!/bin/sh\ncase \"$1\" in\ninfo) echo polka ;;\nremotes) printf 'flathub https://dl.flathub.org/repo/\\npolka file://{}/\\n' ;;\n*) echo \"$@\" >> '{}' ;;\nesac\n",
            base.join("site").display(),
            said.display()
        ),
    )
    .unwrap();
    std::fs::set_permissions(base.join("bin/flatpak"), std::fs::Permissions::from_mode(0o755)).unwrap();
    let path = std::env::var("PATH").unwrap_or_default();
    unsafe {
        std::env::set_var("PATH", format!("{}:{path}", base.join("bin").display()));
        std::env::set_var("POLKA_RELEASES_URL", format!("file://{}", base.join("releases.json").display()));
        std::env::set_var("POLKA_INSTALL_WAY", "flatpak");
        std::env::set_var("POLKA_FLATPAK_SITE", format!("file://{}", base.join("site").display()));
    }
    let mut h = harness(base.clone());
    settle(&mut h);
    h.state_mut().run(Cmd::Versions);
    let listed = |h: &Harness<'static, App>| matches!(&h.state().overlay, Some(Overlay::Versions(d)) if !matches!(d.load, Load::Loading));
    for _ in 0..100 {
        if listed(&h) {
            break;
        }
        h.step();
        std::thread::sleep(std::time::Duration::from_millis(30));
    }
    settle(&mut h);
    {
        let Some(Overlay::Versions(d)) = &h.state().overlay else { panic!("no dialog") };
        let Load::Ready(list) = &d.load else { panic!("not listed") };
        assert_eq!(list.iter().map(|r| r.version).collect::<Vec<_>>(), vec![newer, now, (0, 40, 0)], "the draft is left out, newest first");
        assert_eq!(d.cursor, 1, "on the installed one");
        assert_eq!(d.flat.as_ref().map(|f| (f.from_repo, f.remote.clone())), Some((true, Some("polka".to_string()))));
        assert_eq!(list[0].commit.as_deref(), Some("abc"));
        assert!(list[2].commit.is_none());
    }
    shot(&mut h, "vr0-list");
    // The one from before the section: said so, and asked again.
    press(&mut h, &[Action::Down, Action::Accept]);
    {
        let Some(Overlay::Versions(d)) = &h.state().overlay else { panic!() };
        assert_eq!(d.armed, Some((0, 40, 0)));
        assert!(d.fetching.is_none(), "it went on without asking");
    }
    shot(&mut h, "vr1-old");
    // Asked again: downloaded, then installed from its file in a window.
    press(&mut h, &[Action::Accept]);
    for _ in 0..200 {
        if h.state().term_window.is_some() {
            break;
        }
        h.step();
        std::thread::sleep(std::time::Duration::from_millis(30));
    }
    assert!(h.state().term_window.is_some(), "no install window");
    assert!(h.state().term_window_title.contains("0.40.0"), "{}", h.state().term_window_title);
    let file = crate::vfs::temp_root().join(format!("updates/polka-0.40.0-{}.flatpak", std::env::consts::ARCH));
    assert_eq!(std::fs::read_to_string(&file).unwrap(), "bundle 0.40.0");
    for _ in 0..200 {
        if said.exists() {
            break;
        }
        h.step();
        std::thread::sleep(std::time::Duration::from_millis(30));
    }
    let args = std::fs::read_to_string(&said).unwrap_or_default();
    assert!(args.starts_with("install --") && args.contains("--reinstall") && args.contains(&file.display().to_string()), "{args}");
    // The newest: through Flatpak and the repository, nothing downloaded.
    let _ = std::fs::remove_file(&said);
    h.state_mut().term_window = None;
    h.state_mut().run(Cmd::Versions);
    for _ in 0..100 {
        if listed(&h) {
            break;
        }
        h.step();
        std::thread::sleep(std::time::Duration::from_millis(30));
    }
    press(&mut h, &[Action::Up, Action::Accept]);
    assert!(h.state().term_window.is_some(), "no window for the update");
    for _ in 0..200 {
        if said.exists() {
            break;
        }
        h.step();
        std::thread::sleep(std::time::Duration::from_millis(30));
    }
    let args = std::fs::read_to_string(&said).unwrap_or_default();
    assert!(args.starts_with("update --") && args.trim_end().ends_with("io.github.sendement.Polka") && !args.contains("--commit"), "{args}");
    assert!(!crate::vfs::temp_root().join(format!("updates/polka-{}-{}.flatpak", shown(newer), std::env::consts::ARCH)).exists(), "downloaded anyway");
    unsafe {
        std::env::set_var("PATH", path);
        std::env::remove_var("POLKA_RELEASES_URL");
        std::env::remove_var("POLKA_INSTALL_WAY");
        std::env::remove_var("POLKA_FLATPAK_SITE");
    }
}

/// The gamepad's hints while it's in use: hidden at first, shown (and LB /
/// RB by the tabs) once a button is pressed, gone again on a key, on a
/// click, on the mouse moved a fair way (not on a nudge); "always" and
/// "never" as they say.
#[test]
#[ignore]
fn pad_hints_screens() {
    use crate::config::PadHints;
    use egui_kittest::kittest::Queryable;
    let _only = GLOBALS.write().unwrap_or_else(|e| e.into_inner());
    let dir = std::fs::canonicalize(std::env::var_os("POLKA_TEST_DIR").expect("POLKA_TEST_DIR")).unwrap();
    let mut h = harness(dir);
    h.state_mut().cfg.pad_hints = PadHints::Auto;
    settle(&mut h);
    let menu = crate::i18n::tr("Menu");
    let shown = |h: &Harness<'static, App>| h.query_by_label(menu).is_some();
    assert!(!shown(&h), "hints before the gamepad was touched");
    shot(&mut h, "ph0-hidden");
    // A button on the "gamepad" (through its channel, as the real one).
    let press = |h: &mut Harness<'static, App>, a: Action| {
        let tx = crate::app::PAD_TX.lock().unwrap().clone().expect("pad channel");
        tx.send(Input::Press(a)).unwrap();
        tx.send(Input::Release(a)).unwrap();
        settle(h);
    };
    press(&mut h, Action::Down);
    assert!(h.state().pad_active && shown(&h), "no hints after a button");
    shot(&mut h, "ph1-shown");
    // A nudge of the mouse: still there; a real move: gone.
    h.event(egui::Event::PointerMoved(egui::pos2(500.0, 300.0)));
    settle(&mut h);
    h.event(egui::Event::PointerMoved(egui::pos2(505.0, 302.0)));
    settle(&mut h);
    assert!(h.state().pad_active, "a nudge of the mouse hid them");
    h.event(egui::Event::PointerMoved(egui::pos2(700.0, 420.0)));
    settle(&mut h);
    assert!(!h.state().pad_active && !shown(&h), "hints stayed with the mouse moving");
    // Back with a button; a key takes them away.
    press(&mut h, Action::Up);
    assert!(shown(&h));
    h.key_press(egui::Key::ArrowDown);
    settle(&mut h);
    assert!(!shown(&h), "hints stayed after a key");
    // Always and never.
    h.state_mut().cfg.pad_hints = PadHints::Always;
    settle(&mut h);
    assert!(shown(&h));
    press(&mut h, Action::Down);
    h.state_mut().cfg.pad_hints = PadHints::Never;
    settle(&mut h);
    assert!(!shown(&h));
    // A gamepad plugged in: its hints at once, before any button.
    h.state_mut().cfg.pad_hints = PadHints::Auto;
    h.key_press(egui::Key::ArrowDown);
    settle(&mut h);
    assert!(!shown(&h));
    crate::app::PAD_TX.lock().unwrap().clone().unwrap().send(Input::Pad(crate::input::PadKind::PlayStation)).unwrap();
    settle(&mut h);
    assert!(shown(&h), "no hints on plugging a gamepad in");
    // A window open: its own buttons at its foot, none in the status bar.
    h.state_mut().run(crate::app::Cmd::Settings);
    settle(&mut h);
    assert!(h.query_by_label(crate::i18n::tr("Open")).is_some(), "the settings' buttons aren't shown");
    assert!(!shown(&h), "the status bar's buttons behind a window");
    shot(&mut h, "ph2-settings");
    h.state_mut().overlay = None;
    press(&mut h, Action::Actions);
    shot(&mut h, "ph3-menu");
}

/// The settings in categories: RB through them all (a shot each), the
/// viewer's, the terminal's and the status bar's own items set from here,
/// About's versions opening the versions.
#[test]
#[ignore]
fn settings_cats_screens() {
    use crate::app::{Cmd, Overlay, SETTINGS_CATS, SItem};
    let _only = GLOBALS.write().unwrap_or_else(|e| e.into_inner());
    let dir = std::fs::canonicalize(std::env::var_os("POLKA_TEST_DIR").expect("POLKA_TEST_DIR")).unwrap();
    let mut h = harness(dir);
    settle(&mut h);
    h.state_mut().run(Cmd::Settings);
    settle(&mut h);
    let at = |h: &Harness<'static, App>| match &h.state().overlay {
        Some(Overlay::Settings(st)) => (st.cat, st.current()),
        _ => panic!("no settings"),
    };
    let side = |h: &Harness<'static, App>| matches!(&h.state().overlay, Some(Overlay::Settings(st)) if st.side);
    // On the categories first: ↓ the next one, ✕ into it, ○ back out, ○
    // again closes.
    assert!(side(&h), "not on the categories at first");
    press(&mut h, &[Action::Down]);
    assert_eq!(at(&h).0, 1);
    press(&mut h, &[Action::Accept]);
    assert!(!side(&h));
    assert_eq!(at(&h).1, SItem::Row(crate::app::row::TITLEBAR));
    shot(&mut h, "sc-inside");
    press(&mut h, &[Action::Back]);
    assert!(side(&h) && matches!(h.state().overlay, Some(Overlay::Settings(_))), "○ closed it at once");
    press(&mut h, &[Action::Up]);
    shot(&mut h, "sc-side");
    press(&mut h, &[Action::Back]);
    assert!(h.state().overlay.is_none(), "○ on the categories didn't close");
    h.state_mut().run(Cmd::Settings);
    settle(&mut h);
    for c in 0..SETTINGS_CATS {
        assert_eq!(at(&h).0, c);
        shot(&mut h, &format!("sc{c}-{}", crate::app::settings_cat_name(c).replace(' ', "-")));
        press(&mut h, &[Action::NextTab]);
    }
    assert_eq!(at(&h).0, 0, "RB came round");
    // The viewer: its font size one up, from here.
    press(&mut h, &[Action::PrevTab, Action::PrevTab, Action::PrevTab, Action::PrevTab, Action::PrevTab, Action::PrevTab]);
    assert_eq!(at(&h), (5, SItem::Viewer(crate::app::vrow::THEME)));
    let size = h.state().cfg.viewer.font_size;
    press(&mut h, &[Action::Accept, Action::Down, Action::Down, Action::Right]);
    assert_eq!(at(&h).1, SItem::Viewer(crate::app::vrow::SIZE));
    assert!(h.state().cfg.viewer.font_size > size, "the viewer's size didn't change");
    // The terminal: "start in the panel's folder" flipped.
    press(&mut h, &[Action::NextTab]);
    let here = h.state().cfg.terminal.here;
    for _ in 0..6 {
        press(&mut h, &[Action::Down]);
    }
    assert_eq!(at(&h).1, SItem::Term(crate::terminal::app::trow::HERE));
    press(&mut h, &[Action::Accept]);
    assert_ne!(h.state().cfg.terminal.here, here);
    // The status bar: the first figure off and on.
    press(&mut h, &[Action::NextTab]);
    let SItem::Status(f) = at(&h).1 else { panic!() };
    let was = h.state().cfg.status.get(f);
    press(&mut h, &[Action::Accept]);
    assert_ne!(h.state().cfg.status.get(f), was);
    press(&mut h, &[Action::Accept]);
    // (The torrents', the fan menu's, then) About: the versions.
    press(&mut h, &[Action::NextTab, Action::NextTab, Action::NextTab, Action::Accept]);
    assert!(matches!(h.state().overlay, Some(Overlay::Versions(_))), "no versions");
    h.state_mut().overlay = None;
}

/// A long PDF scrolled far with the wheel: the pages it lands on are drawn
/// at once, not after every page it passed.
#[test]
#[ignore]
fn pdf_long_scroll_screens() {
    use crate::viewer::Content;
    use crate::viewer::docs::{Body, fixtures};
    let _only = GLOBALS.write().unwrap_or_else(|e| e.into_inner());
    let dir = std::fs::canonicalize(std::env::var_os("POLKA_TEST_DIR").expect("POLKA_TEST_DIR")).unwrap().join("longpdf");
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    fixtures::pdf_of(&dir.join("long.pdf"), &(1..=300).map(|i| format!("Page {i}")).collect::<Vec<_>>());
    let mut h = harness(dir.clone());
    h.state_mut().cfg.dual = false;
    settle(&mut h);
    fn doc<'a>(h: &'a Harness<'static, App>) -> &'a crate::viewer::docs::DocState {
        match h.state().cur_tab().viewer.as_ref().map(|v| &v.content) {
            Some(Content::Doc(d)) => d,
            _ => panic!("not a document"),
        }
    }
    press(&mut h, &[Action::Accept]);
    for _ in 0..100 {
        settle(&mut h);
        if !matches!(doc(&h).body, Body::Loading(_)) {
            break;
        }
    }
    assert_eq!(doc(&h).pages(), 300);
    // The wheel, fast, a frame at a time: past some 150 pages.
    let mid = h.ctx.content_rect().center();
    h.event(egui::Event::PointerMoved(mid));
    for _ in 0..60 {
        h.event(egui::Event::MouseWheel { unit: egui::MouseWheelUnit::Point, delta: egui::vec2(0.0, -2500.0), phase: egui::TouchPhase::Move, modifiers: Default::default() });
        h.step();
    }
    let at = doc(&h).page;
    assert!(at > 100, "only to page {at}");
    let start = std::time::Instant::now();
    while !doc(&h).drawn(at) && start.elapsed() < std::time::Duration::from_secs(20) {
        h.step();
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    let took = start.elapsed();
    assert!(doc(&h).drawn(at), "page {} never drawn", at + 1);
    assert!(took < std::time::Duration::from_secs(3), "page {} drawn after {took:?}", at + 1);
    shot(&mut h, "dc-long-pdf");
}

/// Documents in the viewer: a PDF (two pages, its text laid over them),
/// Word and Writer files, PowerPoint and Impress slides, a workbook with
/// two sheets. The pad scrolls, pages, zooms and changes sheets; the mouse
/// selects a PDF line and copies it.
#[test]
#[ignore]
fn docs_screens() {
    use crate::viewer::Content;
    use crate::viewer::docs::{Body, fixtures};
    use egui_kittest::kittest::Queryable;
    let _only = GLOBALS.write().unwrap_or_else(|e| e.into_inner());
    let dir = std::fs::canonicalize(std::env::var_os("POLKA_TEST_DIR").expect("POLKA_TEST_DIR")).unwrap().join("docs");
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    fixtures::pdf(&dir.join("a-report.pdf"));
    fixtures::docx(&dir.join("b-quarter.docx"));
    fixtures::odt(&dir.join("c-notes.odt"));
    fixtures::pptx(&dir.join("d-roadmap.pptx"));
    fixtures::odp(&dir.join("e-impress.odp"));
    fixtures::xlsx(&dir.join("f-sales.xlsx"));
    std::fs::write(dir.join("g-people.csv"), "Name;Age;City\nАнна;30;Москва\nBob;41;Paris\n").unwrap();
    let mut h = harness(dir.clone());
    h.state_mut().cfg.dual = false;
    settle(&mut h);
    fn doc<'a>(h: &'a Harness<'static, App>) -> &'a crate::viewer::docs::DocState {
        match h.state().cur_tab().viewer.as_ref().map(|v| &v.content) {
            Some(Content::Doc(d)) => d,
            _ => panic!("not a document"),
        }
    }
    let open = |h: &mut Harness<'static, App>, name: &str| {
        h.state_mut().close_viewer();
        settle(h);
        let i = h.state().pane().entries.iter().position(|e| e.name == name).unwrap();
        h.state_mut().pane_mut().set_cursor(i);
        press(h, &[Action::Accept]);
        for _ in 0..100 {
            settle(h);
            if !matches!(doc(h).body, Body::Loading(_)) {
                break;
            }
        }
        // (Pages drawn on another thread.)
        for _ in 0..20 {
            settle(h);
        }
    };
    // The PDF: two pages; ← → page, the triggers zoom. It has a tab of
    // its own beside the folder's; closing it goes back there.
    let tabs = h.state().tabs.len();
    open(&mut h, "a-report.pdf");
    assert_eq!(h.state().tabs.len(), tabs + 1, "no tab of its own");
    assert!(h.state().cur_tab().own && h.state().tab == 1);
    h.state_mut().close_viewer();
    settle(&mut h);
    assert_eq!(h.state().tabs.len(), tabs);
    assert_eq!(h.state().tab, 0);
    assert_eq!(h.state().pane().current().map(|e| e.name.as_str()), Some("a-report.pdf"));
    open(&mut h, "a-report.pdf");
    assert!(matches!(doc(&h).body, Body::Pdf(_)), "{}", match &doc(&h).body {
        Body::Failed(e) => e.clone(),
        _ => String::new(),
    });
    assert_eq!(doc(&h).pages(), 2);
    shot(&mut h, "dc0-pdf");
    // Selected with the mouse, copied.
    let line = h.get_by_label("Hello PDF world").rect();
    h.event(egui::Event::PointerMoved(line.left_center() + egui::vec2(1.0, 0.0)));
    h.event(egui::Event::PointerButton { pos: line.left_center() + egui::vec2(1.0, 0.0), button: egui::PointerButton::Primary, pressed: true, modifiers: Default::default() });
    h.step();
    h.event(egui::Event::PointerMoved(line.right_center() - egui::vec2(1.0, 0.0)));
    h.step();
    h.event(egui::Event::PointerButton { pos: line.right_center() - egui::vec2(1.0, 0.0), button: egui::PointerButton::Primary, pressed: false, modifiers: Default::default() });
    h.step();
    shot(&mut h, "dc1-pdf-selected");
    h.event(egui::Event::Copy);
    h.step();
    let copied: Vec<String> = h.output().platform_output.commands.iter().filter_map(|c| if let egui::OutputCommand::CopyText(t) = c { Some(t.clone()) } else { None }).collect();
    assert_eq!(copied, vec!["Hello PDF world".to_string()], "not copied");
    press(&mut h, &[Action::Right]);
    settle(&mut h);
    assert_eq!(doc(&h).page, 1, "→ didn't turn the page");
    press(&mut h, &[Action::RightTrigger, Action::RightTrigger]);
    settle(&mut h);
    assert!(doc(&h).zoom > 1.5);
    shot(&mut h, "dc2-pdf-zoomed");
    // Word and Writer.
    open(&mut h, "b-quarter.docx");
    assert!(matches!(doc(&h).body, Body::Flow(_)));
    assert!(h.query_by_label_contains("twelve percent").is_some());
    shot(&mut h, "dc3-docx");
    // The mouse: zoom buttons at the bottom right (none for the pad).
    fn zoom_in(h: &mut Harness<'static, App>) {
        h.state_mut().pad_active = false;
        settle(h);
        h.get_all_by_label("+").max_by(|a, b| a.rect().bottom().total_cmp(&b.rect().bottom())).unwrap().click();
        settle(h);
    }
    zoom_in(&mut h);
    assert!((doc(&h).zoom - 1.25).abs() < 1e-3, "{}", doc(&h).zoom);
    shot(&mut h, "dc3b-docx-zoomed");
    h.get_by_label("125%").click();
    settle(&mut h);
    assert_eq!(doc(&h).zoom, 1.0);
    h.state_mut().pad_active = true;
    settle(&mut h);
    assert!(h.query_by_label("100%").is_none(), "zoom buttons with the pad");
    press(&mut h, &[Action::Down, Action::Down, Action::Down]);
    assert!(doc(&h).offset.y > 0.0, "↓ didn't scroll");
    open(&mut h, "c-notes.odt");
    assert!(h.query_by_label_contains("Meeting notes").is_some());
    shot(&mut h, "dc4-odt");
    // Slides.
    open(&mut h, "d-roadmap.pptx");
    assert_eq!(doc(&h).pages(), 2);
    assert!(h.query_by_label_contains("Polka roadmap").is_some());
    shot(&mut h, "dc5-pptx");
    // The slide show: the whole screen, a slide at a time; → and a click
    // go on, ← back, Esc ends it (not the viewer).
    h.state_mut().run(crate::app::Cmd::SlideShow);
    settle(&mut h);
    assert!(doc(&h).show && h.state().video_full(), "no slide show");
    assert_eq!(doc(&h).page, 0);
    shot(&mut h, "dc5s-show");
    press(&mut h, &[Action::Right]);
    assert_eq!(doc(&h).page, 1);
    press(&mut h, &[Action::Left]);
    assert_eq!(doc(&h).page, 0);
    let mid = h.ctx.content_rect().center();
    h.event(egui::Event::PointerMoved(mid + egui::vec2(200.0, 0.0)));
    h.step();
    h.event(egui::Event::PointerButton { pos: mid + egui::vec2(200.0, 0.0), button: egui::PointerButton::Primary, pressed: true, modifiers: Default::default() });
    h.step();
    h.event(egui::Event::PointerButton { pos: mid + egui::vec2(200.0, 0.0), button: egui::PointerButton::Primary, pressed: false, modifiers: Default::default() });
    settle(&mut h);
    assert_eq!(doc(&h).page, 1, "a click didn't go on");
    key(&mut h, egui::Key::Escape, Default::default());
    settle(&mut h);
    assert!(!doc(&h).show && h.state().cur_tab().viewer.is_some(), "Esc closed more than the show");
    press(&mut h, &[Action::Right]);
    settle(&mut h);
    assert_eq!(doc(&h).page, 1);
    shot(&mut h, "dc6-pptx-second");
    open(&mut h, "e-impress.odp");
    assert!(h.query_by_label_contains("Made in Impress").is_some());
    shot(&mut h, "dc7-odp");
    // A workbook: its sheets on the triggers.
    open(&mut h, "f-sales.xlsx");
    assert_eq!(doc(&h).pages(), 2);
    assert!(h.query_by_label("Region 3").is_some());
    shot(&mut h, "dc8-xlsx");
    press(&mut h, &[Action::RightTrigger]);
    assert_eq!(doc(&h).sheet, 1);
    assert!(h.query_by_label("Second sheet").is_some());
    shot(&mut h, "dc9-xlsx-second");
    zoom_in(&mut h);
    assert!((doc(&h).zoom - 1.25).abs() < 1e-3);
    shot(&mut h, "dc10-xlsx-zoomed");
    h.state_mut().close_viewer();
    // A CSV opens as a table; with spreadsheets not in Polka, as text.
    open(&mut h, "g-people.csv");
    assert!(matches!(doc(&h).body, Body::Sheets(_)));
    assert!(h.query_by_label("Москва").is_some());
    shot(&mut h, "dc11-csv");
    h.state_mut().close_viewer();
    h.state_mut().cfg.open_sheets = false;
    let i = h.state().pane().entries.iter().position(|e| e.name == "g-people.csv").unwrap();
    h.state_mut().pane_mut().set_cursor(i);
    press(&mut h, &[Action::Accept]);
    assert!(matches!(h.state().cur_tab().viewer.as_ref().map(|v| &v.content), Some(Content::Text(_))), "not as text");
    h.state_mut().close_viewer();
    h.state_mut().cfg.open_sheets = true;
    // Each switch its own kind.
    let open_in = |f: &dyn Fn(&mut crate::config::Config)| {
        let mut c = h.state().cfg.clone();
        f(&mut c);
        let o = crate::viewer::OpenIn::from(&c);
        ["a-report.pdf", "b-quarter.docx", "f-sales.xlsx", "d-roadmap.pptx"].map(|n| crate::viewer::kind_in(&dir.join(n), n, o).is_some())
    };
    assert_eq!(open_in(&|c| c.open_pdf = false), [false, true, true, true]);
    assert_eq!(open_in(&|c| c.open_docs = false), [true, false, true, true]);
    assert_eq!(open_in(&|c| c.open_sheets = false), [true, true, false, true]);
    assert_eq!(open_in(&|c| c.open_slides = false), [true, true, true, false]);
    // Converting: documents and presentations apart, the PDF left out.
    unsafe { std::env::set_var("POLKA_CONVERT_TOOLS", "libreoffice") };
    for n in ["a-report.pdf", "b-quarter.docx", "c-notes.odt", "d-roadmap.pptx"] {
        h.state_mut().pane_mut().selected.insert(n.to_string());
    }
    h.state_mut().run(crate::app::Cmd::ConvertAsk);
    for _ in 0..20 {
        settle(&mut h);
    }
    match &h.state().overlay {
        Some(crate::app::Overlay::Convert(d)) => {
            let groups: Vec<_> = d.groups.iter().map(|g| (g.group, g.items.len(), g.target())).collect();
            use crate::convert::{Group, Target};
            assert_eq!(groups, [(Group::Document, 2, Target::Pdf), (Group::Slides, 1, Target::Pdf)]);
            assert!(d.groups[0].targets.contains(&Target::Docx) && d.groups[1].targets.contains(&Target::Pptx));
            assert_eq!(d.refused.len(), 1);
        }
        _ => panic!("no dialog"),
    }
    shot(&mut h, "dc12-convert");
    h.state_mut().overlay = None;
    unsafe { std::env::set_var("POLKA_CONVERT_TOOLS", "") };
    assert_eq!(crate::convert::refusal(&dir.join("b-quarter.docx"), "b-quarter.docx"), Some(crate::i18n::tr("needs LibreOffice")));
    unsafe { std::env::remove_var("POLKA_CONVERT_TOOLS") };
}

/// The address bar under the mouse: its copy button, the path chosen in
/// it on a click; the filter and the search typed in it, "in subfolders"
/// between them, the keyboard below only for the pad.
#[test]
#[ignore]
fn address_screens() {
    use crate::app::{Cmd, Overlay, OskPurpose};
    use egui::{Event, PointerButton, Pos2, pos2};
    use egui_kittest::kittest::Queryable;
    let _only = GLOBALS.write().unwrap_or_else(|e| e.into_inner());
    let dir = std::fs::canonicalize(std::env::var_os("POLKA_TEST_DIR").expect("POLKA_TEST_DIR")).unwrap();
    let mut h = harness(dir.clone());
    h.state_mut().cfg.dual = false;
    h.state_mut().cfg.search_subfolders = true;
    settle(&mut h);
    let click = |h: &mut Harness<'static, App>, pos: Pos2| {
        h.event(Event::PointerMoved(pos));
        h.step();
        h.event(Event::PointerButton { pos, button: PointerButton::Primary, pressed: true, modifiers: Default::default() });
        h.step();
        h.event(Event::PointerButton { pos, button: PointerButton::Primary, pressed: false, modifiers: Default::default() });
        settle(h);
    };
    let field = |h: &Harness<'static, App>| h.state().addr_rects[0].1;
    let purpose = |h: &Harness<'static, App>| match &h.state().overlay {
        Some(Overlay::Osk(k)) => Some(match k.purpose {
            OskPurpose::Filter { .. } => "filter",
            OskPurpose::Search { .. } => "search",
            OskPurpose::GoTo => "path",
            _ => "other",
        }),
        _ => None,
    };
    // Over it: the copy button at its end.
    let f = field(&h);
    h.event(Event::PointerMoved(f.center()));
    settle(&mut h);
    shot(&mut h, "ad1-copy-button");
    click(&mut h, pos2(f.max.x - 19.0, f.center().y));
    assert_eq!(h.state().toast.as_ref().map(|t| t.0.as_str()), Some(crate::i18n::tr("Copied")));
    assert!(h.state().overlay.is_none());
    // One click on it: nothing typed; a double click: the path, all of it
    // chosen.
    click(&mut h, pos2(f.max.x - 80.0, f.center().y));
    assert_eq!(purpose(&h), None, "a single click edits");
    let at = pos2(f.max.x - 80.0, f.center().y);
    // (Not so soon that it'd be a triple click.)
    for _ in 0..60 {
        h.step();
    }
    // (Close together: the harness's frames are a quarter second.)
    for pressed in [true, false, true] {
        h.input_mut().events.push(Event::PointerButton { pos: at, button: PointerButton::Primary, pressed, modifiers: Default::default() });
    }
    h.step();
    h.event(Event::PointerButton { pos: at, button: PointerButton::Primary, pressed: false, modifiers: Default::default() });
    h.step();
    settle(&mut h);
    assert_eq!(purpose(&h), Some("path"));
    shot(&mut h, "ad2-path-chosen");
    // Typed over: somewhere else, Enter goes there.
    type_text(&mut h, &dir.join("folder").to_string_lossy());
    key(&mut h, egui::Key::Enter, Default::default());
    settle(&mut h);
    assert!(h.state().overlay.is_none());
    assert_eq!(h.state().pane().loc.local_path(), Some(dir.join("folder").as_path()));
    let cfg = h.state().cfg.clone();
    h.state_mut().pane_mut().go_up(&cfg);
    settle(&mut h);
    // The search button: in subfolders, as last chosen; no keyboard for
    // the mouse.
    h.state_mut().run(Cmd::FindOrFilter);
    settle(&mut h);
    assert_eq!(purpose(&h), Some("search"));
    assert!(h.state().keys_rect.is_none(), "a keyboard for the mouse");
    shot(&mut h, "ad3-search");
    // Off: the folder filtered as it's typed.
    let bar = h.state().bar_rect.expect("typed in the bar");
    let chip_x = bar.max.x - 60.0;
    click(&mut h, pos2(chip_x, bar.center().y));
    assert_eq!(purpose(&h), Some("filter"));
    assert!(!h.state().cfg.search_subfolders);
    type_text(&mut h, "o");
    settle(&mut h);
    assert!(h.state().pane().entries.iter().all(|e| e.name.to_lowercase().contains('o')));
    shot(&mut h, "ad4-filter");
    // A click on the list: the filter stays.
    let list = h.state().pane().drawn.first().map(|d| d.1).expect("rows drawn");
    click(&mut h, pos2(list.max.x - 40.0, list.center().y));
    assert!(h.state().overlay.is_none());
    assert_eq!(h.state().pane().filter.as_deref(), Some("o"));
    h.state_mut().pane_mut().set_filter(None);
    // The pad: the keyboard below, typing into the bar.
    h.state_mut().pad_active = true;
    h.state_mut().run(Cmd::FindOrFilter);
    settle(&mut h);
    assert_eq!(purpose(&h), Some("filter"));
    let keys = h.state().keys_rect.expect("no keyboard for the pad");
    assert!(keys.min.y > field(&h).max.y + 100.0, "the keyboard isn't below");
    h.state_mut().osk_key(crate::app::OskKey::Char('n'));
    settle(&mut h);
    assert_eq!(h.state().pane().filter.as_deref(), Some("n"));
    shot(&mut h, "ad5-pad-keyboard");
    press(&mut h, &[Action::Back]);
    assert!(h.state().overlay.is_none());
    assert!(h.state().pane().filter.is_none());
    h.state_mut().pad_active = false;
    // Typing in the list: the filter, with what's typed; emptied, it ends.
    h.state_mut().cfg.type_filter = true;
    type_text(&mut h, "no");
    settle(&mut h);
    assert_eq!(purpose(&h), Some("filter"));
    assert_eq!(h.state().pane().filter.as_deref(), Some("no"), "typed twice or not at all");
    shot(&mut h, "ad9-typed-filter");
    key(&mut h, egui::Key::Backspace, Default::default());
    key(&mut h, egui::Key::Backspace, Default::default());
    settle(&mut h);
    assert!(h.state().overlay.is_none(), "emptied, it stayed");
    assert!(h.state().pane().filter.is_none());
    type_text(&mut h, "x");
    settle(&mut h);
    key(&mut h, egui::Key::Escape, Default::default());
    settle(&mut h);
    assert!(h.state().overlay.is_none() && h.state().pane().filter.is_none(), "Esc didn't close it");
    // Off: typing does nothing.
    h.state_mut().cfg.type_filter = false;
    type_text(&mut h, "q");
    settle(&mut h);
    assert!(h.state().overlay.is_none());
    // Two panes: typed in the active one's field.
    h.state_mut().run(Cmd::ToggleDual);
    settle(&mut h);
    h.state_mut().run(Cmd::Filter);
    settle(&mut h);
    let bar = h.state().bar_rect.expect("typed in the bar");
    let side = h.state().side();
    let other = h.state().addr_rects.iter().find(|(i, _)| *i != side).map(|r| r.1).unwrap();
    assert!(!bar.intersects(other));
    shot(&mut h, "ad6-dual");
    key(&mut h, egui::Key::Escape, Default::default());
    assert!(h.state().overlay.is_none());
    h.state_mut().run(Cmd::ToggleDual);
    h.state_mut().cfg.search_subfolders = true;
    // Renaming with the mouse: a text field, the keys behind a button.
    let i = h.state().pane().entries.iter().position(|e| e.name == "note.txt").unwrap();
    h.state_mut().pane_mut().set_cursor(i);
    h.state_mut().run(Cmd::Rename);
    settle(&mut h);
    // (The keys are painted: the window's width tells.)
    let keys_shown = |h: &Harness<'static, App>| {
        let kind = h.state().overlay.as_ref().map(std::mem::discriminant);
        h.ctx.memory(|m| m.area_rect(egui::Id::new(("overlay", kind, None::<(String, usize)>)))).is_some_and(|r| r.width() > 560.0)
    };
    assert!(!keys_shown(&h), "keys for the mouse");
    shot(&mut h, "ad7-rename-mouse");
    // Typed on the real keyboard before the extension (the caret's there).
    type_text(&mut h, "-x");
    settle(&mut h);
    match &h.state().overlay {
        Some(Overlay::Osk(k)) => assert_eq!(k.string(), "note-x.txt"),
        _ => panic!("no rename"),
    }
    let c = h.get_by_label(crate::i18n::tr("Keyboard")).rect().center();
    click(&mut h, c);
    assert!(keys_shown(&h), "the button brought no keys");
    shot(&mut h, "ad8-rename-keys");
    key(&mut h, egui::Key::Escape, Default::default());
    assert!(h.state().overlay.is_none());
    // The pad: the keys straight away.
    h.state_mut().pad_active = true;
    h.state_mut().run(Cmd::Rename);
    settle(&mut h);
    assert!(keys_shown(&h), "no keys for the pad");
    h.state_mut().osk_cancel();
    h.state_mut().pad_active = false;
    settle(&mut h);
}

/// Tabs: dragged along the row to another place (the active one stays
/// active wherever it goes); set to the left, the middle or the right.
#[test]
#[ignore]
fn tab_order_screens() {
    use crate::app::Cmd;
    use crate::vfs::Location;
    use egui::{Event, PointerButton, Pos2, pos2};
    let _only = GLOBALS.write().unwrap_or_else(|e| e.into_inner());
    let dir = std::fs::canonicalize(std::env::var_os("POLKA_TEST_DIR").expect("POLKA_TEST_DIR")).unwrap().join("taborder");
    let _ = std::fs::remove_dir_all(&dir);
    for n in ["alpha", "beta", "gamma"] {
        std::fs::create_dir_all(dir.join(n)).unwrap();
    }
    let mut h = harness(dir.clone());
    let mut cfg = h.state().cfg.clone();
    cfg.dual = false;
    cfg.tabs_align = 1;
    h.state_mut().cfg = cfg.clone();
    h.state_mut().pane_mut().navigate(Location::Local(dir.join("alpha")), None, &cfg);
    for n in ["beta", "gamma"] {
        h.state_mut().run(Cmd::NewTab);
        h.state_mut().pane_mut().navigate(Location::Local(dir.join(n)), None, &cfg);
    }
    h.state_mut().pick_tab(0);
    settle(&mut h);
    let names = |h: &Harness<'static, App>| h.state().tabs.iter().map(|t| t.pane.loc.title()).collect::<Vec<_>>();
    assert_eq!(names(&h), ["alpha", "beta", "gamma"]);
    let button = |h: &mut Harness<'static, App>, p: Pos2, down: bool| {
        h.event(Event::PointerMoved(p));
        h.event(Event::PointerButton { pos: p, button: PointerButton::Primary, pressed: down, modifiers: Default::default() });
        h.step();
    };
    let move_to = |h: &mut Harness<'static, App>, p: Pos2| {
        h.event(Event::PointerMoved(p));
        h.step();
    };
    // (Empty folders: their panes used to take clicks meant for the tabs.)
    let r = h.state().tab_rects.clone();
    button(&mut h, r[1].center(), true);
    button(&mut h, r[1].center(), false);
    settle(&mut h);
    assert_eq!(h.state().tab, 1, "a click on a tab over an empty folder");
    h.state_mut().pick_tab(0);
    settle(&mut h);
    // alpha (active) dragged past gamma.
    let r = h.state().tab_rects.clone();
    let from = r[0].center();
    button(&mut h, from, true);
    for k in 1..=10 {
        move_to(&mut h, pos2(from.x + (r[2].max.x + 30.0 - from.x) * k as f32 / 10.0, from.y));
    }
    settle(&mut h);
    shot(&mut h, "to1-tab-dragged");
    button(&mut h, pos2(r[2].max.x + 30.0, from.y), false);
    settle(&mut h);
    assert_eq!(names(&h), ["beta", "gamma", "alpha"]);
    assert_eq!(h.state().tab, 2, "the active tab didn't follow");
    assert_eq!(h.state().pane().loc.title(), "alpha");
    // A click still switches.
    let r = h.state().tab_rects.clone();
    button(&mut h, r[0].center(), true);
    button(&mut h, r[0].center(), false);
    settle(&mut h);
    assert_eq!(h.state().tab, 0);
    // Left, right, the middle.
    let row = |h: &Harness<'static, App>| {
        let r = &h.state().tab_rects;
        (r[0].min.x, r[r.len() - 1].max.x)
    };
    let (c0, c1) = row(&h);
    h.state_mut().cfg.tabs_align = 0;
    settle(&mut h);
    let (l0, _) = row(&h);
    assert!(l0 < c0 - 50.0, "{l0} vs {c0}");
    shot(&mut h, "to2-tabs-left");
    h.state_mut().cfg.tabs_align = 2;
    settle(&mut h);
    let (_, r1) = row(&h);
    assert!(r1 > c1 + 50.0, "{r1} vs {c1}");
    shot(&mut h, "to3-tabs-right");
    h.state_mut().cfg.tabs_align = 1;
    // In the settings, under Window.
    h.state_mut().run(Cmd::Settings);
    if let Some(crate::app::Overlay::Settings(st)) = h.state_mut().overlay.as_mut() {
        st.go_to_row(crate::app::row::TABS_ALIGN);
    }
    settle(&mut h);
    press(&mut h, &[Action::Right]);
    assert_eq!(h.state().cfg.tabs_align, 2);
    press(&mut h, &[Action::Left, Action::Left]);
    assert_eq!(h.state().cfg.tabs_align, 0);
    shot(&mut h, "to4-settings");
    h.state_mut().overlay = None;
    h.state_mut().cfg.tabs_align = 1;
}

/// Undo and redo: renaming, the trash, copying, moving, a new folder,
/// packing; Ctrl+Z / Ctrl+Shift+Z and the app menu (for the pad); a text
/// file's own edits.
#[test]
#[ignore]
fn history_screens() {
    use crate::app::{Cmd, Overlay};
    use crate::ops::Op;
    use crate::vfs::Location;
    let _only = GLOBALS.write().unwrap_or_else(|e| e.into_inner());
    let dir = std::fs::canonicalize(std::env::var_os("POLKA_TEST_DIR").expect("POLKA_TEST_DIR")).unwrap().join("history");
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("box")).unwrap();
    std::fs::write(dir.join("a.txt"), "first").unwrap();
    std::fs::write(dir.join("b.txt"), "second").unwrap();
    let mut h = harness(dir.clone());
    let mut cfg = h.state().cfg.clone();
    cfg.dual = false;
    cfg.view = crate::config::ViewMode::List;
    h.state_mut().cfg = cfg;
    settle(&mut h);
    let ctrl = egui::Modifiers { ctrl: true, command: true, ..Default::default() };
    let ctrl_shift = egui::Modifiers { shift: true, ..ctrl };
    let at = |h: &mut Harness<'static, App>, name: &str| {
        let i = h.state().pane().entries.iter().position(|e| e.name == name).unwrap_or_else(|| panic!("{name} not listed"));
        h.state_mut().pane_mut().set_cursor(i);
    };
    let undo = |h: &mut Harness<'static, App>, redo: bool| {
        key(h, egui::Key::Z, if redo { ctrl_shift } else { ctrl });
        wait_jobs(h);
        settle(h);
    };
    // Renaming.
    at(&mut h, "a.txt");
    h.state_mut().run(Cmd::Rename);
    osk_type(&mut h, "renamed.txt");
    h.state_mut().osk_submit();
    settle(&mut h);
    assert!(dir.join("renamed.txt").exists());
    undo(&mut h, false);
    assert!(dir.join("a.txt").exists() && !dir.join("renamed.txt").exists(), "rename not undone");
    undo(&mut h, true);
    assert!(dir.join("renamed.txt").exists() && !dir.join("a.txt").exists(), "rename not redone");
    // The trash: back out of it, and in again.
    h.state_mut().start(Op::Trash { paths: vec![dir.join("b.txt")] });
    wait_jobs(&mut h);
    assert!(!dir.join("b.txt").exists());
    undo(&mut h, false);
    assert_eq!(std::fs::read_to_string(dir.join("b.txt")).unwrap(), "second", "not out of the trash");
    undo(&mut h, true);
    assert!(!dir.join("b.txt").exists(), "not trashed again");
    undo(&mut h, false);
    assert!(dir.join("b.txt").exists());
    // Copying into the folder: the copy goes; moving: it comes back.
    h.state_mut().start(Op::Copy { sources: vec![Location::Local(dir.join("b.txt"))], dest: crate::vfs::Dest::Dir(dir.join("box")), policy: crate::ops::Conflict::Rename });
    wait_jobs(&mut h);
    assert!(dir.join("box/b.txt").exists());
    undo(&mut h, false);
    assert!(!dir.join("box/b.txt").exists() && dir.join("b.txt").exists(), "copy not undone");
    h.state_mut().start(Op::Move { sources: vec![Location::Local(dir.join("renamed.txt"))], dest: crate::vfs::Dest::Dir(dir.join("box")), policy: crate::ops::Conflict::Rename });
    wait_jobs(&mut h);
    assert!(dir.join("box/renamed.txt").exists());
    undo(&mut h, false);
    assert!(dir.join("renamed.txt").exists() && !dir.join("box/renamed.txt").exists(), "move not undone");
    // A new folder, and packing.
    h.state_mut().run(Cmd::NewFolder);
    osk_type(&mut h, "fresh");
    h.state_mut().osk_submit();
    settle(&mut h);
    assert!(dir.join("fresh").is_dir());
    let opts = crate::ops::CompressOpts::new(crate::ops::ArchiveFormat::Zip);
    h.state_mut().start(Op::Compress { sources: vec![dir.join("b.txt")], out: dir.join("packed.zip"), opts });
    wait_jobs(&mut h);
    assert!(dir.join("packed.zip").exists());
    // The menu says what comes next (and does it, for the pad).
    h.state_mut().open_app_menu();
    settle(&mut h);
    let undo_label = format!("{}: {}", crate::i18n::tr("Undo"), crate::i18n::tr("Compressing"));
    shot(&mut h, "hi1-menu");
    menu_pick(&mut h, &undo_label);
    wait_jobs(&mut h);
    assert!(!dir.join("packed.zip").exists(), "packing not undone");
    undo(&mut h, false);
    assert!(!dir.join("fresh").exists(), "new folder not undone");
    undo(&mut h, true);
    assert!(dir.join("fresh").is_dir(), "new folder not redone");
    // Something new: nothing to redo after it.
    h.state_mut().start(Op::Trash { paths: vec![dir.join("fresh")] });
    wait_jobs(&mut h);
    assert!(h.state().redo_steps.is_empty());
    // A text file shown: Ctrl+Z is its own.
    at(&mut h, "b.txt");
    h.state_mut().run(Cmd::OpenInViewer);
    settle(&mut h);
    type_text(&mut h, "x");
    settle(&mut h);
    let text = |h: &Harness<'static, App>| match h.state().cur_tab().viewer.as_ref().map(|v| &v.content) {
        Some(crate::viewer::Content::Text(t)) => t.doc.text.clone(),
        _ => panic!("no text"),
    };
    assert!(text(&h).contains('x'));
    let steps = h.state().undo_steps.len();
    h.state_mut().run(Cmd::Undo);
    settle(&mut h);
    assert_eq!(text(&h), "second");
    assert_eq!(h.state().undo_steps.len(), steps, "the files' history was used");
    h.state_mut().close_viewer();
    assert!(matches!(h.state().overlay, None | Some(Overlay::Menu(_))));
}

/// Panel items: dragged from their window onto the panels, along them and
/// off them; a placed one works. Files shown in a tab of their own, which
/// back, up and the ✕ close (✕ on a document used to bring Polka down).
#[test]
#[ignore]
fn toolbar_screens() {
    use crate::app::{Cmd, Overlay};
    use crate::toolbar::{Tool, Zone};
    use egui::{Event, PointerButton, Pos2, pos2};
    use egui_kittest::kittest::Queryable;
    let _only = GLOBALS.write().unwrap_or_else(|e| e.into_inner());
    let dir = std::fs::canonicalize(std::env::var_os("POLKA_TEST_DIR").expect("POLKA_TEST_DIR")).unwrap().join("toolbar");
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("a.txt"), "text").unwrap();
    image::RgbImage::from_pixel(8, 8, image::Rgb([200, 40, 40])).save(dir.join("b.png")).unwrap();
    image::RgbImage::from_pixel(8, 8, image::Rgb([40, 40, 200])).save(dir.join("b2.png")).unwrap();
    crate::viewer::docs::fixtures::pdf(&dir.join("c.pdf"));
    let mut h = harness(dir.clone());
    let mut cfg = h.state().cfg.clone();
    cfg.dual = false;
    cfg.view = crate::config::ViewMode::List;
    cfg.toolbars = Default::default();
    h.state_mut().cfg = cfg;
    settle(&mut h);
    let drag = |h: &mut Harness<'static, App>, from: Pos2, to: Pos2| {
        h.event(Event::PointerMoved(from));
        h.step();
        h.event(Event::PointerButton { pos: from, button: PointerButton::Primary, pressed: true, modifiers: Default::default() });
        h.step();
        for k in 1..=8 {
            h.event(Event::PointerMoved(from + (to - from) * k as f32 / 8.0));
            h.step();
        }
        h.event(Event::PointerButton { pos: to, button: PointerButton::Primary, pressed: false, modifiers: Default::default() });
        settle(h);
    };
    let target = |h: &Harness<'static, App>, z: Zone| h.state().tool_targets.iter().find(|t| t.zone == z).cloned().expect("no place");
    // Settings → Window → Panel items.
    h.state_mut().run(Cmd::Settings);
    if let Some(Overlay::Settings(st)) = h.state_mut().overlay.as_mut() {
        st.go_to_row(crate::app::row::TOOLBARS);
    }
    settle(&mut h);
    press(&mut h, &[Action::Accept]);
    assert!(matches!(h.state().overlay, Some(Overlay::Toolbars)));
    settle(&mut h);
    shot(&mut h, "tb1-palette");
    // Copy onto the right of the tabs (an empty place, shown dashed); on
    // the way, room opens up where it would land.
    let from = h.get_by_label(Tool::Copy.label()).rect().center();
    let t = target(&h, Zone::TopLeft);
    let over = pos2(t.items[1].min.x + 2.0, t.area.center().y);
    let w0 = t.area.width();
    h.event(Event::PointerMoved(from));
    h.step();
    h.event(Event::PointerButton { pos: from, button: PointerButton::Primary, pressed: true, modifiers: Default::default() });
    h.step();
    for k in 1..=8 {
        h.event(Event::PointerMoved(from + (over - from) * k as f32 / 8.0));
        h.step();
    }
    settle(&mut h);
    assert!(target(&h, Zone::TopLeft).area.width() > w0 + 30.0, "no room made: {} vs {w0}", target(&h, Zone::TopLeft).area.width());
    shot(&mut h, "tb1b-room");
    let to = target(&h, Zone::TabsRight).area.center();
    for k in 1..=8 {
        h.event(Event::PointerMoved(over + (to - over) * k as f32 / 8.0));
        h.step();
    }
    h.event(Event::PointerButton { pos: to, button: PointerButton::Primary, pressed: false, modifiers: Default::default() });
    settle(&mut h);
    assert_eq!(h.state().cfg.toolbars.tabs_right, [Tool::Copy]);
    // Dual pane off the top bar: gone.
    let t = target(&h, Zone::TopRight);
    let dual = t.items[1].center();
    drag(&mut h, dual, pos2(dual.x - 200.0, 400.0));
    assert_eq!(h.state().cfg.toolbars.top_right, [Tool::Search]);
    // Back to the end of its row.
    let t = target(&h, Zone::TopLeft);
    drag(&mut h, t.items[1].center(), pos2(t.area.max.x - 4.0, t.area.center().y));
    assert_eq!(h.state().cfg.toolbars.top_left, [Tool::Sidebar, Tool::Forward, Tool::Up, Tool::Back]);
    shot(&mut h, "tb2-placed");
    press(&mut h, &[Action::Back]);
    assert!(h.state().overlay.is_none());
    // Placed, it works: Copy copies.
    let i = h.state().pane().entries.iter().position(|e| e.name == "a.txt").unwrap();
    h.state_mut().pane_mut().set_cursor(i);
    let c = target(&h, Zone::TabsRight).items[0].center();
    h.event(Event::PointerMoved(c));
    h.step();
    h.event(Event::PointerButton { pos: c, button: PointerButton::Primary, pressed: true, modifiers: Default::default() });
    h.step();
    h.event(Event::PointerButton { pos: c, button: PointerButton::Primary, pressed: false, modifiers: Default::default() });
    settle(&mut h);
    assert!(h.state().clip.is_some(), "the copy button didn't copy");
    shot(&mut h, "tb3-in-use");
    // Every file shown has a tab of its own; back closes a picture's, up a
    // text's, ✕ a document's (without bringing Polka down).
    let open = |h: &mut Harness<'static, App>, name: &str| {
        let i = h.state().pane().entries.iter().position(|e| e.name == name).unwrap();
        h.state_mut().pane_mut().set_cursor(i);
        press(h, &[Action::Accept]);
        for _ in 0..20 {
            settle(h);
        }
        assert_eq!(h.state().tabs.len(), 2, "{name}: no tab of its own");
        assert!(h.state().cur_tab().own);
    };
    open(&mut h, "b.png");
    // The mouse over it: arrows at its sides, the next picture.
    let next = h.get_by_label(crate::i18n::tr("Next")).rect().center();
    h.event(Event::PointerMoved(next));
    h.step();
    h.event(Event::PointerButton { pos: next, button: PointerButton::Primary, pressed: true, modifiers: Default::default() });
    h.step();
    h.event(Event::PointerButton { pos: next, button: PointerButton::Primary, pressed: false, modifiers: Default::default() });
    settle(&mut h);
    assert_eq!(h.state().cur_tab().viewer.as_ref().map(|v| v.name.as_str()), Some("b2.png"), "the arrow didn't go on");
    shot(&mut h, "tb4-image-arrows");
    h.state_mut().run_tool(Tool::Back);
    settle(&mut h);
    assert_eq!(h.state().tabs.len(), 1);
    open(&mut h, "a.txt");
    h.state_mut().run_tool(Tool::Up);
    settle(&mut h);
    assert_eq!(h.state().tabs.len(), 1);
    assert_eq!(h.state().pane().current().map(|e| e.name.as_str()), Some("a.txt"));
    open(&mut h, "c.pdf");
    // (The viewer's, in its header: not the hint at the foot.)
    let x = h.get_all_by_label(crate::i18n::tr("Close")).map(|n| n.rect()).find(|r| r.min.y > 50.0 && r.max.y < 300.0).expect("no ✕").center();
    h.event(Event::PointerMoved(x));
    h.step();
    h.event(Event::PointerButton { pos: x, button: PointerButton::Primary, pressed: true, modifiers: Default::default() });
    h.step();
    h.event(Event::PointerButton { pos: x, button: PointerButton::Primary, pressed: false, modifiers: Default::default() });
    settle(&mut h);
    assert_eq!(h.state().tabs.len(), 1);
    assert!(h.state().cur_tab().viewer.is_none());
    // Disk usage from its button: a tab of its own, measuring this folder;
    // closed, the tab goes.
    h.state_mut().run_tool(Tool::Usage);
    settle(&mut h);
    assert_eq!(h.state().tabs.len(), 2, "no tab of its own");
    let scanning = h.state().cur_tab().usage.as_ref().and_then(|u| match &u.state {
        crate::usage::State::Scanning(s) => Some(s.root.clone()),
        _ => u.last_root.clone(),
    });
    assert_eq!(scanning.as_deref(), Some(dir.as_path()), "not this folder");
    h.state_mut().run(Cmd::UsageClose);
    settle(&mut h);
    assert_eq!(h.state().tabs.len(), 1);
    // The terminal too: a tab of its own, the same one again, and gone with it.
    h.state_mut().run(Cmd::TermOpen(None));
    settle(&mut h);
    assert_eq!(h.state().tabs.len(), 2);
    h.state_mut().pick_tab(0);
    h.state_mut().run(Cmd::TermOpen(None));
    settle(&mut h);
    assert_eq!((h.state().tabs.len(), h.state().tab), (2, 1), "a second terminal tab");
    h.state_mut().run(Cmd::TermClose);
    settle(&mut h);
    assert_eq!(h.state().tabs.len(), 1);
    h.state_mut().cfg.toolbars = Default::default();
}

/// Sidebar places: hidden from the settings' list, put in another order
/// there (the mouse, L1 / R1) and in the sidebar itself (the mouse).
#[test]
#[ignore]
fn places_screens() {
    use crate::app::{Cmd, Overlay};
    use egui::{Event, PointerButton, Pos2, pos2};
    use egui_kittest::kittest::Queryable;
    let _only = GLOBALS.write().unwrap_or_else(|e| e.into_inner());
    let dir = std::fs::canonicalize(std::env::var_os("POLKA_TEST_DIR").expect("POLKA_TEST_DIR")).unwrap();
    let mut h = harness(dir);
    h.state_mut().cfg.side_hidden.clear();
    h.state_mut().cfg.side_order.clear();
    h.state_mut().refresh_sidebar();
    settle(&mut h);
    let drag = |h: &mut Harness<'static, App>, from: Pos2, to: Pos2| {
        h.event(Event::PointerMoved(from));
        h.step();
        h.event(Event::PointerButton { pos: from, button: PointerButton::Primary, pressed: true, modifiers: Default::default() });
        h.step();
        for k in 1..=8 {
            h.event(Event::PointerMoved(from + (to - from) * k as f32 / 8.0));
            h.step();
        }
        h.event(Event::PointerButton { pos: to, button: PointerButton::Primary, pressed: false, modifiers: Default::default() });
        settle(h);
    };
    let places = |h: &Harness<'static, App>| h.state().side_items.iter().filter(|i| i.section == "Places").map(|i| i.key()).collect::<Vec<_>>();
    let before = places(&h);
    assert!(before.contains(&"polka:terminal".to_string()));
    // In the sidebar: Terminal dragged to the top of its section.
    let at = |h: &Harness<'static, App>, key: &str| {
        let i = h.state().side_items.iter().position(|it| it.key() == key).unwrap();
        h.state().side_rects[i]
    };
    let first = at(&h, &before[0]);
    let term = at(&h, "polka:terminal");
    drag(&mut h, term.center(), pos2(first.center().x, first.min.y + 3.0));
    assert_eq!(places(&h)[0], "polka:terminal", "{:?}", places(&h));
    shot(&mut h, "pl1-sidebar-dragged");
    // The settings' list: Terminal hidden.
    h.state_mut().run(Cmd::Settings);
    if let Some(Overlay::Settings(st)) = h.state_mut().overlay.as_mut() {
        st.go_to_row(crate::app::row::PLACES);
    }
    settle(&mut h);
    press(&mut h, &[Action::Accept]);
    assert!(matches!(h.state().overlay, Some(Overlay::Places(_))));
    settle(&mut h);
    let term_label = crate::i18n::tr("Terminal");
    let row = h.get_all_by_label(term_label).map(|n| n.rect()).find(|r| r.min.x > 300.0).expect("no Terminal row").center();
    h.event(Event::PointerMoved(row));
    h.step();
    h.event(Event::PointerButton { pos: row, button: PointerButton::Primary, pressed: true, modifiers: Default::default() });
    h.step();
    h.event(Event::PointerButton { pos: row, button: PointerButton::Primary, pressed: false, modifiers: Default::default() });
    settle(&mut h);
    assert!(h.state().cfg.side_hidden.contains(&"polka:terminal".to_string()));
    assert!(!places(&h).contains(&"polka:terminal".to_string()));
    shot(&mut h, "pl2-list");
    // The mouse in the list: the last place of the section to its top.
    let rows: Vec<egui::Rect> = h.get_all_by_role(egui::accesskit::Role::CheckBox).map(|n| n.rect()).collect();
    let in_places = h.state().side_all.iter().filter(|i| i.section == "Places").count();
    let last = h.state().side_all[in_places - 1].key();
    drag(&mut h, rows[in_places - 1].center(), pos2(rows[0].center().x, rows[0].min.y + 3.0));
    assert_eq!(h.state().side_all[0].key(), last, "the list's drag didn't move it");
    shot(&mut h, "pl3-list-dragged");
    // The pad: R1 moves the place under the cursor down.
    if let Some(Overlay::Places(d)) = h.state_mut().overlay.as_mut() {
        d.cursor = 0;
    }
    let top = h.state().side_all[0].key();
    press(&mut h, &[Action::NextTab]);
    assert_eq!(h.state().side_all[1].key(), top, "R1 didn't move it");
    // ✕ on it (the cursor followed it) flips it, and back.
    let was = h.state().cfg.side_hidden.contains(&top);
    press(&mut h, &[Action::Accept]);
    assert_eq!(h.state().cfg.side_hidden.contains(&top), !was);
    press(&mut h, &[Action::Accept]);
    assert_eq!(h.state().cfg.side_hidden.contains(&top), was);
    press(&mut h, &[Action::Back]);
    assert!(h.state().overlay.is_none());
    h.state_mut().cfg.side_hidden.clear();
    h.state_mut().cfg.side_order.clear();
    h.state_mut().cfg.save();
    h.state_mut().refresh_sidebar();
}

/// A narrow window: the tabs keep off the buttons beside them (narrower,
/// then scrolled with the current one in sight); every dialog fits.
#[test]
#[ignore]
fn narrow_screens() {
    use crate::app::{Cmd, Overlay};
    use crate::toolbar::{Tool, Zone};
    let _only = GLOBALS.write().unwrap_or_else(|e| e.into_inner());
    let dir = std::fs::canonicalize(std::env::var_os("POLKA_TEST_DIR").expect("POLKA_TEST_DIR")).unwrap();
    let (w, hgt) = (560.0, 520.0);
    let mut h = harness_with(dir.clone(), [w, hgt], "-narrow");
    let mut cfg = h.state().cfg.clone();
    cfg.dual = false;
    cfg.toolbars = Default::default();
    cfg.toolbars.tabs_left = vec![Tool::NewTab];
    cfg.toolbars.tabs_right = vec![Tool::Copy, Tool::Paste];
    h.state_mut().cfg = cfg;
    settle(&mut h);
    // Many tabs: within their room, the current one shown whole.
    for _ in 0..8 {
        h.state_mut().run(Cmd::NewTab);
    }
    settle(&mut h);
    settle(&mut h);
    let room = |h: &Harness<'static, App>| {
        let t = &h.state().tool_targets;
        let l = t.iter().find(|t| t.zone == Zone::TabsLeft).unwrap().area.max.x;
        let r = t.iter().find(|t| t.zone == Zone::TabsRight).unwrap().area.min.x;
        (l, r)
    };
    let check = |h: &Harness<'static, App>, what: &str| {
        let (l, r) = room(h);
        let cur = h.state().tab_rects[h.state().tab];
        assert!(cur.min.x >= l && cur.max.x <= r, "{what}: the current tab {cur:?} outside {l}..{r}");
        for (i, t) in h.state().tab_rects.iter().enumerate() {
            let shown = t.max.x > l && t.min.x < r;
            assert!(!shown || (t.min.x > l - t.width() && t.max.x < r + t.width()), "{what}: tab {i} {t:?}");
        }
    };
    check(&h, "last tab current");
    shot(&mut h, "nw1-many-tabs");
    h.state_mut().pick_tab(0);
    settle(&mut h);
    check(&h, "first tab current");
    shot(&mut h, "nw2-first-tab");
    for i in (1..9).rev() {
        h.state_mut().run(Cmd::CloseTabAt(i));
    }
    settle(&mut h);
    // Every dialog within the window.
    let fits = |h: &mut Harness<'static, App>, what: &str| {
        for _ in 0..4 {
            settle(h);
        }
        let kind = h.state().overlay.as_ref().map(std::mem::discriminant);
        let menu = match h.state().overlay.as_ref() {
            Some(Overlay::Menu(m)) => Some((m.title.clone(), m.items.len())),
            _ => None,
        };
        let r = h.ctx.memory(|m| m.area_rect(egui::Id::new(("overlay", kind, menu)))).unwrap_or_else(|| panic!("{what}: not shown"));
        shot(h, &format!("nw-{what}"));
        assert!(r.min.x >= -1.0 && r.max.x <= w + 1.0, "{what}: {r:?} wider than the window");
        assert!(r.min.y >= -1.0 && r.max.y <= hgt + 1.0, "{what}: {r:?} taller than the window");
        h.state_mut().overlay = None;
        settle(h);
    };
    for c in 0..crate::app::SETTINGS_CATS {
        h.state_mut().run(Cmd::Settings);
        if let Some(Overlay::Settings(st)) = h.state_mut().overlay.as_mut() {
            st.cat = c;
        }
        fits(&mut h, &format!("settings-{c}"));
    }
    h.state_mut().open_app_menu();
    fits(&mut h, "app-menu");
    h.state_mut().overlay = Some(Overlay::Toolbars);
    fits(&mut h, "panel-items");
    h.state_mut().overlay = Some(Overlay::Places(crate::sidebar::PlacesDlg { cursor: 0, scrolled: None }));
    fits(&mut h, "places");
    h.state_mut().run(Cmd::Help);
    fits(&mut h, "help");
    let i = h.state().pane().entries.iter().position(|e| e.name == "note.txt").unwrap();
    h.state_mut().pane_mut().set_cursor(i);
    h.state_mut().run(Cmd::Rename);
    fits(&mut h, "rename");
    h.state_mut().run(Cmd::CompressAsk);
    fits(&mut h, "compress");
    h.state_mut().run(Cmd::Properties);
    fits(&mut h, "properties");
    h.state_mut().run(Cmd::ConvertAsk);
    for _ in 0..20 {
        settle(&mut h);
    }
    if h.state().overlay.is_some() {
        fits(&mut h, "convert");
    }
    h.state_mut().run(Cmd::NetAdd);
    fits(&mut h, "network");
    h.state_mut().run(Cmd::TagsAsk);
    fits(&mut h, "tags");
    h.state_mut().run(Cmd::IconThemes);
    fits(&mut h, "themes");
}

/// Text by finger: handles under the caret and a choice's ends drag them,
/// the magnifier shows the place; typed letters hop in (a field, the
/// editor).
#[test]
#[ignore]
fn textfx_screens() {
    use crate::app::{Cmd, Overlay, OskKey};
    use crate::touch::finger;
    use egui::{Event, Rect, TouchPhase};
    let _only = GLOBALS.write().unwrap_or_else(|e| e.into_inner());
    let dir = std::fs::canonicalize(std::env::var_os("POLKA_TEST_DIR").expect("POLKA_TEST_DIR")).unwrap().join("textfx");
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("words.txt"), "hello brave new world\nsecond line here\n").unwrap();
    let mut h = harness_with(dir.clone(), [960.0, 600.0], "");
    settle(&mut h);
    h.state_mut().cfg.lens = 1;
    h.state_mut().cfg.type_hop = true;
    let hops = |h: &Harness<'static, App>| h.ctx.data(|d| d.get_temp::<u32>(egui::Id::new("hops-drawn"))).unwrap_or(0);
    let lens = |h: &Harness<'static, App>| h.ctx.data(|d| d.get_temp::<Rect>(egui::Id::new("lens-drawn")));
    let feed = |h: &mut Harness<'static, App>, evs: Vec<Event>| {
        // egui-winit makes a mouse of the first finger too.
        let mut all = Vec::new();
        for e in evs {
            if let Event::Touch { phase, pos, .. } = &e {
                let (phase, pos) = (*phase, *pos);
                all.push(e);
                match phase {
                    TouchPhase::Start => {
                        all.push(Event::PointerMoved(pos));
                        all.push(Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed: true, modifiers: egui::Modifiers::NONE });
                    }
                    TouchPhase::Move => all.push(Event::PointerMoved(pos)),
                    _ => {
                        all.push(Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed: false, modifiers: egui::Modifiers::NONE });
                        all.push(Event::PointerGone);
                    }
                }
            }
        }
        let out = h.state_mut().touch_feed(all);
        for e in out {
            h.event(e);
        }
        h.step();
    };
    // The handles' boxes (the sidebar's edge is thin).
    let handles = |h: &Harness<'static, App>| -> Vec<Rect> {
        let mut v: Vec<Rect> = h.state().touch.grips.iter().filter(|g| g.width() > 30.0).copied().collect();
        v.sort_by(|a, b| a.min.x.total_cmp(&b.min.x));
        v
    };
    let drag = |h: &mut Harness<'static, App>, from: egui::Pos2, dx: f32, mid: &str| {
        feed(h, vec![finger(1, TouchPhase::Start, from.x, from.y)]);
        for k in 1..=6 {
            feed(h, vec![finger(1, TouchPhase::Move, from.x + dx * k as f32 / 6.0, from.y)]);
        }
        if !mid.is_empty() {
            shot(h, mid);
        }
        feed(h, vec![finger(1, TouchPhase::End, from.x + dx, from.y)]);
        for _ in 0..3 {
            feed(h, vec![]);
        }
    };
    let caret = |h: &Harness<'static, App>| match &h.state().overlay {
        Some(Overlay::Osk(k)) => (k.string(), k.caret),
        _ => panic!("no keyboard"),
    };

    // A field: letters typed hop in.
    h.state_mut().run(Cmd::NewFolder);
    settle(&mut h);
    let before = hops(&h);
    for c in "hello world".chars() {
        h.state_mut().osk_key(OskKey::Char(c));
        h.step();
    }
    assert!(hops(&h) > before, "no letter hopped");
    shot(&mut h, "fx0-hopping");
    settle(&mut h);
    // Off: none.
    h.state_mut().cfg.type_hop = false;
    let before = hops(&h);
    h.state_mut().osk_key(OskKey::Char('!'));
    h.step();
    h.step();
    assert_eq!(hops(&h), before, "hopped while off");
    h.state_mut().osk_key(OskKey::Backspace);
    h.state_mut().cfg.type_hop = true;
    settle(&mut h);
    assert!(handles(&h).is_empty(), "handles for the mouse");
    // The screen touched: a handle under the caret; dragged left, the
    // caret goes with it and the magnifier shows where.
    h.state_mut().touch.active = true;
    settle(&mut h);
    let hs = handles(&h);
    assert_eq!(hs.len(), 1, "{hs:?}");
    let (text, at) = caret(&h);
    assert_eq!((text.as_str(), at), ("hello world", 11));
    let from = hs[0].center();
    feed(&mut h, vec![finger(1, TouchPhase::Start, from.x, from.y)]);
    for k in 1..=6 {
        feed(&mut h, vec![finger(1, TouchPhase::Move, from.x - 8.0 * k as f32, from.y)]);
    }
    assert!(lens(&h).is_some(), "no magnifier");
    shot(&mut h, "fx1-caret-dragged");
    feed(&mut h, vec![finger(1, TouchPhase::End, from.x - 48.0, from.y)]);
    settle(&mut h);
    let (_, at) = caret(&h);
    assert!((5..=9).contains(&at), "caret at {at}");
    assert!(lens(&h).is_none(), "the magnifier stayed");
    // All chosen: two handles; the end's dragged left, less is chosen.
    if let Some(Overlay::Osk(k)) = h.state_mut().overlay.as_mut() {
        k.select_all = true;
    }
    settle(&mut h);
    let hs = handles(&h);
    assert_eq!(hs.len(), 2, "{hs:?}");
    drag(&mut h, hs[1].center(), -40.0, "fx2-end-dragged");
    settle(&mut h);
    let (_, at) = caret(&h);
    assert!((6..11).contains(&at), "end at {at}");
    // Magnifier off: none while dragging.
    h.state_mut().cfg.lens = 0;
    settle(&mut h);
    let hs = handles(&h);
    let from = hs[0].center();
    feed(&mut h, vec![finger(1, TouchPhase::Start, from.x, from.y)]);
    feed(&mut h, vec![finger(1, TouchPhase::Move, from.x + 20.0, from.y)]);
    feed(&mut h, vec![finger(1, TouchPhase::Move, from.x + 30.0, from.y)]);
    assert!(lens(&h).is_none(), "a magnifier while off");
    feed(&mut h, vec![finger(1, TouchPhase::End, from.x + 30.0, from.y)]);
    h.state_mut().cfg.lens = 1;
    h.state_mut().overlay = None;
    settle(&mut h);

    // The editor: a choice's handles drag its ends; letters hop.
    let i = h.state().pane().entries.iter().position(|e| e.name == "words.txt").unwrap();
    h.state_mut().pane_mut().set_cursor(i);
    press(&mut h, &[Action::Accept]);
    settle(&mut h);
    if let Some(t) = h.state_mut().text_mut() {
        t.ed.anchor = Some(6);
        t.ed.caret = 11;
    }
    h.state_mut().touch.active = true;
    settle(&mut h);
    let hs = handles(&h);
    assert_eq!(hs.len(), 2, "{hs:?}");
    shot(&mut h, "fx3-editor-chosen");
    drag(&mut h, hs[1].center(), 50.0, "fx4-editor-dragging");
    let sel = h.state_mut().text_mut().and_then(|t| t.ed.selection());
    assert!(sel.as_ref().is_some_and(|s| s.start == 6 && s.end > 13), "{sel:?}");
    let hs = handles(&h);
    drag(&mut h, hs[0].center(), -40.0, "");
    let sel = h.state_mut().text_mut().and_then(|t| t.ed.selection());
    assert!(sel.as_ref().is_some_and(|s| s.start < 4), "{sel:?}");
    // Typed in the editor: it hops.
    if let Some(t) = h.state_mut().text_mut() {
        t.ed.anchor = None;
        t.ed.caret = 5;
    }
    let before = hops(&h);
    h.state_mut().text_mut().unwrap().insert("X");
    h.step();
    assert!(hops(&h) > before, "no hop in the editor");
    shot(&mut h, "fx5-editor-hop");
    // The mouse: a drag choosing text shows the magnifier when set so.
    h.state_mut().touch.active = false;
    h.state_mut().cfg.lens = 2;
    settle(&mut h);
    // (On the first line: just above where its handle hung.)
    let start = egui::pos2(hs[0].center().x + 10.0, hs[0].min.y - 8.0);
    h.event(Event::PointerMoved(start));
    h.event(Event::PointerButton { pos: start, button: egui::PointerButton::Primary, pressed: true, modifiers: egui::Modifiers::NONE });
    h.step();
    for k in 1..=5 {
        h.event(Event::PointerMoved(start + egui::vec2(20.0 * k as f32, 0.0)));
        h.step();
    }
    assert!(lens(&h).is_some(), "no magnifier for the mouse");
    shot(&mut h, "fx6-mouse-lens");
    h.event(Event::PointerButton { pos: start + egui::vec2(100.0, 0.0), button: egui::PointerButton::Primary, pressed: false, modifiers: egui::Modifiers::NONE });
    settle(&mut h);
    h.state_mut().cfg.lens = 1;
    h.state_mut().cfg.save();
    h.state_mut().run(Cmd::CloseViewer);
    settle(&mut h);
}

/// The torrent client: a .torrent opened in the panes asks which files
/// and where, downloads them (from a local peer here), the page shows it;
/// shown in its folder, paused, removed with its files; its settings.
#[test]
#[ignore]
fn torrents_screens() {
    use crate::app::{Cmd, Overlay, OskKey};
    use crate::vfs::Location;
    let _only = GLOBALS.write().unwrap_or_else(|e| e.into_inner());
    let dir = std::fs::canonicalize(std::env::var_os("POLKA_TEST_DIR").expect("POLKA_TEST_DIR")).unwrap().join("torrents");
    let _ = std::fs::remove_dir_all(&dir);
    let src = dir.join("seed/Holiday photos");
    std::fs::create_dir_all(&src).unwrap();
    let a: Vec<u8> = (0..400_000u32).map(|i| (i * 13 % 251) as u8).collect();
    std::fs::write(src.join("beach.jpg"), &a).unwrap();
    std::fs::write(src.join("notes.txt"), vec![b'n'; 40_000]).unwrap();
    std::fs::create_dir_all(src.join("extra")).unwrap();
    // (A long name: it stays within its tile.)
    std::fs::write(src.join("extra/Evening on the beach, the whole family together at last.txt"), vec![b'a'; 20_000]).unwrap();
    std::fs::write(src.join("extra/b.txt"), vec![b'b'; 20_000]).unwrap();
    std::fs::create_dir_all(dir.join("files")).unwrap();
    // The other side shares them.
    let rt = tokio::runtime::Runtime::new().unwrap();
    let (seeder, addr) = rt.block_on(async {
        let opts = librqbit::SessionOptions {
            dht: None,
            disable_trackers: true,
            disable_local_service_discovery: true,
            listen: Some(librqbit::ListenerOptions { listen_addr: ([127, 0, 0, 1], 0).into(), enable_upnp_port_forwarding: false, ..Default::default() }),
            ..Default::default()
        };
        let s = librqbit::Session::new_with_opts(dir.join("seed"), opts).await.unwrap();
        let (t, h) = s.create_and_serve_torrent(&src, librqbit::CreateTorrentOptions { name: None, trackers: vec![], piece_length: Some(16384) }).await.unwrap();
        h.wait_until_initialized().await.unwrap();
        std::fs::write(dir.join("files/Holiday photos.torrent"), t.as_bytes().unwrap()).unwrap();
        let addr = s.listen_addr().unwrap();
        (s, addr)
    });
    // SAFETY: tests holding GLOBALS for writing run alone.
    unsafe {
        std::env::set_var("POLKA_TORRENT_LOCAL", "1");
        std::env::set_var("POLKA_TORRENT_DATA", dir.join("data"));
        std::env::set_var("POLKA_TORRENT_PEERS", addr.to_string());
    }
    let mut h = harness_with(dir.join("files"), [1000.0, 640.0], "");
    settle(&mut h);
    let saved = h.state().cfg.torrent.clone();
    h.state_mut().cfg.torrent = crate::config::TorrentPrefs { folder: Some(dir.join("dl")), ..Default::default() };
    h.state_mut().refresh_sidebar();
    assert!(h.state().side_items.iter().any(|it| it.torrents), "no Torrents in the sidebar");
    // Opened: which files, where.
    let i = h.state().pane().entries.iter().position(|e| e.name == "Holiday photos.torrent").unwrap();
    h.state_mut().pane_mut().set_cursor(i);
    press(&mut h, &[Action::Accept]);
    assert!(matches!(h.state().overlay, Some(Overlay::TorrentAdd(_))), "no window to add it");
    for _ in 0..100 {
        settle(&mut h);
        if matches!(&h.state().overlay, Some(Overlay::TorrentAdd(d)) if d.ready() || d.error.is_some()) {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(50));
    }
    let names = match &h.state().overlay {
        Some(Overlay::TorrentAdd(d)) => {
            assert!(d.error.is_none(), "{:?}", d.error);
            assert_eq!(d.name, "Holiday photos");
            d.files.iter().map(|f| f.0.clone()).collect::<Vec<_>>()
        }
        _ => panic!("the window went"),
    };
    // Offered: the downloads folder, and the one the panes show.
    assert!(matches!(&h.state().overlay, Some(Overlay::TorrentAdd(d)) if d.dests.len() == 2 && d.dests[0] == dir.join("dl")));
    // ✕ on where it goes: a folder of one's own, typed.
    press(&mut h, &[Action::Accept]);
    assert!(matches!(&h.state().overlay, Some(Overlay::Osk(_))), "no field for the folder");
    if let Some(Overlay::Osk(k)) = h.state_mut().overlay.as_mut() {
        k.text = dir.join("chosen").to_string_lossy().chars().collect();
        k.caret = k.text.len();
    }
    h.state_mut().osk_submit();
    assert!(matches!(&h.state().overlay, Some(Overlay::TorrentAdd(d)) if d.dest_folder() == dir.join("chosen")), "not chosen");
    settle(&mut h);
    use crate::torrents::{Node, Ticked};
    let add = |h: &Harness<'static, App>| match &h.state().overlay {
        Some(Overlay::TorrentAdd(d)) => (d.listing(), d.cursor, d.dir.clone(), d.dir_state("extra").0, d.chosen().0),
        _ => panic!("the window went"),
    };
    // Its folder first, then its files.
    let notes = names.iter().position(|n| n == "notes.txt").unwrap();
    let list = add(&h).0;
    assert_eq!(list[0], Node::Dir("extra".into(), "extra".into()));
    assert_eq!(list.len(), 3, "{list:?}");
    // ↓ into the tiles: on the folder; □ takes all of it out.
    press(&mut h, &[Action::Down, Action::Select]);
    assert_eq!(add(&h).3, Ticked::None);
    // ✕ opens it: up, and its two files; one back in: the folder's "some".
    press(&mut h, &[Action::Accept]);
    let (list, cursor, inside, ..) = add(&h);
    assert_eq!((list.len(), cursor, inside.as_str()), (3, 1, "extra"));
    assert_eq!(list[0], Node::Up);
    press(&mut h, &[Action::Right, Action::Accept]);
    assert_eq!(add(&h).3, Ticked::Some);
    settle(&mut h);
    shot(&mut h, "tr0-folder");
    // ○ up again (on the folder); its tick clicked: all in, then out.
    press(&mut h, &[Action::Back]);
    assert_eq!((add(&h).1, add(&h).2.as_str()), (1, ""));
    press(&mut h, &[Action::Select]);
    assert_eq!(add(&h).3, Ticked::All);
    press(&mut h, &[Action::Select]);
    assert_eq!(add(&h).3, Ticked::None);
    // The notes not wanted: → to them, ✕.
    let at = add(&h).0.iter().position(|n| *n == Node::File(notes)).unwrap() + 1;
    for _ in 1..at {
        press(&mut h, &[Action::Right]);
    }
    press(&mut h, &[Action::Accept]);
    assert!(matches!(&h.state().overlay, Some(Overlay::TorrentAdd(d)) if !d.files[notes].2 && d.chosen().0 == 1));
    // ↑ from the first line: back on where it goes; ◀ ▶ through the places.
    press(&mut h, &[Action::Up]);
    assert!(matches!(&h.state().overlay, Some(Overlay::TorrentAdd(d)) if d.cursor == 0));
    press(&mut h, &[Action::Right]);
    assert!(matches!(&h.state().overlay, Some(Overlay::TorrentAdd(d)) if d.dest == 0));
    press(&mut h, &[Action::Left]);
    assert!(matches!(&h.state().overlay, Some(Overlay::TorrentAdd(d)) if d.dest_folder() == dir.join("chosen")));
    settle(&mut h);
    shot(&mut h, "tr0-add");
    // Slowly (to see it under way): ≡, downloading, the page shows it.
    h.state_mut().cfg.torrent.down = 128;
    press(&mut h, &[Action::Menu]);
    assert!(h.state().overlay.is_none());
    assert!(h.state().torrents_shown(), "no page");
    let first = dir.join("chosen/Holiday photos");
    let progress = |h: &Harness<'static, App>, p: &std::path::Path| -> Option<f32> {
        h.ctx.data(|d| d.get_temp::<std::sync::Arc<std::collections::HashMap<PathBuf, f32>>>(egui::Id::new("torrent-progress"))).and_then(|m| m.get(p).copied())
    };
    let mut under_way = false;
    for _ in 0..200 {
        settle(&mut h);
        if progress(&h, &first).is_some_and(|f| f > 0.0 && f < 1.0) {
            under_way = true;
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(30));
    }
    assert!(under_way, "no progress under way: {:?}", h.state().torrent_items());
    // In the panes: how far along, on the folder and on the file.
    let cfg = h.state().cfg.clone();
    let t = h.state().tab;
    h.state_mut().tabs[t].hide_pages();
    h.state_mut().pane_mut().navigate(Location::Local(dir.join("chosen")), None, &cfg);
    settle(&mut h);
    shot(&mut h, "tr1-progress");
    // (Shown on the file too; at 128 KiB/s it may already be whole. Under a
    // loaded full run the whole torrent may be done by now: no figures then.)
    let all_done = h.state().torrent_items().iter().all(|t| t.finished());
    assert!(progress(&h, &first.join("beach.jpg")).is_some() || all_done, "{:?}", h.state().torrent_items());
    // Moved elsewhere in Polka meanwhile: it goes on there.
    std::fs::create_dir_all(dir.join("moved")).unwrap();
    h.state_mut().start(crate::ops::Op::Move { sources: vec![Location::Local(first.clone())], dest: crate::vfs::Dest::Dir(dir.join("moved")), policy: crate::ops::Conflict::Rename });
    h.state_mut().cfg.torrent.down = 0;
    let got = dir.join("moved/Holiday photos");
    let mut done = false;
    for _ in 0..300 {
        settle(&mut h);
        if h.state().torrent_items().first().is_some_and(|t| t.finished() && t.folder == got) {
            done = true;
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(50));
    }
    assert!(done, "not downloaded where it went: {:?}", h.state().torrent_items());
    assert!(!first.exists(), "left behind");
    assert_eq!(std::fs::read(got.join("beach.jpg")).unwrap(), a);
    assert!(progress(&h, &got).is_none(), "still shown as under way");
    h.state_mut().open_torrents();
    settle(&mut h);
    shot(&mut h, "tr1-page");
    assert!(h.state().toast.as_ref().is_some_and(|t| t.0.contains("Holiday photos")), "not said: {:?}", h.state().toast);
    // ✕ on it: paused (it was sharing); again: going on.
    press(&mut h, &[Action::Accept]);
    let mut paused = false;
    for _ in 0..40 {
        settle(&mut h);
        if h.state().torrent_items().first().is_some_and(|t| matches!(t.state, crate::torrents::State::Done | crate::torrents::State::Paused)) {
            paused = true;
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(50));
    }
    assert!(paused, "{:?}", h.state().torrent_items());
    // △: its actions.
    press(&mut h, &[Action::Actions]);
    assert!(matches!(&h.state().overlay, Some(Overlay::Menu(m)) if m.items.len() >= 5));
    shot(&mut h, "tr2-menu");
    h.state_mut().overlay = None;
    // Shown in its folder.
    h.state_mut().run(Cmd::TorrentReveal(0));
    assert!(!h.state().torrents_shown());
    assert_eq!(h.state().pane().loc, Location::Local(got.clone()));
    // Back on the page (its sidebar entry); a magnet link that isn't one.
    h.state_mut().run(Cmd::TorrentsOpen);
    assert!(h.state().torrents_shown());
    h.state_mut().run(Cmd::TorrentMagnet);
    for c in "nonsense".chars() {
        h.state_mut().osk_key(OskKey::Char(c));
    }
    h.state_mut().osk_submit();
    assert!(h.state().toast.as_ref().is_some_and(|t| t.1), "no complaint");
    // Removed with its files.
    h.state_mut().run(Cmd::TorrentRemove(0, true));
    for _ in 0..40 {
        settle(&mut h);
        if h.state().torrent_items().is_empty() {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(50));
    }
    assert!(h.state().torrent_items().is_empty());
    assert!(!got.join("beach.jpg").exists(), "its files stayed");
    settle(&mut h);
    shot(&mut h, "tr3-empty");
    // The settings: a category of their own; limits step.
    h.state_mut().run(Cmd::Settings);
    if let Some(Overlay::Settings(st)) = h.state_mut().overlay.as_mut() {
        st.go_to_row(crate::app::row::T_DOWN);
    }
    press(&mut h, &[Action::Right]);
    assert_eq!(h.state().cfg.torrent.down, 128);
    settle(&mut h);
    shot(&mut h, "tr4-settings");
    press(&mut h, &[Action::Left]);
    assert_eq!(h.state().cfg.torrent.down, 0);
    // How many at a time, and the connections of each.
    for (row, get) in [(crate::app::row::T_ONCE, (|t| t.at_once) as fn(&crate::config::TorrentPrefs) -> u32), (crate::app::row::T_CONN, |t| t.connections)] {
        if let Some(Overlay::Settings(st)) = h.state_mut().overlay.as_mut() {
            st.go_to_row(row);
        }
        let was = get(&h.state().cfg.torrent);
        press(&mut h, &[Action::Right]);
        assert!(get(&h.state().cfg.torrent) > was);
        press(&mut h, &[Action::Left]);
        assert_eq!(get(&h.state().cfg.torrent), was);
    }
    settle(&mut h);
    shot(&mut h, "tr5-limits");
    // Off: no page, no sidebar entry; .torrent files go elsewhere.
    if let Some(Overlay::Settings(st)) = h.state_mut().overlay.as_mut() {
        st.go_to_row(crate::app::row::T_ON);
    }
    press(&mut h, &[Action::Accept]);
    assert!(!h.state().cfg.torrent.enabled && h.state().torrents.is_none());
    assert!(!h.state().side_items.iter().any(|it| it.torrents));
    h.state_mut().overlay = None;
    h.state_mut().cfg.torrent = saved;
    h.state_mut().cfg.save();
    drop(h);
    drop(seeder);
    unsafe {
        std::env::remove_var("POLKA_TORRENT_LOCAL");
        std::env::remove_var("POLKA_TORRENT_DATA");
        std::env::remove_var("POLKA_TORRENT_PEERS");
    }
}

/// Menus as set: the pad's in the middle; the mouse's compact beside the
/// item (or where it was clicked); a finger's the same with big items;
/// "as what opened them" picks one of those.
#[test]
#[ignore]
fn menu_style_screens() {
    use crate::app::{MenuStyle, Overlay};
    use crate::i18n::tr;
    use egui_kittest::kittest::Queryable;
    let _only = GLOBALS.write().unwrap_or_else(|e| e.into_inner());
    let dir = std::fs::canonicalize(std::env::var_os("POLKA_TEST_DIR").expect("POLKA_TEST_DIR")).unwrap().join("menustyle");
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    for i in 0..8 {
        std::fs::write(dir.join(format!("file{i}.txt")), "x").unwrap();
    }
    let mut h = harness_with(dir.clone(), [1000.0, 640.0], "");
    let mut cfg = h.state().cfg.clone();
    cfg.view = crate::config::ViewMode::List;
    cfg.dual = false;
    h.state_mut().cfg = cfg;
    settle(&mut h);
    let place = |h: &Harness<'static, App>| match &h.state().overlay {
        Some(Overlay::Menu(m)) => m.place,
        _ => panic!("no menu"),
    };
    let item = |h: &Harness<'static, App>| h.get_by_label(tr("Rename")).rect();
    // The menu's first item.
    let first = |h: &Harness<'static, App>| {
        let label = match &h.state().overlay {
            Some(Overlay::Menu(m)) => m.items[0].label.clone(),
            _ => panic!("no menu"),
        };
        h.get_by_label(&label).rect()
    };
    let row = |h: &Harness<'static, App>, name: &str| {
        let p = h.state().pane();
        let i = p.entries.iter().position(|e| e.name == name).unwrap();
        p.drawn.iter().find(|d| d.0 == i).unwrap().2
    };
    let pick = |h: &mut Harness<'static, App>, name: &str| {
        let i = h.state().pane().entries.iter().position(|e| e.name == name).unwrap();
        h.state_mut().pane_mut().set_cursor(i);
        settle(h);
    };
    // The mouse's, opened by △: compact, by the item.
    h.state_mut().cfg.menu_style = 2;
    pick(&mut h, "file3.txt");
    press(&mut h, &[Action::Actions]);
    settle(&mut h);
    let (style, at) = place(&h).unwrap();
    assert_eq!(style, MenuStyle::Mouse);
    let r = row(&h, "file3.txt");
    let at = at.expect("not by its item");
    assert!((at.max.y - r.max.y).abs() < 8.0 && at.min.x < r.min.x + 60.0, "{at:?} vs {r:?}");
    let it = item(&h);
    assert!((it.height() - 26.0).abs() < 1.0, "{it:?}");
    let f = first(&h);
    assert!(f.min.y > r.max.y && f.min.y < r.max.y + 40.0 && (f.min.x - at.min.x).abs() < 20.0, "not by it: {f:?}");
    shot(&mut h, "ms0-mouse");
    // A click on an item runs it (here: none; just away to close).
    h.state_mut().overlay = None;
    // The finger's: big items.
    h.state_mut().cfg.menu_style = 3;
    press(&mut h, &[Action::Actions]);
    settle(&mut h);
    assert_eq!(place(&h).unwrap().0, MenuStyle::Touch);
    assert!((item(&h).height() - 44.0).abs() < 1.0);
    shot(&mut h, "ms1-touch");
    h.state_mut().overlay = None;
    // The pad's: in the middle, as before.
    h.state_mut().cfg.menu_style = 1;
    press(&mut h, &[Action::Actions]);
    settle(&mut h);
    assert_eq!(place(&h).unwrap().0, MenuStyle::Pad);
    let it = item(&h);
    assert!((it.center().x - 500.0).abs() < 80.0 && (it.height() - 34.0).abs() < 1.0, "{it:?}");
    shot(&mut h, "ms2-pad");
    h.state_mut().overlay = None;
    // As what opened it: a right click, where it was clicked, compact.
    h.state_mut().cfg.menu_style = 0;
    h.state_mut().pad_active = false;
    let p = row(&h, "file6.txt").center();
    h.event(egui::Event::PointerMoved(p));
    h.step();
    h.event(egui::Event::PointerButton { pos: p, button: egui::PointerButton::Secondary, pressed: true, modifiers: egui::Modifiers::NONE });
    h.event(egui::Event::PointerButton { pos: p, button: egui::PointerButton::Secondary, pressed: false, modifiers: egui::Modifiers::NONE });
    h.step();
    settle(&mut h);
    let (style, at) = place(&h).unwrap();
    assert_eq!(style, MenuStyle::Mouse);
    assert!(at.is_some_and(|a| a.min.distance(p) < 2.0), "{at:?} vs {p:?}");
    // (Taller than the room either side: kept on the screen.)
    let last = h.get_by_label(tr("Properties")).rect();
    assert!(last.max.y <= 640.0 && first(&h).min.y >= 0.0 && (first(&h).min.x - p.x).abs() < 12.0, "{last:?} vs {p:?}");
    shot(&mut h, "ms3-right-click");
    // A click on one of its items runs it: Rename's keyboard.
    h.get_by_label(tr("Rename")).click();
    settle(&mut h);
    assert!(matches!(h.state().overlay, Some(Overlay::Osk(_))), "the item didn't run");
    h.state_mut().overlay = None;
    // Tiles: a right click on the empty space past them gives Polka's own
    // menu (as the menu button does) where it was clicked, on a tile its
    // own actions.
    h.state_mut().cfg.view = crate::config::ViewMode::Grid;
    settle(&mut h);
    let right = |h: &mut Harness<'static, App>, p: egui::Pos2| {
        h.event(egui::Event::PointerMoved(p));
        h.step();
        h.event(egui::Event::PointerButton { pos: p, button: egui::PointerButton::Secondary, pressed: true, modifiers: egui::Modifiers::NONE });
        h.event(egui::Event::PointerButton { pos: p, button: egui::PointerButton::Secondary, pressed: false, modifiers: egui::Modifiers::NONE });
        h.step();
        settle(h);
    };
    let low = h.state().pane().drawn.iter().map(|d| d.2.max.y).fold(0.0, f32::max);
    let p = egui::pos2(500.0, low + 40.0);
    right(&mut h, p);
    let (title, labels) = match &h.state().overlay {
        Some(Overlay::Menu(m)) => (m.title.clone(), m.items.iter().map(|i| i.label.clone()).collect::<Vec<_>>()),
        _ => panic!("no menu on the empty space"),
    };
    assert_eq!(title, "Polka");
    assert!(labels.iter().any(|l| l == tr("New folder")) && labels.iter().any(|l| l == tr("Settings…")), "{labels:?}");
    assert!(place(&h).unwrap().1.is_some_and(|a| a.min.distance(p) < 2.0));
    shot(&mut h, "ms5-grid-empty");
    h.state_mut().overlay = None;
    settle(&mut h);
    let p = row(&h, "file2.txt").center();
    right(&mut h, p);
    match &h.state().overlay {
        Some(Overlay::Menu(m)) => assert!(m.title != "Polka" && m.items.iter().any(|i| i.label == tr("Rename")), "{}", m.title),
        _ => panic!("no menu on the tile"),
    }
    h.state_mut().overlay = None;
    h.state_mut().cfg.view = crate::config::ViewMode::List;
    settle(&mut h);
    // Near the window's foot: kept on the screen.
    h.state_mut().cfg.menu_style = 2;
    let p = egui::pos2(900.0, 600.0);
    h.state_mut().overlay = Some(Overlay::Menu(crate::app::Menu { place: Some((MenuStyle::Mouse, Some(egui::Rect::from_min_size(p, egui::Vec2::ZERO)))), ..crate::app::Menu::new("x", (0..8).map(|i| crate::app::item(&format!("item {i}"), crate::app::Cmd::SelectAll)).collect()) }));
    settle(&mut h);
    // Near the foot: it opens upwards, ending where it was asked.
    let last = h.get_by_label("item 7").rect();
    assert!(last.max.y < p.y && last.max.y > p.y - 30.0 && last.max.x <= 1000.0, "not above it: {last:?}");
    shot(&mut h, "ms4-upwards");
    h.state_mut().overlay = None;
    // The pad in use, as what opened it: the pad's.
    h.state_mut().cfg.menu_style = 0;
    h.state_mut().pad_active = true;
    press(&mut h, &[Action::Actions]);
    settle(&mut h);
    assert_eq!(place(&h).unwrap().0, MenuStyle::Pad);
    h.state_mut().overlay = None;
    // The setting steps round.
    h.state_mut().settings_step(crate::app::row::MENU_STYLE, 1.0);
    assert_eq!(h.state().cfg.menu_style, 1);
    h.state_mut().settings_step(crate::app::row::MENU_STYLE, -1.0);
    h.state_mut().settings_step(crate::app::row::MENU_STYLE, -1.0);
    assert_eq!(h.state().cfg.menu_style, 3);
    h.state_mut().cfg.menu_style = 0;
    h.state_mut().cfg.save();
}

/// The text editor and the keys after the terminal: Esc held out of it
/// leaves the focus on the sidebar, yet the editor's tab, brought back,
/// takes Ctrl+V (not the files' paste). A right click in the text: the
/// usual menu beside it, greyed where nothing can be done.
#[test]
#[ignore]
fn editor_paste_menu_screens() {
    use crate::app::{Cmd, Focus, Overlay};
    use egui::{Event, Key, Modifiers, PointerButton};
    let _only = GLOBALS.write().unwrap_or_else(|e| e.into_inner());
    let dir = std::fs::canonicalize(std::env::var_os("POLKA_TEST_DIR").expect("POLKA_TEST_DIR")).unwrap().join("pasteterm");
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("doc.txt"), "hello world").unwrap();
    let mut h = harness(dir.clone());
    h.state_mut().cfg.dual = false;
    // (Beside the click, as for the mouse.)
    h.state_mut().cfg.menu_style = 2;
    settle(&mut h);
    let key = |h: &mut Harness<'static, App>, k: Key, m: Modifiers| {
        h.event(Event::Key { key: k, physical_key: None, pressed: true, repeat: false, modifiers: m });
        h.event(Event::Key { key: k, physical_key: None, pressed: false, repeat: false, modifiers: m });
        h.step();
    };
    let text = |h: &Harness<'static, App>| match h.state().cur_tab().viewer.as_ref().map(|v| &v.content) {
        Some(crate::viewer::Content::Text(t)) => t.doc.text.clone(),
        _ => "<no editor>".into(),
    };
    press(&mut h, &[Action::Accept]);
    let editor = h.state().tab;
    assert_eq!(text(&h), "hello world");
    h.event(Event::Paste("A".into()));
    settle(&mut h);
    assert_eq!(text(&h), "Ahello world");
    // The terminal, left with Esc held: the sidebar has the focus.
    h.state_mut().run(Cmd::TermOpen(Some(dir.clone())));
    settle(&mut h);
    h.state_mut().focus = Focus::Panes;
    h.event(Event::Key { key: Key::Escape, physical_key: None, pressed: true, repeat: false, modifiers: Modifiers::NONE });
    for _ in 0..20 {
        h.step();
        std::thread::sleep(std::time::Duration::from_millis(60));
    }
    h.event(Event::Key { key: Key::Escape, physical_key: None, pressed: false, repeat: false, modifiers: Modifiers::NONE });
    settle(&mut h);
    assert!(h.state().focus == Focus::Sidebar);
    key(&mut h, Key::ArrowLeft, Modifiers::COMMAND);
    settle(&mut h);
    assert_eq!(h.state().tab, editor);
    assert!(h.state().focus == Focus::Panes, "the editor's tab didn't take the keys");
    h.state_mut().text_clip = Some("B".into());
    insert(&mut h, Modifiers::SHIFT);
    settle(&mut h);
    assert_eq!(text(&h), "ABhello world", "pasted elsewhere");
    // Nothing from the system's clipboard: what was copied here.
    h.state_mut().text_clip = Some("C".into());
    h.event(Event::Paste(String::new()));
    settle(&mut h);
    assert_eq!(text(&h), "ABChello world");
    // A click into the text takes the keys from the sidebar too.
    h.state_mut().focus = Focus::Sidebar;
    let area = h.ctx.content_rect();
    let p = egui::pos2(area.center().x, area.min.y + 160.0);
    let click = |h: &mut Harness<'static, App>, b: PointerButton| {
        h.event(Event::PointerMoved(p));
        h.event(Event::PointerButton { pos: p, button: b, pressed: true, modifiers: Modifiers::NONE });
        h.step();
        h.event(Event::PointerButton { pos: p, button: b, pressed: false, modifiers: Modifiers::NONE });
        h.step();
        settle(h);
    };
    click(&mut h, PointerButton::Primary);
    assert!(h.state().focus == Focus::Panes, "a click didn't take the keys");
    // The right click's menu: nothing chosen, so no cut, copy, delete.
    let menu = |h: &Harness<'static, App>| match &h.state().overlay {
        Some(Overlay::Menu(m)) => m.items.iter().map(|i| (i.label.clone(), i.enabled)).collect::<Vec<_>>(),
        _ => Vec::new(),
    };
    click(&mut h, PointerButton::Secondary);
    let tr = crate::i18n::tr;
    assert_eq!(
        menu(&h),
        [(tr("Undo"), true), (tr("Redo"), false), (tr("Cut"), false), (tr("Copy"), false), (tr("Paste"), true), (tr("Delete"), false), (tr("Select all"), true), (tr("Find…"), true)]
            .map(|(l, e)| (l.to_string(), e))
    );
    let placed = match &h.state().overlay {
        Some(Overlay::Menu(m)) => m.place,
        _ => None,
    };
    assert!(placed.and_then(|p| p.1).is_some(), "not beside the click: {placed:?}");
    shot(&mut h, "ed-menu");
    // Right-clicked again elsewhere: that menu goes, one opens there.
    let p2 = p + egui::vec2(-200.0, 60.0);
    h.event(Event::PointerMoved(p2));
    h.event(Event::PointerButton { pos: p2, button: PointerButton::Secondary, pressed: true, modifiers: Modifiers::NONE });
    h.step();
    h.event(Event::PointerButton { pos: p2, button: PointerButton::Secondary, pressed: false, modifiers: Modifiers::NONE });
    h.step();
    for _ in 0..3 {
        let evs = std::mem::take(&mut h.state_mut().dnd_inject);
        for e in evs {
            h.event(e);
        }
        h.step();
    }
    settle(&mut h);
    let placed = match &h.state().overlay {
        Some(Overlay::Menu(m)) => m.place.and_then(|p| p.1),
        _ => None,
    };
    assert_eq!(placed.map(|r| r.min), Some(p2), "no menu where clicked again");
    shot(&mut h, "ed-menu-again");
    menu_pick(&mut h, tr("Select all"));
    // Chosen: cut it out, then the menu pastes it back.
    click(&mut h, PointerButton::Secondary);
    assert!(menu(&h).iter().all(|(l, e)| *e == (l != tr("Redo"))), "{:?}", menu(&h));
    shot(&mut h, "ed-menu-selected");
    menu_pick(&mut h, tr("Cut"));
    assert_eq!(text(&h), "");
    assert_eq!(h.state().text_clip.as_deref(), Some("ABChello world"));
    h.state_mut().sys_clip = None;
    click(&mut h, PointerButton::Secondary);
    menu_pick(&mut h, tr("Paste"));
    assert_eq!(text(&h), "ABChello world");
    click(&mut h, PointerButton::Secondary);
    menu_pick(&mut h, tr("Undo"));
    assert_eq!(text(&h), "");
}

#[test]
#[ignore]
/// Disk usage opened from the toolbar, closed by its own ✕ (with the mouse):
/// its tab goes, nothing falls over.
fn usage_close_screens() {
    let _only = GLOBALS.write().unwrap_or_else(|e| e.into_inner());
    let dir = std::fs::canonicalize(std::env::var_os("POLKA_TEST_DIR").expect("POLKA_TEST_DIR")).unwrap().join("usageclose");
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("a/b")).unwrap();
    std::fs::write(dir.join("a/b/f.bin"), vec![0u8; 100000]).unwrap();
    let mut h = harness(dir.clone());
    h.state_mut().cfg.dual = false;
    settle(&mut h);
    h.state_mut().pad_active = false;
    h.state_mut().run_tool(crate::toolbar::Tool::Usage);
    for _ in 0..10 {
        settle(&mut h);
    }
    assert_eq!(h.state().tabs.len(), 2);
    assert!(h.state().cur_tab().usage.is_some());
    let p = egui::pos2(1076.0, 115.0);
    h.event(egui::Event::PointerMoved(p));
    h.step();
    h.event(egui::Event::PointerButton { pos: p, button: egui::PointerButton::Primary, pressed: true, modifiers: Default::default() });
    h.step();
    h.event(egui::Event::PointerButton { pos: p, button: egui::PointerButton::Primary, pressed: false, modifiers: Default::default() });
    h.step();
    for _ in 0..5 {
        settle(&mut h);
    }
    assert_eq!(h.state().tabs.len(), 1, "its tab stayed");
    assert!(h.state().cur_tab().usage.is_none());
}

/// Properties: a folder's size, its space on the disk and what's in it
/// (counted on another thread); several chosen: the sum, then each one.
#[test]
#[ignore]
fn props_screens() {
    use crate::app::{Cmd, Overlay};
    use egui_kittest::kittest::Queryable;
    use std::sync::atomic::Ordering::Relaxed;
    let _only = GLOBALS.write().unwrap_or_else(|e| e.into_inner());
    let dir = std::fs::canonicalize(std::env::var_os("POLKA_TEST_DIR").expect("POLKA_TEST_DIR")).unwrap().join("props");
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("box/inner/deep")).unwrap();
    std::fs::write(dir.join("box/a.bin"), vec![1u8; 5000]).unwrap();
    std::fs::write(dir.join("box/inner/b.bin"), vec![2u8; 3000]).unwrap();
    std::fs::write(dir.join("box/inner/deep/c.txt"), "hello").unwrap();
    // (A hard link counts once.)
    std::fs::hard_link(dir.join("box/a.bin"), dir.join("box/inner/a-link.bin")).unwrap();
    std::fs::write(dir.join("note.txt"), "twelve bytes").unwrap();
    let mut h = harness(dir.clone());
    h.state_mut().cfg.dual = false;
    settle(&mut h);
    let wait = |h: &mut Harness<'static, App>| {
        for _ in 0..100 {
            settle(h);
            if matches!(&h.state().overlay, Some(Overlay::Props(p)) if p.total.done.load(Relaxed)) {
                break;
            }
        }
    };
    let i = h.state().pane().entries.iter().position(|e| e.name == "box").unwrap();
    h.state_mut().pane_mut().set_cursor(i);
    h.state_mut().run(Cmd::Properties);
    wait(&mut h);
    {
        let Some(Overlay::Props(p)) = &h.state().overlay else { panic!("no properties") };
        assert!(p.is_dir && p.items.is_empty());
        assert_eq!(p.total.size.load(Relaxed), 8005);
        assert_eq!((p.total.files.load(Relaxed), p.total.dirs.load(Relaxed)), (3, 2));
        assert!(p.total.disk.load(Relaxed) >= 8005, "on disk {}", p.total.disk.load(Relaxed));
    }
    assert!(h.query_by_label_contains(&crate::i18n::trn("%n files", 3)).is_some(), "contents not shown");
    shot(&mut h, "pr0-folder");
    h.state_mut().overlay = None;
    // Both: the sum, then each.
    h.state_mut().pane_mut().selected.insert("box".into());
    h.state_mut().pane_mut().selected.insert("note.txt".into());
    h.state_mut().run(Cmd::Properties);
    wait(&mut h);
    {
        let Some(Overlay::Props(p)) = &h.state().overlay else { panic!("no properties") };
        assert_eq!(p.items.len(), 2);
        assert_eq!(p.total.size.load(Relaxed), 8017);
        let note = p.items.iter().find(|it| it.name == "note.txt").unwrap();
        assert_eq!(note.m.size.load(Relaxed), 12);
        let b = p.items.iter().find(|it| it.name == "box").unwrap();
        assert_eq!(b.m.files.load(Relaxed), 3);
    }
    assert!(h.query_by_label_contains("note.txt").is_some());
    shot(&mut h, "pr1-several");
}

/// Dual mode: the other pane's address folded by itself (as set), the
/// line between the panes dragged to share the width, and pulled up to a
/// wall, the pane there goes and the other stays alone, with the keys.
#[test]
#[ignore]
fn dual_split_screens() {
    use crate::app::{Cmd, Focus};
    use crate::vfs::Location;
    use egui::{Event, PointerButton, Pos2, pos2};
    let _only = GLOBALS.write().unwrap_or_else(|e| e.into_inner());
    let dir = std::fs::canonicalize(std::env::var_os("POLKA_TEST_DIR").expect("POLKA_TEST_DIR")).unwrap();
    let mut h = harness_with(dir.clone(), [1100.0, 640.0], "");
    if !h.state().cfg.dual {
        h.state_mut().run(Cmd::ToggleDual);
    }
    h.state_mut().cfg.fold_other_addr = false;
    h.state_mut().cfg.dual_split = 0.5;
    let cfg = h.state().cfg.clone();
    h.state_mut().pane_at_mut(1).navigate(Location::Local(dir.join("folder")), None, &cfg);
    h.state_mut().set_side(0);
    // (The mouse away from the address bar.)
    h.event(Event::PointerMoved(pos2(600.0, 400.0)));
    settle(&mut h);
    let widths = |h: &Harness<'static, App>| {
        let r = &h.state().addr_rects;
        (r[0].1.width(), r[1].1.width())
    };
    // (Split where the panes split.)
    let r = h.state().addr_rects.clone();
    let line = h.state().divider_x.unwrap();
    assert!((r[0].1.max.x + 4.0 - line).abs() < 6.0 && (r[1].1.min.x - 4.0 - line).abs() < 6.0, "not at the line {line}: {r:?}");
    // Set: only the active side's is wide; the other side active, the
    // other way round.
    h.state_mut().settings_step(crate::app::row::FOLD_ADDR, 0.0);
    assert!(h.state().cfg.fold_other_addr);
    settle(&mut h);
    let (a, b) = widths(&h);
    assert!(a > 300.0 && b < 64.0, "left not wide alone: {a} {b}");
    shot(&mut h, "ds1-folded-right");
    h.state_mut().set_side(1);
    settle(&mut h);
    let (a, b) = widths(&h);
    assert!(b > 300.0 && a < 64.0, "right not wide alone: {a} {b}");
    shot(&mut h, "ds2-folded-left");
    h.state_mut().settings_step(crate::app::row::FOLD_ADDR, 0.0);
    assert!(!h.state().cfg.fold_other_addr);
    h.state_mut().set_side(0);
    settle(&mut h);
    // The line between them, dragged right: the left one wider (kept).
    let line = h.state().divider_x.expect("no line");
    let drag = |h: &mut Harness<'static, App>, from: Pos2, to: Pos2, release: bool| {
        h.event(Event::PointerMoved(from));
        h.step();
        h.event(Event::PointerButton { pos: from, button: PointerButton::Primary, pressed: true, modifiers: Default::default() });
        h.step();
        for k in 1..=6 {
            h.event(Event::PointerMoved(from + (to - from) * (k as f32 / 6.0)));
            h.step();
        }
        if release {
            h.event(Event::PointerButton { pos: to, button: PointerButton::Primary, pressed: false, modifiers: Default::default() });
            settle(h);
        }
    };
    drag(&mut h, pos2(line, 400.0), pos2(line + 150.0, 400.0), true);
    let f = h.state().cfg.dual_split;
    assert!(f > 0.6 && f < 0.8, "{f}");
    let moved = h.state().divider_x.unwrap();
    assert!((moved - line - 150.0).abs() < 6.0, "{moved} vs {line}");
    shot(&mut h, "ds3-wider-left");
    // A double click on it: even again.
    let at = pos2(moved, 400.0);
    for pressed in [true, false, true, false] {
        h.input_mut().events.push(Event::PointerButton { pos: at, button: PointerButton::Primary, pressed, modifiers: Default::default() });
    }
    settle(&mut h);
    assert!((h.state().cfg.dual_split - 0.5).abs() < 0.01, "{}", h.state().cfg.dual_split);
    // Up to the left wall: the left pane is to go (shown), and let go, it
    // goes; the right one stays alone and takes the keys.
    let line = h.state().divider_x.unwrap();
    h.state_mut().focus = Focus::Sidebar;
    let side_edge = 220.0;
    drag(&mut h, pos2(line, 400.0), pos2(side_edge + 10.0, 400.0), false);
    shot(&mut h, "ds4-closing-left");
    assert!(h.state().cfg.dual, "gone before let go");
    h.event(Event::PointerButton { pos: pos2(side_edge + 10.0, 400.0), button: PointerButton::Primary, pressed: false, modifiers: Default::default() });
    settle(&mut h);
    assert!(!h.state().cfg.dual, "still two panes");
    assert_eq!(h.state().pane().loc, Location::Local(dir.join("folder")), "not the right one left");
    assert_eq!(h.state().focus, Focus::Panes);
    shot(&mut h, "ds5-right-alone");
    // Two again, then the right one pulled away: the left one stays.
    h.state_mut().run(Cmd::ToggleDual);
    settle(&mut h);
    let keep = h.state().pane_at(0).loc.clone();
    let line = h.state().divider_x.unwrap();
    drag(&mut h, pos2(line, 400.0), pos2(1090.0, 400.0), true);
    assert!(!h.state().cfg.dual);
    assert_eq!(h.state().pane().loc, keep);
    h.state_mut().cfg.dual_split = 0.5;
    h.state_mut().cfg.save();
}

/// The fan menu on the left stick: pushed out, the item's menu fans out
/// to the right, the item pointed at lit, ✕ runs it; the left edge
/// switches to Polka's menu; "More…" and submenus fan out further, ○
/// back; back in the middle it's gone. The stick moves the cursor only
/// with the fan off; its settings show a preview.
#[test]
#[ignore]
fn fan_screens() {
    use crate::app::{Cmd, Overlay};
    use crate::i18n::tr;
    use crate::input::Input;
    let _only = GLOBALS.write().unwrap_or_else(|e| e.into_inner());
    let dir = std::fs::canonicalize(std::env::var_os("POLKA_TEST_DIR").expect("POLKA_TEST_DIR")).unwrap().join("fan");
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    for i in 0..6 {
        std::fs::write(dir.join(format!("file{i}.txt")), "text").unwrap();
    }
    let mut h = harness(dir.clone());
    if h.state().cfg.dual {
        h.state_mut().run(Cmd::ToggleDual);
    }
    h.state_mut().cfg.view = crate::config::ViewMode::List;
    // (Gone at once in the middle, here; the moment it waits: below.)
    h.state_mut().cfg.fan = crate::config::FanPrefs { linger: 0.0, ..Default::default() };
    h.state_mut().pad_active = true;
    settle(&mut h);
    let stick = |h: &mut Harness<'static, App>, x: f32, y: f32| {
        h.state_mut().handle(Input::Stick(x, y));
        h.step();
        h.step();
    };
    // Pointing at item i of the last fan.
    let point = |h: &mut Harness<'static, App>, i: usize| {
        let n = h.state().fan.levels.last().unwrap().menu.items.len();
        let a = crate::fan::angles(crate::fan::Theme::of(h.state().cfg.fan.theme), n)[i].to_radians();
        h.state_mut().handle(Input::Stick(a.cos() * 0.97, a.sin() * 0.97));
        h.step();
        h.step();
    };
    let labels = |h: &Harness<'static, App>| h.state().fan.levels.last().map(|l| l.menu.items.iter().map(|i| i.label.clone()).collect::<Vec<_>>()).unwrap_or_default();
    let find = |h: &Harness<'static, App>, l: &str| labels(h).iter().position(|x| x == l);
    // A little: the circles, no items yet.
    stick(&mut h, 0.35, 0.0);
    assert!(h.state().fan.shown && h.state().fan.hot.is_none());
    assert_eq!(h.state().fan.levels[0].menu.title, "file0.txt", "not the item's menu");
    shot(&mut h, "fan0-circles");
    // Out: the items; the one straight right lit.
    stick(&mut h, 0.97, 0.0);
    let n = labels(&h).len();
    assert_eq!(h.state().fan.hot, crate::fan::pointed(crate::fan::Theme::Lines, n, 0.0));
    shot(&mut h, "fan1-items");
    // The d-pad's moves from the stick are the fan's now.
    h.state_mut().handle(Input::StickPress(crate::input::Action::Down));
    assert_eq!(h.state().pane().cursor, 0, "the stick moved the cursor");
    // The left edge: Polka's menu (once), and back on touching it again.
    // (Bigger: fewer fit, the rest under "More…".)
    h.state_mut().cfg.fan.size = 1.5;
    stick(&mut h, -0.97, 0.05);
    stick(&mut h, -0.97, -0.05);
    assert!(h.state().fan.global);
    assert_eq!(h.state().fan.levels[0].menu.title, "Polka");
    settle(&mut h);
    shot(&mut h, "fan2-polka-menu");
    // Its tail under "More…": in, then View, a further fan; Grid ticked
    // there, the fan stays.
    let more = find(&h, tr("More…")).expect("no More…");
    point(&mut h, more);
    press(&mut h, &[crate::input::Action::Accept]);
    assert_eq!(h.state().fan.levels.len(), 2);
    assert_eq!(labels(&h).last().map(|l| l.as_str()), Some(tr("Quit")), "not the tail");
    // ○ back out; View and sorting from there, a further fan.
    press(&mut h, &[crate::input::Action::Back]);
    assert_eq!(h.state().fan.levels.len(), 1);
    let view = find(&h, tr("View and sorting")).expect("no View and sorting");
    point(&mut h, view);
    press(&mut h, &[crate::input::Action::Accept]);
    assert_eq!(h.state().fan.levels.len(), 2);
    h.state_mut().cfg.fan.size = 1.0;
    let grid = find(&h, tr("Grid")).unwrap();
    point(&mut h, grid);
    shot(&mut h, "fan3-submenu");
    press(&mut h, &[crate::input::Action::Accept]);
    assert_eq!(h.state().cfg.view, crate::config::ViewMode::Grid);
    assert!(h.state().fan.shown && h.state().fan.levels.len() == 2, "a toggle closed it");
    assert!(h.state().fan.levels[1].menu.items[grid].checked == Some(true), "its tick didn't follow");
    // View and sorting in one: the sort keys are there too.
    let all: Vec<String> = h.state().build_submenu(crate::app::SubMenu::View).items.iter().map(|i| i.label.clone()).collect();
    assert!(all.iter().any(|l| l == tr("By date")) && all.iter().any(|l| l == tr("Folders first")), "{all:?}");
    // ○: a level back out; in the middle: gone, back to the item's menu.
    press(&mut h, &[crate::input::Action::Back]);
    assert_eq!(h.state().fan.levels.len(), 1);
    stick(&mut h, 0.0, 0.0);
    assert!(!h.state().fan.shown);
    h.state_mut().cfg.view = crate::config::ViewMode::List;
    settle(&mut h);
    // An item run: Properties; nothing more till the stick's back.
    stick(&mut h, 0.97, 0.0);
    assert!(!h.state().fan.global);
    let props = find(&h, tr("Properties")).expect("no Properties");
    point(&mut h, props);
    press(&mut h, &[crate::input::Action::Accept]);
    assert!(matches!(h.state().overlay, Some(Overlay::Props(_))), "didn't run");
    assert!(!h.state().fan.shown);
    // The stick still pushed: what opened isn't moved about by it.
    assert!(h.state().fan_has_left_stick(), "the stick goes on moving things");
    h.state_mut().overlay = None;
    stick(&mut h, 0.97, 0.02);
    assert!(!h.state().fan.shown, "back before the stick was let go");
    stick(&mut h, 0.0, 0.0);
    assert!(!h.state().fan.spent);
    stick(&mut h, 0.97, 0.0);
    assert!(h.state().fan.shown);
    stick(&mut h, 0.0, 0.0);
    // Back in the middle: it waits a moment (the stick on its way over to
    // the other side keeps it), then goes.
    h.state_mut().cfg.fan.linger = 0.4;
    stick(&mut h, 0.97, 0.0);
    stick(&mut h, 0.0, 0.0);
    assert!(h.state().fan.shown, "gone at once");
    stick(&mut h, -0.97, 0.0);
    assert!(h.state().fan.global, "the way over didn't keep it");
    stick(&mut h, 0.0, 0.0);
    std::thread::sleep(std::time::Duration::from_millis(500));
    h.step();
    assert!(!h.state().fan.shown, "still there after the moment");
    h.state_mut().cfg.fan.linger = 0.0;
    // Its looks: each points where it's drawn.
    for (t, name) in [(1u8, "segments"), (2, "petals"), (3, "text"), (4, "daisy"), (5, "glow")] {
        h.state_mut().cfg.fan.theme = t;
        stick(&mut h, 0.97, 0.0);
        point(&mut h, 3);
        assert_eq!(h.state().fan.hot, Some(3), "{name}");
        settle(&mut h);
        shot(&mut h, &format!("fan6-{name}"));
        // A long one pointed at: its whole text (the petal reaching out).
        point(&mut h, 7);
        settle(&mut h);
        shot(&mut h, &format!("fan6-{name}-long-text"));
        stick(&mut h, 0.0, 0.0);
    }
    // Longer (straight right): still pointing where drawn.
    h.state_mut().cfg.fan.length = 1.8;
    for (t, name) in [(5u8, "glow-long"), (4, "daisy-long")] {
        h.state_mut().cfg.fan.theme = t;
        stick(&mut h, 0.97, 0.0);
        point(&mut h, 6);
        assert_eq!(h.state().fan.hot, Some(6), "{name}");
        settle(&mut h);
        shot(&mut h, &format!("fan6-{name}"));
        stick(&mut h, 0.0, 0.0);
    }
    h.state_mut().cfg.fan.length = 1.0;
    h.state_mut().cfg.fan.theme = 0;
    // A text file open: the editor's own menu.
    h.state_mut().pane_mut().set_cursor(1);
    press(&mut h, &[crate::input::Action::Accept]);
    assert!(h.state().cur_tab().viewer.is_some());
    stick(&mut h, 0.97, 0.0);
    assert!(h.state().fan.shown && !labels(&h).is_empty());
    assert!(!labels(&h).iter().any(|l| l == tr("Properties")), "the files' menu over the editor: {:?}", labels(&h));
    shot(&mut h, "fan4-editor");
    stick(&mut h, 0.0, 0.0);
    h.state_mut().run(Cmd::CloseViewer);
    settle(&mut h);
    // Off: the stick moves the cursor as the d-pad does.
    h.state_mut().settings_step(crate::app::row::FAN_ON, 0.0);
    assert!(!h.state().cfg.fan.on);
    let before = h.state().pane().cursor;
    h.state_mut().handle(Input::StickPress(crate::input::Action::Down));
    assert_eq!(h.state().pane().cursor, before + 1);
    stick(&mut h, 0.97, 0.0);
    assert!(!h.state().fan.shown);
    h.state_mut().settings_step(crate::app::row::FAN_ON, 0.0);
    // Its settings, with how it looks.
    h.state_mut().run(Cmd::Settings);
    if let Some(Overlay::Settings(st)) = h.state_mut().overlay.as_mut() {
        st.go_to_row(crate::app::row::FAN_STICK);
    }
    settle(&mut h);
    shot(&mut h, "fan5-settings");
    h.state_mut().settings_step(crate::app::row::FAN_STICK, 1.0);
    assert_eq!(h.state().cfg.fan.stick, 1);
    h.state_mut().settings_step(crate::app::row::FAN_SIZE, 1.0);
    assert!((h.state().cfg.fan.size - 1.1).abs() < 0.01);
    h.state_mut().settings_step(crate::app::row::FAN_THEME, 1.0);
    assert_eq!(h.state().cfg.fan.theme, 1);
    if let Some(Overlay::Settings(st)) = h.state_mut().overlay.as_mut() {
        st.go_to_row(crate::app::row::FAN_ANIM);
    }
    settle(&mut h);
    shot(&mut h, "fan7-settings-segments");
    h.state_mut().settings_step(crate::app::row::FAN_LENGTH, 1.0);
    assert!((h.state().cfg.fan.length - 1.1).abs() < 0.01);
    h.state_mut().cfg.fan.linger = 0.4;
    h.state_mut().settings_step(crate::app::row::FAN_LINGER, 1.0);
    assert!((h.state().cfg.fan.linger - 0.5).abs() < 0.01);
    h.state_mut().cfg.fan = crate::config::FanPrefs::default();
    h.state_mut().cfg.save();
    h.state_mut().overlay = None;
}

/// Pictures and videos shown: the folder's others as a strip of previews
/// (below, as set), the one shown framed; ← → move it along; one chosen
/// from it is shown, a video too, the strip kept; its menu puts it on
/// another side or away.
#[test]
#[ignore]
fn strip_screens() {
    use crate::app::{Cmd, Overlay, SubMenu};
    use crate::i18n::tr;
    use crate::input::Action;
    let _only = GLOBALS.write().unwrap_or_else(|e| e.into_inner());
    let dir = std::fs::canonicalize(std::env::var_os("POLKA_TEST_DIR").expect("POLKA_TEST_DIR")).unwrap().join("strip");
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let ff = |args: &[&str]| std::process::Command::new("ffmpeg").args(["-v", "quiet", "-y"]).args(args).current_dir(&dir).status().is_ok_and(|s| s.success());
    if !ff(&["-f", "lavfi", "-i", "color=c=0x3584e4:size=320x200", "-frames:v", "1", "a-blue.png"]) {
        return; // no ffmpeg
    }
    assert!(ff(&["-f", "lavfi", "-i", "color=c=0xe66100:size=200x320", "-frames:v", "1", "b-orange.png"]));
    assert!(ff(&["-f", "lavfi", "-i", "smptebars=size=320x240:rate=25:duration=2", "-c:v", "libx264", "-pix_fmt", "yuv420p", "c-bars.mp4"]));
    assert!(ff(&["-f", "lavfi", "-i", "color=c=0x2ec27e:size=300x300", "-frames:v", "1", "d-green.png"]));
    std::fs::write(dir.join("notes.txt"), "not in the strip").unwrap();
    let mut h = harness(dir.clone());
    if h.state().cfg.dual {
        h.state_mut().run(Cmd::ToggleDual);
    }
    h.state_mut().cfg.viewer.strip = 1;
    h.state_mut().cfg.viewer.strip_size = 1;
    settle(&mut h);
    let i = h.state().pane().entries.iter().position(|e| e.name == "a-blue.png").unwrap();
    h.state_mut().pane_mut().set_cursor(i);
    h.state_mut().view_current();
    // (The previews are made on other threads.)
    for _ in 0..6 {
        settle(&mut h);
    }
    let shown = |h: &Harness<'static, App>| h.state().cur_tab().viewer.as_ref().map(|v| v.path.file_name().unwrap().to_string_lossy().into_owned()).unwrap_or_default();
    {
        let v = h.state().cur_tab().viewer.as_ref().expect("no viewer");
        let names: Vec<String> = v.strip.iter().map(|(p, _)| p.file_name().unwrap().to_string_lossy().into_owned()).collect();
        assert_eq!(names, ["a-blue.png", "b-orange.png", "c-bars.mp4", "d-green.png"], "not the folder's pictures and videos");
    }
    shot(&mut h, "st0-below");
    // → : the next picture (the video's left out of ← →), framed.
    press(&mut h, &[Action::Right]);
    assert_eq!(shown(&h), "b-orange.png");
    press(&mut h, &[Action::Right]);
    assert_eq!(shown(&h), "d-green.png", "← → went onto the video");
    // The video chosen from the strip: shown, the strip still there.
    h.state_mut().viewer_jump(dir.join("c-bars.mp4"));
    for _ in 0..4 {
        settle(&mut h);
    }
    assert!(h.state().video_shown(), "the video isn't shown");
    assert_eq!(h.state().cur_tab().viewer.as_ref().unwrap().strip.len(), 4);
    shot(&mut h, "st1-video");
    // Its menu: the strip's own, on the left; then away.
    press(&mut h, &[Action::Actions]);
    let has = match &h.state().overlay {
        Some(Overlay::Menu(m)) => m.items.iter().any(|i| i.label == tr("Preview strip") && matches!(i.cmd, Cmd::Submenu(SubMenu::Strip))),
        _ => false,
    };
    assert!(has, "no Preview strip in the video's menu");
    h.state_mut().overlay = None;
    h.state_mut().run(Cmd::StripAt(3));
    h.state_mut().run(Cmd::StripSize(2));
    h.state_mut().viewer_jump(dir.join("a-blue.png"));
    for _ in 0..3 {
        settle(&mut h);
    }
    assert_eq!(h.state().cfg.viewer.strip, 3);
    shot(&mut h, "st2-left-big");
    let m = h.state().build_submenu(SubMenu::Strip);
    assert!(m.items.iter().any(|i| i.label == tr("On the left") && i.checked == Some(true)));
    h.state_mut().run(Cmd::StripAt(0));
    settle(&mut h);
    shot(&mut h, "st3-hidden");
    h.state_mut().cfg.viewer.strip = 1;
    h.state_mut().cfg.viewer.strip_size = 1;
    h.state_mut().cfg.save();
    h.state_mut().run(Cmd::CloseViewer);
}

/// Polka's menu: no Torrents or Versions, View and sorting in one, the
/// filter and the search one "Find…" (L3 on the pad ticks "In
/// subfolders").
#[test]
#[ignore]
fn app_menu_screens() {
    use crate::app::{Cmd, Overlay, OskPurpose};
    use crate::i18n::tr;
    use crate::input::Action;
    let _only = GLOBALS.write().unwrap_or_else(|e| e.into_inner());
    let dir = std::fs::canonicalize(std::env::var_os("POLKA_TEST_DIR").expect("POLKA_TEST_DIR")).unwrap();
    let mut h = harness(dir.clone());
    settle(&mut h);
    h.state_mut().open_app_menu();
    settle(&mut h);
    let labels: Vec<String> = match &h.state().overlay {
        Some(Overlay::Menu(m)) => m.items.iter().map(|i| i.label.clone()).collect(),
        _ => panic!("no menu"),
    };
    shot(&mut h, "am0-menu");
    for gone in [tr("Torrents"), tr("Versions and updates…"), tr("Sorting"), tr("Filter…"), tr("Search…")] {
        assert!(!labels.iter().any(|l| l == gone), "{gone} still there: {labels:?}");
    }
    assert!(labels.iter().any(|l| l == tr("View and sorting")) && labels.iter().any(|l| l == tr("Find…")), "{labels:?}");
    h.state_mut().overlay = None;
    // Find…: the filter or the search as the box was left; L3 ticks it.
    h.state_mut().cfg.search_subfolders = false;
    h.state_mut().run(Cmd::FindOrFilter);
    settle(&mut h);
    assert!(matches!(&h.state().overlay, Some(Overlay::Osk(k)) if matches!(k.purpose, OskPurpose::Filter { .. })));
    press(&mut h, &[Action::LeftStick]);
    assert!(matches!(&h.state().overlay, Some(Overlay::Osk(k)) if matches!(k.purpose, OskPurpose::Search { .. })), "L3 didn't tick In subfolders");
    assert!(h.state().cfg.search_subfolders);
    shot(&mut h, "am1-search");
    press(&mut h, &[Action::LeftStick]);
    assert!(matches!(&h.state().overlay, Some(Overlay::Osk(k)) if matches!(k.purpose, OskPurpose::Filter { .. })));
    press(&mut h, &[Action::Back]);
    h.state_mut().cfg.search_subfolders = true;
    h.state_mut().cfg.save();
}

/// Two panes, the pad on the sidebar: the triggers pick the pane a place
/// opens in (framed so), the cursor staying on the sidebar; ✕ opens it
/// there, the other pane left as it was.
#[test]
#[ignore]
fn sidebar_pane_screens() {
    use crate::app::{Cmd, Focus};
    use crate::input::Action;
    use crate::vfs::Location;
    let _only = GLOBALS.write().unwrap_or_else(|e| e.into_inner());
    let dir = std::fs::canonicalize(std::env::var_os("POLKA_TEST_DIR").expect("POLKA_TEST_DIR")).unwrap();
    let mut h = harness(dir.clone());
    if !h.state().cfg.dual {
        h.state_mut().run(Cmd::ToggleDual);
    }
    h.state_mut().pad_active = true;
    let cfg = h.state().cfg.clone();
    h.state_mut().set_side(1);
    h.state_mut().pane_mut().navigate(Location::Local(dir.join("folder")), None, &cfg);
    h.state_mut().set_side(0);
    h.state_mut().pane_mut().navigate(Location::Local(dir.clone()), None, &cfg);
    settle(&mut h);
    h.state_mut().focus_sidebar();
    settle(&mut h);
    // RT: the right pane, still on the sidebar.
    press(&mut h, &[Action::RightTrigger]);
    assert_eq!(h.state().side(), 1);
    assert_eq!(h.state().focus, Focus::Sidebar, "left the sidebar");
    shot(&mut h, "sp0-right-picked");
    press(&mut h, &[Action::LeftTrigger]);
    assert_eq!(h.state().side(), 0);
    assert_eq!(h.state().focus, Focus::Sidebar);
    press(&mut h, &[Action::RightTrigger]);
    // A place (Home): opens in the right one; the left one as it was.
    let home = dirs::home_dir().unwrap();
    let i = h.state().side_items.iter().position(|it| it.loc == Location::Local(home.clone())).expect("no Home");
    h.state_mut().side_cursor = i;
    press(&mut h, &[Action::Accept]);
    assert_eq!(h.state().pane_at(1).loc, Location::Local(home), "not opened in the right pane");
    assert_eq!(h.state().pane_at(0).loc, Location::Local(dir.clone()), "the left pane moved");
    shot(&mut h, "sp1-opened-right");
    h.state_mut().focus = Focus::Panes;
    h.state_mut().run(Cmd::ToggleDual);
}

/// Tiles in the dual panes: as far from the pane's frame above as beside.
#[test]
#[ignore]
fn tile_gap_screens() {
    use crate::app::Cmd;
    use crate::vfs::Location;
    let _only = GLOBALS.write().unwrap_or_else(|e| e.into_inner());
    let dir = std::fs::canonicalize(std::env::var_os("POLKA_TEST_DIR").expect("POLKA_TEST_DIR")).unwrap();
    let mut h = harness(dir.clone());
    if !h.state().cfg.dual {
        h.state_mut().run(Cmd::ToggleDual);
    }
    h.state_mut().run(Cmd::SetView(crate::config::ViewMode::Grid));
    let cfg = h.state().cfg.clone();
    for side in [1, 0] {
        h.state_mut().set_side(side);
        h.state_mut().pane_mut().navigate(Location::Local(dir.clone()), None, &cfg);
    }
    settle(&mut h);
    shot(&mut h, "tg0-dual-tiles");
    // The frame (1.5 px, accent) around the left pane: its top and left
    // edges by colour, from the first tile's middle outwards.
    let img = h.render().expect("render");
    let ppp = h.ctx.pixels_per_point();
    let (_, cell, _) = h.state().pane_at(0).drawn.iter().find(|d| d.0 == 0).copied().expect("no tile drawn");
    let accent = h.ctx.style_of(h.ctx.theme()).visuals.selection.bg_fill;
    let is_frame = |x: f32, y: f32| {
        let p = img.get_pixel((x * ppp) as u32, (y * ppp) as u32).0;
        (p[0] as i32 - accent.r() as i32).abs() + (p[1] as i32 - accent.g() as i32).abs() + (p[2] as i32 - accent.b() as i32).abs() < 60
    };
    let c = cell.center();
    let mut top = cell.min.y - 1.0;
    while top > 0.0 && !is_frame(c.x, top) {
        top -= 1.0;
    }
    let mut left = cell.min.x - 1.0;
    while left > 0.0 && !is_frame(left, c.y) {
        left -= 1.0;
    }
    let (above, beside) = (cell.min.y - top, cell.min.x - left);
    assert!((above - beside).abs() <= 1.5, "above {above}, beside {beside}");
    h.state_mut().run(Cmd::SetView(crate::config::ViewMode::List));
}

/// btrfs compression on the disk usage page: the button, compsize's
/// answers shown beside the sizes, and no compsize at all.
#[test]
#[ignore]
fn usage_real_screens() {
    use crate::app::Cmd;
    use crate::i18n::tr;
    let _only = GLOBALS.write().unwrap_or_else(|e| e.into_inner());
    let dir = std::fs::canonicalize(std::env::var_os("POLKA_TEST_DIR").expect("POLKA_TEST_DIR")).unwrap().join("real");
    let _ = std::fs::remove_dir_all(&dir);
    for d in ["logs", "pics"] {
        std::fs::create_dir_all(dir.join(d)).unwrap();
    }
    std::fs::write(dir.join("logs/a.log"), "line\n".repeat(40000)).unwrap();
    std::fs::write(dir.join("pics/b.bin"), vec![7u8; 90000]).unwrap();
    let mut h = harness(dir.clone());
    h.state_mut().run(Cmd::UsageOpen(Some(dir.clone())));
    for _ in 0..50 {
        settle(&mut h);
        if h.state().cur_tab().usage.as_ref().unwrap().ready().is_some() {
            break;
        }
    }
    h.state_mut().run(Cmd::UsageMode(0));
    // As on btrfs (the test folder may lie anywhere).
    h.state_mut().tabs.iter_mut().filter_map(|t| t.usage.as_deref_mut()).for_each(|u| u.ready_mut().unwrap().btrfs = true);
    settle(&mut h);
    shot(&mut h, "ur-button");
    h.state_mut().usage_menu();
    let labels: Vec<String> = match &h.state().overlay {
        Some(crate::app::Overlay::Menu(m)) => m.items.iter().map(|i| i.label.clone()).collect(),
        _ => Vec::new(),
    };
    assert!(labels.iter().any(|l| l == tr("Size after compression")), "{labels:?}");
    h.state_mut().overlay = None;
    // No compsize: said so.
    unsafe { std::env::set_var("POLKA_CONVERT_TOOLS", "ffmpeg") };
    h.state_mut().run(Cmd::UsageReal);
    unsafe { std::env::remove_var("POLKA_CONVERT_TOOLS") };
    assert!(h.state().overlay.is_none(), "asked for a password without compsize");
    assert!(h.state().toast.as_ref().is_some_and(|t| t.0.contains("compsize")), "no word about compsize");
    // compsize's answers (as the elevated run leaves them).
    let out = std::env::temp_dir().join(format!("polka-compsize-test-{}", std::process::id()));
    std::fs::create_dir_all(&out).unwrap();
    let total = |disk: u64, raw: u64| format!("Processed 1 file.\nType       Perc     Disk Usage   Uncompressed Referenced\nTOTAL       10%      {disk}      {raw}      {raw}\n");
    std::fs::write(out.join("0"), total(150_000, 290_000)).unwrap();
    std::fs::write(out.join("1"), total(20_000, 200_000)).unwrap();
    std::fs::write(out.join("2"), "").unwrap();
    let items = vec![dir.clone(), dir.join("logs"), dir.join("pics")];
    h.state_mut().usage_real_done(&out, &items, &Ok(()));
    assert!(!out.exists(), "answers left behind");
    let r = h.state().cur_tab().usage.as_ref().unwrap().ready().unwrap();
    assert_eq!(r.real.get(&Vec::new()), Some(&crate::usage::Real { disk: 150_000, raw: 290_000 }));
    let logs = r.tree.children.iter().position(|c| &*c.name == "logs").unwrap();
    assert_eq!(r.real.get(&vec![logs]).map(|x| x.disk), Some(20_000));
    assert_eq!(r.real.len(), 2, "pics had no answer");
    assert!(r.real_wanted().iter().all(|p| p != &vec![logs]), "logs asked again");
    settle(&mut h);
    shot(&mut h, "ur0-rings");

    h.state_mut().run(Cmd::UsageMode(2));
    settle(&mut h);
    shot(&mut h, "ur1-list");
    h.state_mut().run(Cmd::UsageMode(0));
    h.state_mut().run(Cmd::UsageClose);
}

/// A window choosing files for a program, in `dir`.
fn picker(dir: &std::path::Path, tag: &str, ask: crate::portal::Ask) -> Harness<'static, App> {
    // (The config and the rest set aside, as for the others.)
    drop(harness_with(dir.to_path_buf(), [300.0, 200.0], tag));
    let ask = crate::portal::Ask { folder: Some(crate::thumbs::file_uri(dir)), ..ask };
    let mut h = Harness::builder().with_size([960.0, 640.0]).wgpu().build_eframe(move |cc| {
        egui_extras::install_image_loaders(&cc.egui_ctx);
        crate::fonts::install(&cc.egui_ctx);
        App::for_pick(cc.egui_ctx.clone(), ask)
    });
    h.state_mut().cfg.pad_hints = crate::config::PadHints::Always;
    h.state_mut().cfg.menu_style = 1;
    settle(&mut h);
    h
}

#[test]
#[ignore]
fn choosing_files() {
    use crate::portal::{Ask, Kind};
    let _alone = GLOBALS.write().unwrap_or_else(|e| e.into_inner());
    let dir = std::env::temp_dir().join(format!("polka-pick-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("sub")).unwrap();
    for f in ["a.png", "b.PNG", "c.txt", "d.zip"] {
        std::fs::write(dir.join(f), f).unwrap();
    }
    let uri = |n: &str| crate::thumbs::file_uri(&dir.join(n));
    // What the closed window would have said (None: cancelled).
    let said = |h: &Harness<'static, App>| {
        assert!(h.state().quit);
        h.state().pick.as_ref().unwrap().done.clone().map(|a| a.uris)
    };
    // (The frame that prints the answer takes it: looked at before.)
    let act = |h: &mut Harness<'static, App>, a: Action| h.state_mut().handle(Input::Press(a));
    let names = |h: &Harness<'static, App>| h.state().pane().entries.iter().map(|e| e.name.clone()).collect::<Vec<_>>();
    let go = |h: &mut Harness<'static, App>, n: &str| {
        let i = names(h).iter().position(|x| x == n).unwrap_or_else(|| panic!("{n}"));
        h.state_mut().pane_mut().set_cursor(i);
    };
    let filters = vec![("Pictures".to_string(), vec![(0, "*.png".to_string())]), ("All files".to_string(), vec![(0, "*".to_string())])];

    // One file; the program's filter, and the other one.
    let mut h = picker(&dir, "-pick", Ask { title: "Open a picture".into(), filters: filters.clone(), filter: Some(0), ..Default::default() });
    assert_eq!(names(&h), ["sub", "a.png", "b.PNG"]);
    shot(&mut h, "pick-open");
    // A folder is gone into, by the button too.
    act(&mut h, Action::Menu);
    settle(&mut h);
    assert!(!h.state().quit && h.state().pane().loc.local_path() == Some(&dir.join("sub")));
    press(&mut h, &[Action::Back]);
    press(&mut h, &[Action::View]);
    shot(&mut h, "pick-menu");
    press(&mut h, &[Action::Back]);
    h.state_mut().run(crate::app::Cmd::PickFilter(1));
    settle(&mut h);
    // An archive is a file here.
    go(&mut h, "d.zip");
    act(&mut h, Action::Accept);
    assert_eq!(said(&h), Some(vec![uri("d.zip")]));
    assert_eq!(h.state().pick.as_ref().unwrap().done.as_ref().unwrap().filter, Some(1));

    // Several: the marked ones and the one ✕ is pressed on.
    let mut h = picker(&dir, "-pick", Ask { multiple: true, ..Default::default() });
    go(&mut h, "a.png");
    press(&mut h, &[Action::Select]);
    go(&mut h, "c.txt");
    act(&mut h, Action::Accept);
    assert_eq!(said(&h), Some(vec![uri("a.png"), uri("c.txt")]));
    // Only one asked for: only one stays marked.
    let mut h = picker(&dir, "-pick", Ask::default());
    h.state_mut().run(crate::app::Cmd::SelectAll);
    settle(&mut h);
    assert!(h.state().pane().selected.len() <= 1);

    // A folder: the one shown, or the one clicked.
    let mut h = picker(&dir, "-pick", Ask { kind: Kind::Folder, ..Default::default() });
    assert_eq!(names(&h), ["sub"]);
    shot(&mut h, "pick-folder");
    act(&mut h, Action::Menu);
    assert_eq!(said(&h), Some(vec![crate::thumbs::file_uri(&dir)]));
    let mut h = picker(&dir, "-pick", Ask { kind: Kind::Folder, ..Default::default() });
    let at = h.state().pane().drawn[0].1.center();
    for pressed in [true, false] {
        h.event(egui::Event::PointerMoved(at));
        h.event(egui::Event::PointerButton { pos: at, button: egui::PointerButton::Primary, pressed, modifiers: egui::Modifiers::NONE });
        h.step();
    }
    settle(&mut h);
    shot(&mut h, "pick-folder-clicked");
    h.state_mut().run(crate::app::Cmd::PickConfirm);
    assert_eq!(said(&h), Some(vec![uri("sub")]));

    // Saving: a new name typed over the old one, its ending kept.
    let save = Ask { kind: Kind::Save, name: "new.txt".into(), ..Default::default() };
    let mut h = picker(&dir, "-pick", save.clone());
    shot(&mut h, "pick-save");
    h.event(egui::Event::Text("other".into()));
    settle(&mut h);
    assert_eq!(h.state().pick.as_ref().unwrap().ask.name, "other.txt");
    h.state_mut().pick_confirm();
    assert_eq!(said(&h), Some(vec![uri("other.txt")]));
    // One that's there is asked about: Cancel first.
    let mut h = picker(&dir, "-pick", Ask { name: "c.txt".into(), ..save.clone() });
    h.state_mut().pick_confirm();
    settle(&mut h);
    assert!(!h.state().quit && h.state().overlay.is_some());
    shot(&mut h, "pick-replace");
    press(&mut h, &[Action::Accept]);
    assert!(!h.state().quit && h.state().overlay.is_none());
    h.state_mut().pick_confirm();
    act(&mut h, Action::Down);
    act(&mut h, Action::Accept);
    assert_eq!(said(&h), Some(vec![uri("c.txt")]));
    // No name, a path for a name: no.
    for bad in ["", "a/b", ".."] {
        let mut h = picker(&dir, "-pick", Ask { name: bad.into(), ..save.clone() });
        h.state_mut().pick_confirm();
        assert!(!h.state().quit && h.state().toast.is_some(), "{bad:?}");
    }
    // Several into a folder: nothing there is written over.
    let mut h = picker(&dir, "-pick", Ask { kind: Kind::SaveMany, files: vec!["c.txt".into(), "n.txt".into()], ..Default::default() });
    h.state_mut().pick_confirm();
    let v = said(&h).unwrap();
    assert!(v.len() == 2 && v[0] != uri("c.txt") && v[1] == uri("n.txt"));

    // Esc in the name, Esc in the list: cancelled. Two panes stay the file manager's own.
    let mut h = picker(&dir, "-pick", save);
    h.key_press(egui::Key::Escape);
    h.step();
    assert_eq!(said(&h), None);
    let mut h = picker(&dir, "-pick", Ask::default());
    h.key_press(egui::Key::Escape);
    h.step();
    assert_eq!(said(&h), None);
    h.state_mut().cfg.dual_kept = Some(true);
    h.state_mut().cfg.save();
    let c = crate::config::Config::load();
    assert!(c.dual && c.only.is_none());
    let _ = std::fs::remove_dir_all(&dir);
}
