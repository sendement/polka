//! Icon themes: which picture a file, folder or name has in one, `.desktop`
//! Icon= keys and icons out of Windows programs. No drawing here.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

use crate::vfs::Entry;

/// Icon names for a file by its type, the closest first (the names a theme
/// may have it under).
pub fn file_icon_names(e: &Entry) -> Vec<String> {
    let lower = e.name.to_lowercase();
    let mime = mime_guess::from_path(&e.name).first_raw().map(str::to_string);
    let mut owned: Vec<String> = Vec::new();
    if let Some(m) = &mime {
        owned.push(m.replace('/', "-"));
    }
    if crate::vfs::is_archive_name(&e.name) {
        if lower.contains(".tar.") || lower.ends_with(".tgz") || lower.ends_with(".tzst") || lower.ends_with(".txz") {
            owned.push("application-x-compressed-tar".into());
        }
        owned.push("application-x-archive".into());
        owned.push("package-x-generic".into());
    }
    if lower.ends_with(".exe") || lower.ends_with(".msi") {
        owned.push("application-x-ms-dos-executable".into());
        owned.push("application-x-msdownload".into());
        owned.push("wine".into());
    }
    if lower.ends_with(".appimage") {
        owned.push("application-x-appimage".into());
    }
    if e.executable() {
        owned.push("application-x-executable".into());
        owned.push("application-x-shellscript".into());
    }
    if let Some(m) = &mime {
        let top = m.split('/').next().unwrap_or("");
        owned.push(format!("{top}-x-generic"));
    }
    owned.push("text-x-generic".into());
    owned.push("unknown".into());
    owned
}

/// Icon names for a folder: its own (Downloads, Music…) first.
pub fn folder_icon_names(path: Option<&Path>) -> Vec<&'static str> {
    path.and_then(special_folder_icon).into_iter().chain(["folder", "inode-directory"]).collect()
}

/// The first of `names` that `theme` has, folders in `color` where it draws
/// them so; `text` is given to monochrome icons.
pub fn find(theme: &str, names: &[&str], size: u16, color: Option<&str>, text: [u8; 3]) -> Option<PathBuf> {
    let file = names.iter().find_map(|n| {
        color
            .and_then(|c| tinted(n, c))
            .and_then(|t| sized(theme, &t, size))
            .or_else(|| sized(theme, n, size))
            .or_else(|| freedesktop_icons::lookup(n).with_size(size).with_cache().find())
    })?;
    Some(recolored(&file, text).and_then(|u| u.strip_prefix("file://").map(PathBuf::from)).unwrap_or(file))
}

pub fn uri(p: &Path) -> String {
    format!("file://{}", p.display())
}

fn special_folder_icon(p: &Path) -> Option<&'static str> {
    let home = dirs::home_dir()?;
    if p == home {
        return Some("user-home");
    }
    let pairs = [
        (dirs::desktop_dir(), "user-desktop"),
        (dirs::document_dir(), "folder-documents"),
        (dirs::download_dir(), "folder-download"),
        (dirs::audio_dir(), "folder-music"),
        (dirs::picture_dir(), "folder-pictures"),
        (dirs::video_dir(), "folder-videos"),
        (dirs::template_dir(), "folder-templates"),
        (dirs::public_dir(), "folder-publicshare"),
    ];
    pairs.into_iter().find(|(d, _)| d.as_deref() == Some(p)).map(|(_, i)| i)
}

/// GTK keeps these semantic colours in symbolic icons (warning, error,
/// success); everything else is the foreground.
const SEMANTIC: [&str; 8] = ["f57900", "ff7800", "cc0000", "e01b24", "c01c28", "73d216", "33d17a", "4e9a06"];

