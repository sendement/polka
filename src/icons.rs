//! Icon resolution: freedesktop icon theme lookups, `.desktop` Icon= keys and
//! icons extracted from Windows PE resources (.exe/.dll), all cached.
//! Results are `file://` URIs for egui's image loaders.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use crate::vfs::Entry;

pub use polka_core::icontheme::*;

pub struct Icons {
    /// The theme in use: the chosen one, or its light/dark sibling.
    theme: String,
    /// The theme as chosen (or detected).
    chosen: String,
    dark: bool,
    /// The UI's text colour, given to KDE's monochrome icons (as Plasma
    /// does), which are otherwise dark grey on any background.
    text: egui::Color32,
    /// icon name -> resolved uri (None = not found in any theme)
    names: HashMap<String, Option<String>>,
    /// file path -> uri for per-file icons (.desktop, .exe)
    files: Arc<Mutex<HashMap<PathBuf, Option<String>>>>,
    pending: Arc<Mutex<HashSet<PathBuf>>>,
    wake: Arc<dyn Fn() + Send + Sync>,
    thumbs: crate::thumbs::Thumbs,
    /// Thumbnail textures handed to egui, to free them in bulk.
    thumb_uris: HashSet<String>,
    /// Folders in this colour variant (folder-<c>-*), where the theme has it.
    pub folder_color: Option<String>,
    /// Folder colours each theme comes in.
    colors: HashMap<String, Vec<String>>,
    /// The theme's own empty / half-full / full trash icons, per theme.
    trash: Option<(String, Option<[String; 3]>)>,
}

impl Icons {
    pub fn new(theme: Option<String>, wake: impl Fn() + Send + Sync + 'static) -> Self {
        let wake: Arc<dyn Fn() + Send + Sync> = Arc::new(wake);
        let w = wake.clone();
        let mut icons = Self {
            thumbs: crate::thumbs::Thumbs::new(move || w()),
            thumb_uris: HashSet::new(),
            trash: None,
            folder_color: None,
            colors: HashMap::new(),
            theme: String::new(),
            chosen: theme.or_else(detect_theme).unwrap_or_else(|| "hicolor".into()),
            dark: true,
            text: egui::Color32::from_gray(220),
            names: HashMap::new(),
            files: Default::default(),
            pending: Default::default(),
            wake,
        };
        icons.theme = icons.chosen.clone();
        icons
    }

    /// Thumbnail (uri, width/height) for a real file, if one is ready.
    pub fn thumb(&mut self, path: &Path, mtime: i64) -> Option<(String, f32)> {
        let t = self.thumbs.get(path, mtime)?;
        self.thumb_uris.insert(t.0.clone());
        Some(t)
    }

    /// Drop thumbnail textures once many have piled up (big photo folders);
    /// the visible ones simply load again from the disk cache.
    pub fn trim(&mut self, ctx: &egui::Context) {
        if self.thumb_uris.len() > 1500 {
            for u in self.thumb_uris.drain() {
                ctx.forget_image(&u);
            }
        }
    }

    /// First icon from `candidates` that the theme has.
    pub fn named(&mut self, candidates: &[&str], size: u16) -> Option<String> {
        let theme = self.theme.clone();
        let color = self.folder_color.clone();
        self.named_colored(&theme, candidates, size, color.as_deref())
    }

    /// As the names say, without the folder colour (the icon picker shows
    /// each variant as it is).
    pub fn named_plain(&mut self, candidates: &[&str], size: u16) -> Option<String> {
        let theme = self.theme.clone();
        self.named_in(&theme, candidates, size)
    }

    /// Like `named`, but from any installed theme (theme picker preview).
    pub fn named_in(&mut self, theme: &str, candidates: &[&str], size: u16) -> Option<String> {
        candidates.iter().find_map(|c| self.lookup_in(theme, c, size))
    }

    /// Folder icons in `color` where the theme draws them, else as named.
    pub fn named_colored(&mut self, theme: &str, candidates: &[&str], size: u16, color: Option<&str>) -> Option<String> {
        // Only a colour the theme has; its variants from the theme itself
        // (elsewhere a folder-<c> may be some other theme's tiny outline).
        let color = color.filter(|c| self.colors_of(theme).iter().any(|x| x == c));
        candidates.iter().find_map(|c| {
            color.as_deref().and_then(|col| tinted(c, col)).and_then(|t| self.lookup_themed(theme, &t, size)).or_else(|| self.lookup_in(theme, c, size))
        })
    }

    /// The folder colours `theme` (and what it inherits) comes in.
    pub fn folder_colors(&mut self, theme: &str) -> Vec<String> {
        self.colors_of(theme).to_vec()
    }

