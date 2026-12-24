//! A picture as the desktop's wallpaper, the way each desktop takes it:
//! its own tool or settings, else the desktop portal.

use std::path::Path;
use std::process::{Command, Stdio};

use crate::i18n::tr;

/// Set it (on a thread: some tools take a moment). Says how it went.
pub fn set(path: &Path) -> Result<(), String> {
    set_on(path, &std::env::var("XDG_CURRENT_DESKTOP").unwrap_or_default())
}

fn set_on(path: &Path, desk: &str) -> Result<(), String> {
    let path = crate::sandbox::host_path(path);
    let p = path.to_string_lossy().into_owned();
    let uri = crate::uris::uri_list(std::slice::from_ref(&path)).trim_end().to_string();
    let desk = desk.to_lowercase();
    let on = |name: &str| desk.split(':').any(|d| d == name);
    crate::log::line(format!("wallpaper: {p} on {desk:?}"));

    // Hyprland and other wlroots ones: whatever draws the wallpaper.
    if on("hyprland") && have("caelestia") && run("caelestia", &["wallpaper", "-f", &p]) {
        return Ok(());
    }
    if run("swww", &["query"]) && run("swww", &["img", &p]) {
        return Ok(());
    }
    if on("hyprland") && run("hyprctl", &["hyprpaper", "listloaded"]) {
        if run("hyprctl", &["hyprpaper", "reload", &format!(",{p}")]) {
            return Ok(());
        }
        if run("hyprctl", &["hyprpaper", "preload", &p]) && run("hyprctl", &["hyprpaper", "wallpaper", &format!(",{p}")]) {
            return Ok(());
        }
    }
    if on("kde") && run("plasma-apply-wallpaperimage", &[&p]) {
        return Ok(());
    }
    if ["gnome", "unity", "budgie", "pantheon", "ubuntu", "gnome-classic"].iter().any(|d| on(d)) && run("gsettings", &["set", "org.gnome.desktop.background", "picture-uri", &uri]) {
        // (The dark style's own, where there's one.)
        let _ = run("gsettings", &["set", "org.gnome.desktop.background", "picture-uri-dark", &uri]);
        return Ok(());
    }
    if (on("x-cinnamon") || on("cinnamon")) && run("gsettings", &["set", "org.cinnamon.desktop.background", "picture-uri", &uri]) {
        return Ok(());
    }
    if on("mate") && run("gsettings", &["set", "org.mate.background", "picture-filename", &p]) {
        return Ok(());
    }
    if on("xfce") && xfce(&p) {
        return Ok(());
    }
    if on("lxqt") && run("pcmanfm-qt", &["--set-wallpaper", &p]) {
        return Ok(());
    }
    if on("lxde") && run("pcmanfm", &["--set-wallpaper", &p]) {
        return Ok(());
    }
    if portal(&uri) {
        return Ok(());
    }
    Err(tr("This desktop didn't take the wallpaper").to_string())
}

/// Ran (on the host) and succeeded.
fn run(prog: &str, args: &[&str]) -> bool {
    let mut c = Command::new(bin(prog));
    c.args(args).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null());
    crate::sandbox::host(c).status().is_ok_and(|s| s.success())
}

fn have(prog: &str) -> bool {
    #[cfg(any(test, feature = "testing"))]
    return bin(prog).exists();
    #[cfg(not(any(test, feature = "testing")))]
    run("sh", &["-c", "command -v \"$0\"", prog])
}

#[cfg(any(test, feature = "testing"))]
thread_local! {
    /// Tests: the desktops' tools are stand-ins from here (none of the real ones run).
    static BIN: std::cell::RefCell<std::path::PathBuf> = Default::default();
}

fn bin(prog: &str) -> std::path::PathBuf {
    #[cfg(any(test, feature = "testing"))]
    return BIN.with(|b| b.borrow().join(prog));
    #[cfg(not(any(test, feature = "testing")))]
    std::path::PathBuf::from(prog)
}

/// Every monitor and workspace XFCE keeps a picture for.
fn xfce(p: &str) -> bool {
    let mut c = Command::new(bin("xfconf-query"));
    c.args(["-c", "xfce4-desktop", "-l"]).stdin(Stdio::null()).stderr(Stdio::null());
    let Ok(out) = crate::sandbox::host(c).output() else { return false };
    let props: Vec<String> = String::from_utf8_lossy(&out.stdout).lines().filter(|l| l.ends_with("/last-image")).map(str::to_string).collect();
    if props.is_empty() {
        return run("xfconf-query", &["-c", "xfce4-desktop", "-p", "/backdrop/screen0/monitor0/workspace0/last-image", "-n", "-t", "string", "-s", p]);
    }
    let mut ok = false;
    for prop in props {
        ok |= run("xfconf-query", &["-c", "xfce4-desktop", "-p", &prop, "-s", p]);
    }
    ok
}

