mod app;
mod appearance;
mod archive_rw;
mod config;
mod convert;
mod convert_ui;
mod diagnose;
mod dnd;
mod dnd_x11;
mod drives;
mod elevate;
mod fan;
mod fm1;
mod fonts;
mod i18n;
mod icons;
mod input;
mod installers;
mod repack;
mod keyboard;
mod log;
mod launch;
mod locks;
mod mouse;
mod ops;
mod packages;
mod props;
mod sandbox;
mod schemes;
mod session;
mod sidebar;
mod status;
mod net;
mod openwith;
mod phones;
mod pick;
mod portal;
mod phones_ui;
mod net_ui;
mod table;
mod tags;
mod tags_ui;
mod steam;
mod steam_add;
mod terminal;
mod textfx;
mod torrents;
mod thumbs;
mod titlebar;
mod toolbar;
mod touch;
mod trashbin;
mod updates;
mod usage;
mod vfs;
mod volumes;
mod wallpaper;
mod xcursor;
mod view;
mod viewer;
#[cfg(test)]
mod view_tests;

fn main() -> eframe::Result {
    sandbox::fix_env();
    archive_rw::utf8_locale();
    // Lists an archive the way the panels see it (for bug reports).
    if std::env::args().nth(1).as_deref() == Some("--list") {
        for a in std::env::args_os().skip(2) {
            match vfs::archive_index(std::path::Path::new(&a)) {
                Ok(idx) => {
                    let mut all: Vec<_> = idx.dirs.iter().flat_map(|(d, es)| es.iter().map(move |e| if d.is_empty() { e.name.clone() } else { format!("{d}/{}", e.name) })).collect();
                    all.sort();
                    println!("{}: {} entries", std::path::Path::new(&a).display(), all.len());
                    for e in all {
                        println!("  {e}");
                    }
                }
                Err(e) => println!("{}: error: {e}", std::path::Path::new(&a).display()),
            }
        }
        return Ok(());
    }
    if std::env::args().nth(1).as_deref() == Some("--diagnose") {
        i18n::set(None);
        diagnose::run();
        return Ok(());
    }
    // The desktop portal's file chooser (started by D-Bus).
    if std::env::args().nth(1).as_deref() == Some("--portal") {
        if let Err(e) = portal::run() {
            log::line(format!("file chooser: {e}"));
            eprintln!("polka: file chooser: {e}");
            std::process::exit(1);
        }
        return Ok(());
    }
    log::catch_panics();
    let _ = input::LOG.set(|s| log::line(s));
    log::startup();
    // On Wayland the clipboard goes through Polka's own data device (drag
    // and drop needs to be the only one): see vendor/egui-winit.
    egui_winit::clipboard::external_wayland();
    // Started by D-Bus for "Show in folder": the first request fills the
    // first tab.
    let dbus = std::env::args().nth(1).as_deref() == Some("--dbus");
    // A window choosing files for another program.
    let mut pick = (std::env::args().nth(1).as_deref() == Some("--pick")).then(portal::read_ask);
    let start = if dbus || pick.is_some() { None } else { std::env::args_os().nth(1).map(|a| app::arg_path(&a)) };
    // A dialog floats over its program, but Hyprland sizes it as a tile (it
    // hears of the program a moment too late): held to its size at first.
    let dialog = pick.as_ref().is_some_and(|a| a.parent.is_some());
    let mut viewport = egui::ViewportBuilder::default().with_min_inner_size([520.0, 360.0]);
    if dialog {
        viewport = viewport.with_min_inner_size([960.0, 640.0]).with_max_inner_size([960.0, 640.0]);
    }
    let options = eframe::NativeOptions {
        viewport: viewport
            .with_title(pick.as_ref().map(|a| a.title.as_str()).filter(|t| !t.is_empty()).unwrap_or("Polka"))
            // The window matches its .desktop file (and icon) by this.
            .with_app_id(std::env::var("FLATPAK_ID").unwrap_or_else(|_| "polka".into()))
            .with_inner_size(if pick.is_some() { [960.0, 640.0] } else { [1100.0, 700.0] })
            // Without the desktop's title bar Polka's top bar serves.
            .with_decorations(config::Config::load().system_titlebar),
        // No waiting for the display in eglSwapBuffers: on Wayland a window
        // the compositor doesn't show (behind a full-screen game) gets no
        // frame callbacks, so the wait never ended and Polka stopped
        // answering ("not responding"). Frames are paced in App::ui.
        glow_options: eframe::egui_glow::GlowConfiguration { vsync: false, ..Default::default() },
        ..Default::default()
    };
    eframe::run_native(
        "Polka",
        options,
        Box::new(move |cc| {
            egui_extras::install_image_loaders(&cc.egui_ctx);
            if let Some(gl) = cc.gl.as_ref() {
                use eframe::glow::HasContext;
                let (r, v) = unsafe { (gl.get_parameter_string(eframe::glow::RENDERER), gl.get_parameter_string(eframe::glow::VERSION)) };
                log::line(format!("renderer {r} / {v}"));
            }
            fonts::install(&cc.egui_ctx);
            appearance::watch(cc.egui_ctx.clone());
            let asked = start.is_some();
            let parent = pick.as_mut().and_then(|a| a.parent.take());
            let picking = pick.is_some();
            if dialog {
                let ctx = cc.egui_ctx.clone();
                std::thread::spawn(move || {
                    std::thread::sleep(std::time::Duration::from_millis(700));
                    ctx.send_viewport_cmd(egui::ViewportCommand::MinInnerSize(egui::vec2(520.0, 360.0)));
                    ctx.send_viewport_cmd(egui::ViewportCommand::MaxInnerSize(egui::Vec2::INFINITY));
                });
            }
            let mut app = match pick {
                Some(a) => app::App::for_pick(cc.egui_ctx.clone(), a),
                None => app::App::new(cc.egui_ctx.clone(), start),
            };
            app.dbus_fresh = dbus;
            // The tabs kept, back (the first window only).
            if !picking && session::first_window() && app.cfg.keep_tabs {
                if let Some(saved) = session::load() {
                    app.restore_tabs(saved, asked);
                    // "Show in folder" opens beside them.
                    app.dbus_fresh = false;
                }
            }
            if !picking {
                fm1::serve(app.msg_tx.clone(), cc.egui_ctx.clone());
            }
            use raw_window_handle::HasDisplayHandle;
            app.sys_clip = Some(egui_winit::clipboard::Clipboard::new(cc.display_handle().ok().map(|h| h.as_raw())));
            // Drag and drop with other programs: our own on Wayland and X11 (drops
            // straight to the window still come through winit).
            use raw_window_handle::{HasWindowHandle, RawDisplayHandle, RawWindowHandle};
            if let (Ok(d), Ok(w)) = (cc.display_handle(), cc.window_handle()) {
                if let (RawDisplayHandle::Wayland(d), RawWindowHandle::Wayland(w)) = (d.as_raw(), w.as_raw()) {
                    app.dnd = dnd::Dnd::new(d.display.as_ptr(), w.surface.as_ptr(), cc.egui_ctx.clone());
                    if let (Some(d), Some(p)) = (&app.dnd, parent) {
                        d.belong(p);
                    }
                    if app.dnd.is_some() {
                        egui_winit::clipboard::set_external((dnd::clip_get, dnd::clip_set));
                    }
                    // A self-check of the clipboard (for testing, logged).
                    if std::env::var_os("POLKA_CLIPBOARD_CHECK").is_some() {
                        std::thread::spawn(|| {
                            std::thread::sleep(std::time::Duration::from_millis(800));
                            log::line(format!("clipboard check: read {:?}", dnd::clip_get()));
                            dnd::clip_set("polka-clipboard-check".into());
                            std::thread::sleep(std::time::Duration::from_millis(300));
                            log::line(format!("clipboard check: own {:?}", dnd::clip_get()));
                        });
                    }
                    log::line(format!("drag and drop with other programs: {}", if app.dnd.is_some() { "on" } else { "unavailable" }));
                }
                if let (RawDisplayHandle::Xlib(d), RawWindowHandle::Xlib(w)) = (d.as_raw(), w.as_raw()) {
                    let display = d.display.map_or(std::ptr::null_mut(), |p| p.as_ptr());
                    app.dnd = dnd::Dnd::new_x11(display, w.window as u32, cc.egui_ctx.clone());
                    log::line(format!("drag and drop with other programs (X11): {}", if app.dnd.is_some() { "on" } else { "unavailable" }));
                }
            }
            Ok(Box::new(app))
        }),
    )
}