/// A copy of a monochrome SVG icon in `color`, cached on disk. None if the
/// icon isn't monochrome (or isn't an SVG), so it's used as is.
pub fn recolored(path: &Path, [r, g, b]: [u8; 3]) -> Option<String> {
    use std::hash::{Hash, Hasher};
    if path.extension()? != "svg" {
        return None;
    }
    let svg = std::fs::read_to_string(path).ok()?;
    let hex = format!("{r:02x}{g:02x}{b:02x}");
    let symbolic = path.file_stem()?.to_string_lossy().ends_with("-symbolic");
    let out = if symbolic {
        replace_hex_colors(&svg, &hex)
    } else if let Some(i) = svg.find(".ColorScheme-Text") {
        // KDE: only the text colour in the stylesheet is the foreground.
        let rule_end = i + svg[i..].find('}')?;
        let rule = &svg[i..rule_end];
        let fixed = replace_hex_colors(rule, &hex);
        format!("{}{}{}", &svg[..i], fixed, &svg[rule_end..])
    } else {
        return None;
    };
    let mut h = std::collections::hash_map::DefaultHasher::new();
    path.hash(&mut h);
    hex.hash(&mut h);
    let dir = dirs::cache_dir()?.join("polka/ui-icons");
    std::fs::create_dir_all(&dir).ok()?;
    let file = dir.join(format!("{:016x}.svg", h.finish()));
    if !file.exists() {
        std::fs::write(&file, out).ok()?;
    }
    Some(uri(&file))
}

/// Replace `#rgb` / `#rrggbb` colours (not ids like url(#a1)) with `hex`.
fn replace_hex_colors(s: &str, hex: &str) -> String {
    let b = s.as_bytes();
    let mut out = String::with_capacity(s.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'#' {
            let n = b[i + 1..].iter().take_while(|c| c.is_ascii_alphanumeric()).count();
            let digits = &s[i + 1..i + 1 + n];
            let prev = if i > 0 { b[i - 1] } else { b' ' };
            let is_color = (n == 6 || n == 3) && digits.bytes().all(|c| c.is_ascii_hexdigit()) && prev != b'(';
            if is_color && !SEMANTIC.contains(&digits.to_lowercase().as_str()) {
                out.push('#');
                out.push_str(hex);
                i += 1 + n;
                continue;
            }
        }
        let ch = s[i..].chars().next().unwrap();
        out.push(ch);
        i += ch.len_utf8();
    }
    out
}