/// org.freedesktop.portal.Wallpaper (GNOME's and KDE's portals have it).
fn portal(uri: &str) -> bool {
    // (Tests never reach the real desktop.)
    if cfg!(any(test, feature = "testing")) {
        return false;
    }
    use std::collections::HashMap;
    use zbus::zvariant::Value;
    let Ok(c) = zbus::blocking::Connection::session() else { return false };
    let Ok(p) = zbus::blocking::Proxy::new(&c, "org.freedesktop.portal.Desktop", "/org/freedesktop/portal/desktop", "org.freedesktop.portal.Wallpaper") else { return false };
    let opts: HashMap<&str, Value> = [("set-on", Value::from("both")), ("show-preview", Value::from(false))].into();
    p.call::<_, _, zbus::zvariant::OwnedObjectPath>("SetWallpaperURI", &("", uri, opts)).is_ok()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::PermissionsExt;

    /// Stand-in tools that write down how they were called.
    fn tools(dir: &Path, names: &[&str], xfce_props: &str) {
        std::fs::create_dir_all(dir).unwrap();
        for n in names {
            let f = dir.join(n);
            let extra = if *n == "xfconf-query" { format!("case \"$*\" in *' -l'*) printf '{xfce_props}';; esac\n") } else { String::new() };
            std::fs::write(&f, format!("#!/bin/sh\necho \"{n} $*\" >> {}\n{extra}", dir.join("log").display())).unwrap();
            std::fs::set_permissions(&f, std::fs::Permissions::from_mode(0o755)).unwrap();
        }
    }

    #[test]
    fn each_desktop_its_own_way() {
        let base = std::env::temp_dir().join(format!("polka-wall-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        let pic = Path::new("/home/u/Мои картинки/a b.png");
        let log = |dir: &Path| std::fs::read_to_string(dir.join("log")).unwrap_or_default();
        let case = |name: &str, names: &[&str], desk: &str, props: &str| {
            let dir = base.join(name);
            tools(&dir, names, props);
            BIN.with(|b| *b.borrow_mut() = dir.clone());
            (set_on(pic, desk), log(&dir))
        };
        let (r, l) = case("gnome", &["gsettings"], "ubuntu:GNOME", "");
        assert!(r.is_ok());
        assert!(l.contains("picture-uri file:///home/u/%D0%9C%D0%BE%D0%B8%20%D0%BA%D0%B0%D1%80%D1%82%D0%B8%D0%BD%D0%BA%D0%B8/a%20b.png") && l.contains("picture-uri-dark"), "{l}");
        let (r, l) = case("kde", &["plasma-apply-wallpaperimage"], "KDE", "");
        assert!(r.is_ok() && l.contains("plasma-apply-wallpaperimage /home/u/Мои картинки/a b.png"), "{l}");
        let props = "/backdrop/screen0/monitorDP-1/workspace0/last-image\\n/backdrop/screen0/monitorDP-1/workspace0/image-style\\n/backdrop/screen0/monitorHDMI-1/workspace0/last-image\\n";
        let (r, l) = case("xfce", &["xfconf-query"], "XFCE", props);
        assert!(r.is_ok());
        assert!(l.contains("monitorDP-1/workspace0/last-image -s /home/u/Мои картинки/a b.png") && l.contains("monitorHDMI-1/workspace0/last-image -s"), "{l}");
        assert!(!l.contains("image-style -s"), "{l}");
        let (r, l) = case("caelestia", &["caelestia", "hyprctl"], "Hyprland", "");
        assert!(r.is_ok() && l.starts_with("caelestia wallpaper -f /home/u/Мои картинки/a b.png") && !l.contains("hyprctl"), "{l}");
        let (r, l) = case("hyprpaper", &["hyprctl"], "Hyprland", "");
        assert!(r.is_ok() && l.contains("hyprctl hyprpaper reload ,/home/u/Мои картинки/a b.png"), "{l}");
        // Nothing that takes it: said so.
        let (r, _) = case("none", &[], "Weird", "");
        assert!(r.is_err());
        let _ = std::fs::remove_dir_all(&base);
    }
}