    fn colors_of(&mut self, theme: &str) -> &[String] {
        if !self.colors.contains_key(theme) {
            let c: Vec<String> = place_icons_in(theme).into_iter().filter_map(|g| g.color).collect();
            self.colors.insert(theme.to_string(), c);
        }
        &self.colors[theme]
    }

    /// Icon for UI chrome (toolbar buttons). Tries `name` and
    /// `name-symbolic`; monochrome icons (GTK symbolic, KDE ColorScheme-Text)
    /// are recoloured to `color` so they read on any background.
    pub fn ui_icon(&mut self, candidates: &[&str], size: u16, color: egui::Color32) -> Option<String> {
        let theme = self.theme.clone();
        self.ui_icon_in(&theme, candidates, size, color)
    }

    /// The same from a given theme (and what it inherits).
    pub fn ui_icon_in(&mut self, theme: &str, candidates: &[&str], size: u16, color: egui::Color32) -> Option<String> {
        let key = format!("ui:{theme}/{}@{size}#{:?}", candidates.join(","), color.to_array());
        if let Some(v) = self.names.get(&key) {
            return v.clone();
        }
        let found = candidates.iter().find_map(|c| {
            [c.to_string(), format!("{c}-symbolic")].into_iter().find_map(|n| {
                freedesktop_icons::lookup(&n).with_theme(theme).with_size(size).with_cache().find()
            })
        });
        let uri = found.map(|p| recolored(&p, rgb(color)).unwrap_or_else(|| uri(&p)));
        self.names.insert(key, uri.clone());
        uri
    }

    /// Folder-ish icons the current theme (and the themes it inherits)
    /// ships in its "places" context, grouped by colour variant. Papirus has
    /// folder-blue-*, folder-red-*…; themes without variants give one group.
    pub fn place_icons(&self) -> Vec<IconGroup> {
        place_icons_in(&self.theme)
    }

    /// A trash icon for how full it is (0 empty, 1 half, 2 full), when the
    /// theme (or one it inherits) draws all three — gnome-stock-trash-empty,
    /// gnome-stock-trash, gnome-stock-trash-full; else None, and
    /// user-trash(-full) serve.
    pub fn trash_level(&mut self, level: usize) -> Option<String> {
        if self.trash.as_ref().is_none_or(|(t, _)| *t != self.theme) {
            let mut names = HashMap::new();
            let mut queue = vec![self.theme.clone()];
            let mut seen = HashSet::new();
            while let Some(t) = queue.pop() {
                if t == "hicolor" || !seen.insert(t.clone()) {
                    continue;
                }
                for dir in theme_dirs(&t) {
                    collect_trash(&dir, 0, &mut names);
                    if let Ok(idx) = std::fs::read_to_string(dir.join("index.theme")) {
                        if let Some(inh) = idx.lines().find_map(|l| l.strip_prefix("Inherits=")) {
                            queue.extend(inh.split(',').map(|s| s.trim().to_string()));
                        }
                    }
                }
            }
            self.trash = Some((self.theme.clone(), trash_set(&names)));
        }
        self.trash.as_ref().and_then(|(_, set)| set.as_ref()).map(|set| set[level.min(2)].clone())
    }

    /// The theme in use (its light or dark variant).
    pub fn theme_name(&self) -> &str {
        &self.theme
    }

    /// Switch themes; None follows the desktop's setting.
    pub fn set_theme(&mut self, theme: Option<String>) {
        self.chosen = theme.or_else(detect_theme).unwrap_or_else(|| "hicolor".into());
        self.theme = variant(&self.chosen, self.dark);
    }

    /// Light or dark look: themes that come in both (Papirus-Dark /
    /// Papirus, breeze-dark / breeze) switch to the matching one.
    pub fn set_dark(&mut self, dark: bool) {
        self.dark = dark;
        self.theme = variant(&self.chosen, dark);
    }

    fn lookup(&mut self, name: &str, size: u16) -> Option<String> {
        let theme = self.theme.clone();
        self.lookup_in(&theme, name, size)
    }

    /// In `theme` (and what it inherits) only.
    fn lookup_themed(&mut self, theme: &str, name: &str, size: u16) -> Option<String> {
        let key = format!("themed:{theme}/{name}@{size}");
        if let Some(v) = self.names.get(&key) {
            return v.clone();
        }
        let found = sized(theme, name, size).map(|p| recolored(&p, rgb(self.text)).unwrap_or_else(|| uri(&p)));
        self.names.insert(key, found.clone());
        found
    }