#[cfg(test)]
mod recolor_tests {
    #[test]
    fn replaces_colors_not_ids() {
        let s = r##"<path fill="#bebebe" style="stroke:#222"/><use href="url(#abc)"/><path fill="#cc0000"/>"##;
        let r = super::replace_hex_colors(s, "ffffff");
        assert_eq!(r, r##"<path fill="#ffffff" style="stroke:#ffffff"/><use href="url(#abc)"/><path fill="#cc0000"/>"##);
    }
}

/// Icons of one colour variant; `color` None = the plain ones.
pub struct IconGroup {
    pub color: Option<String>,
    pub names: Vec<String>,
}

fn icon_roots() -> Vec<PathBuf> {
    let mut roots: Vec<PathBuf> = Vec::new();
    if let Some(d) = dirs::data_dir() {
        roots.push(d.join("icons"));
    }
    if let Some(h) = dirs::home_dir() {
        roots.push(h.join(".icons"));
    }
    let sys = std::env::var("XDG_DATA_DIRS").unwrap_or_else(|_| "/usr/local/share:/usr/share".into());
    roots.extend(sys.split(':').filter(|s| !s.is_empty()).map(|s| Path::new(s).join("icons")));
    roots
}

/// The installed sibling of `theme` that suits a light or dark look.
pub fn variant(theme: &str, dark: bool) -> String {
    let lower = theme.to_lowercase();
    let cands: Vec<String> = if dark {
        match lower.strip_suffix("-light") {
            Some(_) => vec![theme[..theme.len() - 6].to_string(), format!("{}-Dark", &theme[..theme.len() - 6])],
            None => Vec::new(),
        }
    } else {
        match lower.strip_suffix("-dark") {
            Some(_) => vec![theme[..theme.len() - 5].to_string(), format!("{}-Light", &theme[..theme.len() - 5])],
            None => Vec::new(),
        }
    };
    cands.into_iter().find(|c| !theme_dirs(c).is_empty()).unwrap_or_else(|| theme.to_string())
}

/// `name` from `theme` at about `size`. The theme's own picture wins, as
/// the spec has it, unless it's far too small (Infinity has its folders
/// only as 16–24 px outlines): then its blue folders for its plain ones,
/// else one the right size from the themes it inherits, as KDE picks them.
pub fn sized(theme: &str, name: &str, size: u16) -> Option<PathBuf> {
    let own = freedesktop_icons::lookup(name).with_theme(theme).with_size(size).with_cache().find()?;
    if !too_small(&own, size) {
        return Some(own);
    }
    // Its folders in their usual blue, in the theme's own style.
    let blue = tinted(name, "blue").and_then(|b| freedesktop_icons::lookup(&b).with_theme(theme).with_size(size).with_cache().find()).filter(|p| !too_small(p, size) && theme_root(p).is_some() && theme_root(p) == theme_root(&own));
    if blue.is_some() {
        return blue;
    }
    let better = theme_chain(theme).into_iter().find_map(|t| {
        freedesktop_icons::lookup(name).with_theme(&t).with_size(size).with_cache().find().filter(|p| !too_small(p, size))
    });
    Some(better.unwrap_or(own))
}

/// The themes `theme` inherits, nearest first, hicolor last.
fn theme_chain(theme: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    let mut queue = std::collections::VecDeque::from([theme.to_string()]);
    while let Some(t) = queue.pop_front() {
        for dir in theme_dirs(&t) {
            let Ok(idx) = std::fs::read_to_string(dir.join("index.theme")) else { continue };
            if let Some(inh) = idx.lines().find_map(|l| l.trim().strip_prefix("Inherits=")) {
                for p in inh.split(',').map(|s| s.trim().trim_matches('"').to_string()) {
                    if !p.is_empty() && p != theme && p != "hicolor" && !out.contains(&p) {
                        out.push(p.clone());
                        queue.push_back(p);
                    }
                }
            }
        }
    }
    out.push("hicolor".into());
    out
}

/// A fixed-size picture under half the size wanted (scalable ones never;
/// pictures from 48 px up are drawn for big sizes, 16–32 px ones are
/// panel glyphs: Infinity's 22 px folder outlines for 64 aren't fine).
fn too_small(path: &Path, want: u16) -> bool {
    dir_size(path).is_some_and(|(px, scalable)| !scalable && px <= 32 && px * 2 < want)
}

/// The theme folder a picture lies in (the one with index.theme).
fn theme_root(path: &Path) -> Option<&Path> {
    path.ancestors().skip(2).take(3).find(|a| a.join("index.theme").is_file())
}

/// The size (times its scale) the theme's index gives the picture's folder,
/// and whether it scales.
fn dir_size(path: &Path) -> Option<(u16, bool)> {
    static INDEX: std::sync::LazyLock<std::sync::Mutex<HashMap<PathBuf, HashMap<String, (u16, bool)>>>> = std::sync::LazyLock::new(Default::default);
    let dir = path.parent()?;
    let root = theme_root(path)?;
    let rel = dir.strip_prefix(root).ok()?.to_string_lossy().into_owned();
    let mut cache = INDEX.lock().ok()?;
    let sections = cache.entry(root.to_path_buf()).or_insert_with(|| {
        let text = std::fs::read_to_string(root.join("index.theme")).unwrap_or_default();
        let mut out = HashMap::new();
        let (mut cur, mut size, mut scale, mut scalable) = (None::<String>, 0u16, 1u16, false);
        let flush = |cur: &Option<String>, size: u16, scale: u16, scalable: bool, out: &mut HashMap<String, (u16, bool)>| {
            if let Some(c) = cur {
                if size > 0 {
                    // (A folder listed twice: the bigger, scalable first.)
                    let new = (size.saturating_mul(scale.max(1)), scalable);
                    let e = out.entry(c.clone()).or_insert(new);
                    if (new.1, new.0) > (e.1, e.0) {
                        *e = new;
                    }
                }
            }
        };
        for line in text.lines().map(str::trim) {
            if let Some(name) = line.strip_prefix('[').and_then(|l| l.strip_suffix(']')) {
                flush(&cur, size, scale, scalable, &mut out);
                cur = Some(name.to_string());
                (size, scale, scalable) = (0, 1, false);
            } else if let Some((k, v)) = line.split_once('=') {
                match k.trim() {
                    "Size" => size = v.trim().parse().unwrap_or(0),
                    "Scale" => scale = v.trim().parse().unwrap_or(1),
                    "Type" => scalable = v.trim().eq_ignore_ascii_case("scalable"),
                    _ => {}
                }
            }
        }
        flush(&cur, size, scale, scalable, &mut out);
        out
    });
    sections.get(&rel).copied()
}

pub fn theme_dirs(theme: &str) -> Vec<PathBuf> {
    icon_roots().into_iter().map(|r| r.join(theme)).filter(|d| d.is_dir()).collect()
}

/// Icon names under any `places` directory (theme/64x64/places,
/// theme/places/64, theme/scalable/places…).
fn collect_places(dir: &Path, depth: usize, in_places: bool, out: &mut std::collections::BTreeSet<String>) {
    let Ok(rd) = std::fs::read_dir(dir) else { return };
    for e in rd.flatten() {
        let p = e.path();
        let name = e.file_name().to_string_lossy().into_owned();
        if p.is_dir() {
            if depth < 3 {
                collect_places(&p, depth + 1, in_places || name == "places", out);
            }
        } else if in_places && p.exists() {
            // (exists() follows links: a theme's broken ones show nothing.)
            if let Some(stem) = name.strip_suffix(".svg").or_else(|| name.strip_suffix(".png")) {
                if !stem.ends_with("-symbolic") && !stem.contains("-open") && !stem.contains("drag-accept") {
                    out.insert(stem.to_string());
                }
            }
        }
    }
}


/// Folder-ish icons a theme ships in its "places" context, grouped by
/// colour variant.
pub fn place_icons_in(theme: &str) -> Vec<IconGroup> {
    let mut names = std::collections::BTreeSet::new();
    let mut queue = vec![theme.to_string()];
    let mut seen = HashSet::new();
    while let Some(t) = queue.pop() {
        if t == "hicolor" || !seen.insert(t.clone()) {
            continue;
        }
        for dir in theme_dirs(&t) {
            collect_places(&dir, 0, false, &mut names);
            if let Ok(idx) = std::fs::read_to_string(dir.join("index.theme")) {
                if let Some(inh) = idx.lines().find_map(|l| l.strip_prefix("Inherits=")) {
                    queue.extend(inh.split(',').map(|s| s.trim().to_string()));
                }
            }
        }
    }
    group_by_color(names.into_iter().collect())
}

/// A folder icon name in a colour variant: folder → folder-<c>,
/// folder-documents → folder-<c>-documents, user-home → user-<c>-home
/// (Papirus' naming).
pub fn tinted(name: &str, c: &str) -> Option<String> {
    match name {
        "folder" | "inode-directory" => Some(format!("folder-{c}")),
        _ => {
            if let Some(rest) = name.strip_prefix("folder-") {
                Some(format!("folder-{c}-{rest}"))
            } else if name.starts_with("user-home") || name.starts_with("user-desktop") {
                Some(format!("user-{c}-{}", &name[5..]))
            } else {
                None
            }
        }
    }
}

/// Trash icon names anywhere in a theme folder, with the files they are
/// (links followed: themes often point all of them at one picture).
pub fn collect_trash(dir: &Path, depth: usize, out: &mut HashMap<String, HashSet<PathBuf>>) {
    let Ok(rd) = std::fs::read_dir(dir) else { return };
    for e in rd.flatten() {
        let p = e.path();
        let name = e.file_name().to_string_lossy().into_owned();
        if p.is_dir() {
            if depth < 3 {
                collect_trash(&p, depth + 1, out);
            }
        } else if TRASH_FAMILIES.iter().any(|f| name.starts_with(f)) {
            let stem = name.strip_suffix(".svg").or_else(|| name.strip_suffix(".png"));
            if let (Some(stem), Ok(real)) = (stem, p.canonicalize()) {
                out.entry(stem.to_string()).or_default().insert(real);
            }
        }
    }
}

/// Old GNOME names that come as empty, half-full (the bare name) and full.
const TRASH_FAMILIES: [&str; 2] = ["gnome-stock-trash", "gnome-trash"];

/// Empty, half-full and full trash icons, when a family has all three and
/// the half-full one is a picture of its own.
pub fn trash_set(names: &HashMap<String, HashSet<PathBuf>>) -> Option<[String; 3]> {
    TRASH_FAMILIES.iter().find_map(|f| {
        let empty = names.get_key_value(&format!("{f}-empty"))?;
        let full = names.get_key_value(&format!("{f}-full"))?;
        let half = [f.to_string(), format!("{f}-half"), format!("{f}-half-full")].into_iter().find_map(|n| names.get_key_value(&n))?;
        half.1.is_disjoint(empty.1).then_some(())?;
        half.1.is_disjoint(full.1).then_some(())?;
        Some([empty.0.clone(), half.0.clone(), full.0.clone()])
    })
}

/// Split `folder-<colour>-<kind>` variants into groups. A segment counts as a
/// colour when `folder-<c>` exists and at least five `folder-<c>-*` do.
fn group_by_color(names: Vec<String>) -> Vec<IconGroup> {
    let set: HashSet<&str> = names.iter().map(String::as_str).collect();
    let mut colors: Vec<String> = Vec::new();
    for n in &names {
        let Some(c) = n.strip_prefix("folder-") else { continue };
        if c.contains('-') || colors.iter().any(|x| x == c) {
            continue;
        }
        let prefix = format!("folder-{c}-");
        if names.iter().filter(|m| m.starts_with(&prefix)).count() >= 5 && set.contains(n.as_str()) {
            colors.push(c.to_string());
        }
    }
    let color_of = |n: &str| -> Option<usize> {
        colors.iter().position(|c| n == format!("folder-{c}") || n.starts_with(&format!("folder-{c}-")))
    };
    let mut plain = Vec::new();
    let mut groups: Vec<Vec<String>> = vec![Vec::new(); colors.len()];
    for n in &names {
        match color_of(n) {
            Some(i) => groups[i].push(n.clone()),
            None => plain.push(n.clone()),
        }
    }
    // Folders first in each group.
    let order = |v: &mut Vec<String>| v.sort_by_key(|n| (!n.starts_with("folder"), n.clone()));
    order(&mut plain);
    let mut out = vec![IconGroup { color: None, names: plain }];
    for (c, mut g) in colors.into_iter().zip(groups) {
        order(&mut g);
        out.push(IconGroup { color: Some(c), names: g });
    }
    out
}

#[cfg(test)]
mod group_tests {
    #[test]
    fn colour_variants_are_grouped() {
        let mut names: Vec<String> = ["folder", "folder-documents", "user-home", "folder-red"].map(String::from).to_vec();
        for k in ["documents", "music", "pictures", "videos", "download"] {
            names.push(format!("folder-red-{k}"));
        }
        names.push("folder-documents-x".into()); // not a colour: no bare "folder-documents-..." group of 5
        names.sort();
        let g = super::group_by_color(names);
        assert_eq!(g.len(), 2);
        assert_eq!(g[1].color.as_deref(), Some("red"));
        assert_eq!(g[1].names.len(), 6);
        assert!(g[0].names.contains(&"folder-documents".to_string()));
        assert!(g[0].names.contains(&"user-home".to_string()));
        assert_eq!(g[0].names[0], "folder");
    }
}

pub struct ThemeInfo {
    /// Directory name, which is what lookups use.
    pub id: String,
    pub name: String,
}

/// Installed icon themes (not cursor-only ones), user dirs first.
pub fn installed_themes() -> Vec<ThemeInfo> {
    let mut roots: Vec<PathBuf> = Vec::new();
    if let Some(d) = dirs::data_dir() {
        roots.push(d.join("icons"));
    }
    if let Some(h) = dirs::home_dir() {
        roots.push(h.join(".icons"));
    }
    let sys = std::env::var("XDG_DATA_DIRS").unwrap_or_else(|_| "/usr/local/share:/usr/share".into());
    roots.extend(sys.split(':').filter(|s| !s.is_empty()).map(|s| Path::new(s).join("icons")));

    let mut seen = HashSet::new();
    let mut out = Vec::new();
    for root in roots {
        let Ok(rd) = std::fs::read_dir(&root) else { continue };
        for e in rd.flatten() {
            let id = e.file_name().to_string_lossy().into_owned();
            if id == "hicolor" || id == "default" || seen.contains(&id) {
                continue;
            }
            let Ok(text) = std::fs::read_to_string(e.path().join("index.theme")) else { continue };
            let mut name = None;
            let mut has_dirs = false;
            let mut hidden = false;
            let mut in_main = false;
            for line in text.lines() {
                let line = line.trim();
                if line.starts_with('[') {
                    in_main = line == "[Icon Theme]";
                    continue;
                }
                let Some((k, v)) = line.split_once('=').filter(|_| in_main) else { continue };
                match k.trim() {
                    "Name" => name = Some(v.trim().to_string()),
                    "Directories" => has_dirs = v.split(',').any(|d| !d.trim().is_empty()),
                    "Hidden" => hidden = v.trim() == "true",
                    _ => {}
                }
            }
            // Cursor themes have no icon directories. GNOME marks Adwaita
            // hidden, but it's a complete theme people do pick.
            if !has_dirs || (hidden && id != "Adwaita") {
                continue;
            }
            seen.insert(id.clone());
            out.push(ThemeInfo { name: name.filter(|n| !n.is_empty()).unwrap_or_else(|| id.clone()), id });
        }
    }
    out.sort_by_key(|t| t.name.to_lowercase());
    out
}

/// Icon theme from gsettings, then GTK/KDE config files.
pub fn detect_theme() -> Option<String> {
    // In a Flatpak gsettings reads the sandbox's own (empty) settings; the
    // settings portal has the desktop's.
    if crate::sandbox::flatpak() {
        let out = std::process::Command::new("gdbus")
            .args(["call", "--session", "--dest", "org.freedesktop.portal.Desktop", "--object-path", "/org/freedesktop/portal/desktop"])
            .args(["--method", "org.freedesktop.portal.Settings.ReadOne", "org.gnome.desktop.interface", "icon-theme"])
            .output()
            .ok()
            .map(|o| String::from_utf8_lossy(&o.stdout).into_owned())
            .unwrap_or_default();
        // (<<'Papirus-Dark'>>,)
        if let Some(name) = out.split('\'').nth(1).filter(|n| !n.is_empty()) {
            return Some(name.to_string());
        }
    } else if let Ok(out) = std::process::Command::new("gsettings")
        .args(["get", "org.gnome.desktop.interface", "icon-theme"])
        .output()
    {
        let s = String::from_utf8_lossy(&out.stdout).trim().trim_matches('\'').to_string();
        if out.status.success() && !s.is_empty() {
            return Some(s);
        }
    }
    let cfg = dirs::config_dir()?;
    for (file, key) in [
        ("gtk-3.0/settings.ini", "gtk-icon-theme-name"),
        ("gtk-4.0/settings.ini", "gtk-icon-theme-name"),
        ("kdeglobals", "Theme"),
    ] {
        if let Ok(text) = std::fs::read_to_string(cfg.join(file)) {
            for line in text.lines() {
                if let Some((k, v)) = line.split_once('=') {
                    if k.trim() == key && !v.trim().is_empty() {
                        return Some(v.trim().to_string());
                    }
                }
            }
        }
    }
    None
}

/// Icon= of a .desktop file: absolute path -> uri, otherwise the bare name.
pub fn desktop_icon(path: &Path) -> Option<String> {
    let text = std::fs::read_to_string(path).ok()?;
    let mut in_main = false;
    for line in text.lines() {
        let line = line.trim();
        if line.starts_with('[') {
            in_main = line == "[Desktop Entry]";
            continue;
        }
        if in_main {
            if let Some(v) = line.strip_prefix("Icon=") {
                let v = v.trim();
                if v.starts_with('/') {
                    return Path::new(v).exists().then(|| uri(Path::new(v)));
                }
                return (!v.is_empty()).then(|| v.to_string());
            }
        }
    }
    None
}

/// Extract the largest icon from a PE file into the cache dir, as PNG.
pub fn exe_icon(path: &Path) -> Option<PathBuf> {
    use std::hash::{Hash, Hasher};
    let meta = std::fs::metadata(path).ok()?;
    let mut h = std::collections::hash_map::DefaultHasher::new();
    path.hash(&mut h);
    meta.len().hash(&mut h);
    meta.modified().ok().hash(&mut h);
    let cache = dirs::cache_dir()?.join("polka/exe-icons");
    let out = cache.join(format!("{:016x}.png", h.finish()));
    let miss = cache.join(format!("{:016x}.none", h.finish()));
    if out.exists() {
        return Some(out);
    }
    if miss.exists() || meta.len() > 1 << 30 {
        return None;
    }
    std::fs::create_dir_all(&cache).ok()?;
    let r = extract_pe_icon(path).and_then(|img| img.save(&out).ok().map(|_| out.clone()));
    if r.is_none() {
        let _ = std::fs::write(&miss, b"");
    }
    r
}

fn extract_pe_icon(path: &Path) -> Option<image::DynamicImage> {
    let map = pelite::FileMap::open(path).ok()?;
    let pe = pelite::PeFile::from_bytes(&map).ok()?;
    let res = pe.resources().ok()?;
    let (_, group) = res.icons().flatten().next()?;
    // Best first: biggest, then deepest colour. 0 in the header means 256.
    let mut entries: Vec<_> = group.entries().iter().collect();
    let dim = |w: u8| if w == 0 { 256 } else { w as u32 };
    entries.sort_by_key(|e| std::cmp::Reverse((dim(e.bWidth), e.wBitCount)));
    entries.into_iter().find_map(|e| decode_icon_image(group.image(e.nId).ok()?))
}

/// One icon image from a PE resource: either a PNG or a headerless DIB.
fn decode_icon_image(data: &[u8]) -> Option<image::DynamicImage> {
    if data.starts_with(b"\x89PNG") {
        // Not via the ICO decoder: it rejects non-RGBA PNGs.
        return image::load_from_memory_with_format(data, image::ImageFormat::Png).ok();
    }
    // Wrap the DIB in a one-entry .ico so the ICO decoder handles masks/bpp.
    if data.len() < 16 {
        return None;
    }
    let w = u32::from_le_bytes(data[4..8].try_into().ok()?);
    let h = u32::from_le_bytes(data[8..12].try_into().ok()?) / 2;
    let bpp = u16::from_le_bytes(data[14..16].try_into().ok()?);
    let mut ico = Vec::with_capacity(22 + data.len());
    ico.extend_from_slice(&[0, 0, 1, 0, 1, 0]);
    ico.push(if w >= 256 { 0 } else { w as u8 });
    ico.push(if h >= 256 { 0 } else { h as u8 });
    ico.extend_from_slice(&[0, 0, 1, 0]);
    ico.extend_from_slice(&bpp.to_le_bytes());
    ico.extend_from_slice(&(data.len() as u32).to_le_bytes());
    ico.extend_from_slice(&22u32.to_le_bytes());
    ico.extend_from_slice(data);
    image::load_from_memory_with_format(&ico, image::ImageFormat::Ico).ok()
}

#[cfg(test)]
mod tests {
    #[test]
    fn trash_families() {
        let set = |a: &[(&str, &str)]| a.iter().map(|(n, f)| (n.to_string(), HashSet::from([PathBuf::from(f)]))).collect::<HashMap<_, _>>();
        use std::collections::{HashMap, HashSet};
        use std::path::PathBuf;
        let own = set(&[("gnome-stock-trash", "half.svg"), ("gnome-stock-trash-empty", "e.svg"), ("gnome-stock-trash-full", "f.svg")]);
        assert_eq!(super::trash_set(&own), Some(["gnome-stock-trash-empty".into(), "gnome-stock-trash".into(), "gnome-stock-trash-full".into()]));
        // Papirus and Win11 here: the bare name is the empty bin again.
        let linked = set(&[("gnome-stock-trash", "user-trash.svg"), ("gnome-stock-trash-empty", "user-trash.svg"), ("gnome-stock-trash-full", "user-trash-full.svg")]);
        assert_eq!(super::trash_set(&linked), None);
    }

    /// Sizes from the theme's index (Infinity's folders: fixed 16–24 px
    /// only), and which are too small for a big tile.
    #[test]
    fn small_fixed_pictures() {
        let root = std::env::temp_dir().join(format!("polka-theme-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let t = root.join("Tiny");
        for d in ["places/22", "places/32@2", "places/64", "apps/scalable", "scalable/places", "loose"] {
            std::fs::create_dir_all(t.join(d)).unwrap();
            std::fs::write(t.join(d).join("folder.svg"), "<svg/>").unwrap();
        }
        std::fs::write(
            t.join("index.theme"),
            "[Icon Theme]\nName=Tiny\nInherits=\"breeze\",hicolor\nDirectories=places/22,places/32@2,places/64,apps/scalable,scalable/places\n\n[places/64]\nSize=64\nType=Fixed\n\n[apps/scalable]\nSize=128\nType=Scalable\n\n[apps/scalable]\nSize=16\nType=Fixed\n\n[places/22]\nSize=22\nType=Fixed\n\n[places/32@2]\nSize=32\nScale=2\nType=Fixed\n\n[scalable/places]\nSize=64\nType=Scalable\nMinSize=8\nMaxSize=512\n",
        )
        .unwrap();
        let at = |d: &str| t.join(d).join("folder.svg");
        assert_eq!(super::dir_size(&at("places/22")), Some((22, false)));
        assert_eq!(super::dir_size(&at("places/32@2")), Some((64, false)));
        assert_eq!(super::dir_size(&at("scalable/places")), Some((64, true)));
        assert_eq!(super::dir_size(&at("loose")), None);
        assert!(super::too_small(&at("places/22"), 64) && super::too_small(&at("places/22"), 88));
        assert!(!super::too_small(&at("places/22"), 32), "a list's 32 px row takes 22 px pictures");
        assert!(!super::too_small(&at("places/32@2"), 88));
        // Drawn for big sizes: fine blown up (Vivid's folders are 64 px).
        assert!(!super::too_small(&at("places/64"), 128) && !super::too_small(&at("places/64"), 256));
        // Listed twice (Nordic-Slot): the scalable one counts.
        assert_eq!(super::dir_size(&at("apps/scalable")), Some((128, true)));
        assert!(!super::too_small(&at("scalable/places"), 256));
        assert!(!super::too_small(&at("loose"), 256), "not in the index: left as found");
        assert_eq!(super::theme_root(&at("places/22")), Some(t.as_path()));
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    #[ignore]
    fn exe_icon_extracts() {
        // Colon-separated list of .exe paths.
        let list = std::env::var("POLKA_TEST_EXE").expect("POLKA_TEST_EXE");
        for p in list.split(':') {
            let img = super::extract_pe_icon(std::path::Path::new(p));
            let img = img.unwrap_or_else(|| panic!("no icon in {p}"));
            eprintln!("{p}: {}x{}", img.width(), img.height());
        }
    }
}