    fn lookup_in(&mut self, theme: &str, name: &str, size: u16) -> Option<String> {
        let key = format!("{theme}/{name}@{size}");
        if let Some(v) = self.names.get(&key) {
            return v.clone();
        }
        let found = sized(theme, name, size)
            .or_else(|| {
                // Some themes only ship symbolic variants for UI names.
                freedesktop_icons::lookup(name).with_size(size).with_cache().find()
            })
            .map(|p| recolored(&p, rgb(self.text)).unwrap_or_else(|| uri(&p)));
        self.names.insert(key, found.clone());
        found
    }

    /// The text colour for monochrome icons; a change looks them up again.
    pub fn set_text_color(&mut self, c: egui::Color32) {
        if self.text != c {
            self.text = c;
            self.names.clear();
        }
    }

    /// A game's icon in a Steam view, by its name there (its recordings
    /// have no folder to go by).
    pub fn for_steam(&mut self, v: crate::steam::View, name: &str, size: u16) -> Option<String> {
        let (exe, img) = crate::steam::view_icon(v, name)?;
        exe.and_then(|e| self.file_icon(&e, size)).or_else(|| img.map(|i| uri(&i)))
    }

    /// Icon for a directory entry. `path` is the real file when local, which
    /// enables per-file icons.
    pub fn for_entry(&mut self, e: &Entry, path: Option<&Path>, size: u16) -> Option<String> {
        if e.is_dir {
            // A Steam game or prefix wears the game's icon.
            // The exe's icon is the sharp one; Steam's is a small picture.
            if let Some((exe, img)) = path.and_then(crate::steam::icon) {
                if let Some(u) = exe.and_then(|e| self.file_icon(&e, size)) {
                    return Some(u);
                }
                if let Some(i) = img {
                    return Some(uri(&i));
                }
            }
            return self.named(&folder_icon_names(path), size);
        }
        // A Steam recording goes by a date, not a file name.
        if path.is_some_and(crate::steam::is_recording) {
            return self.named(&["video-x-generic", "video"], size);
        }
        let lower = e.name.to_lowercase();
        if let Some(p) = path {
            if lower.ends_with(".desktop") || lower.ends_with(".exe") || lower.ends_with(".dll") {
                if let Some(u) = self.file_icon(p, size) {
                    return Some(u);
                }
            }
        }
        let owned = file_icon_names(e);
        let refs: Vec<&str> = owned.iter().map(String::as_str).collect();
        self.named(&refs, size)
    }

    /// Per-file icon, resolved in the background. Returns None until ready.
    fn file_icon(&mut self, path: &Path, size: u16) -> Option<String> {
        let known = self.files.lock().unwrap().get(path).cloned();
        if let Some(v) = known {
            return match v {
                // .desktop entries store an icon *name*; resolve it with the theme.
                Some(s) if !s.starts_with("file://") => self.lookup(&s, size),
                other => other,
            };
        }
        if !self.pending.lock().unwrap().insert(path.to_path_buf()) {
            return None;
        }
        let path = path.to_path_buf();
        let files = self.files.clone();
        let pending = self.pending.clone();
        let wake = self.wake.clone();
        std::thread::spawn(move || {
            let lower = path.to_string_lossy().to_lowercase();
            let r = if lower.ends_with(".desktop") {
                desktop_icon(&path)
            } else {
                exe_icon(&path).map(|p| uri(&p))
            };
            files.lock().unwrap().insert(path.clone(), r);
            pending.lock().unwrap().remove(&path);
            wake();
        });
        None
    }
}

fn rgb(c: egui::Color32) -> [u8; 3] {
    [c.r(), c.g(), c.b()]
}

#[cfg(test)]
mod picker_probe {
    /// `cargo test picker_probe -- --ignored --nocapture`: names the icon
    /// picker would show blank, per installed theme.
    #[test]
    #[ignore]
    fn blanks() {
        for t in super::installed_themes() {
            let mut icons = super::Icons::new(Some(t.id.clone()), || {});
            let groups = icons.place_icons();
            let all: Vec<String> = groups.iter().flat_map(|g| g.names.clone()).collect();
            let missing: Vec<&String> = all.iter().filter(|n| {
                match icons.named(&[n.as_str()], 64) {
                    None => true,
                    Some(u) => !std::path::Path::new(u.trim_start_matches("file://")).exists(),
                }
            }).collect();
            println!("{:<28} {:>5} names, {:>4} blank  {:?}", t.id, all.len(), missing.len(), missing.iter().take(4).collect::<Vec<_>>());
        }
    }
}
