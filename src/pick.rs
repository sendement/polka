//! Choosing files for another program (see portal.rs): the ordinary window,
//! one pane, with a strip below that says what is chosen and has the
//! buttons, the name (when saving) and the program's own filters.
//!
//! Gamepad: ✕ on a file chooses it, □ marks several, Menu says "this" (the
//! folder shown, the marked ones, the name), View opens the menu.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use eframe::egui::{self, Align, Ui};

use crate::app::{App, Cmd, Focus, Menu, MenuItem, Osk, OskPurpose, Overlay, SubMenu, item, toggle};
use crate::config::Config;
use crate::i18n::tr;
use crate::portal::{Answer, Ask, Filter, Kind};
use crate::vfs::{Entry, Location};

pub struct Pick {
    pub ask: Ask,
    /// The name's field has the keyboard.
    pub typing: bool,
    /// The field gets it when the window opens.
    focus_name: bool,
    /// What was chosen (then the window closes).
    pub done: Option<Answer>,
}

// ---------------------------------------------------------------- filters

/// The files a listing shows (folders always are).
#[derive(Debug)]
pub struct Only {
    /// None: folders only.
    names: Option<regex::RegexSet>,
    /// By type: files with no ending to tell it by show too.
    bare: bool,
}

impl Only {
    pub fn shows(&self, e: &Entry) -> bool {
        if e.is_dir {
            return true;
        }
        let Some(names) = &self.names else { return false };
        let name = e.name.rsplit('/').next().unwrap_or(&e.name);
        names.is_match(name) || (self.bare && !name.trim_start_matches('.').contains('.'))
    }

    fn of(ask: &Ask) -> Option<Arc<Only>> {
        if matches!(ask.kind, Kind::Folder | Kind::SaveMany) {
            return Some(Arc::new(Only { names: None, bare: false }));
        }
        let f = ask.filters.get(ask.filter?)?;
        Self::filter(f, &mime_files()).map(Arc::new)
    }

    /// None: everything shows.
    fn filter(f: &Filter, mime: &MimeFiles) -> Option<Only> {
        let mut globs: Vec<String> = Vec::new();
        let mut bare = false;
        for (kind, p) in &f.1 {
            match kind {
                0 => globs.push(p.clone()),
                _ if matches!(p.as_str(), "*" | "*/*" | "all/all" | "all/allfiles" | "application/octet-stream") => return None,
                _ => {
                    bare = true;
                    globs.extend(mime.globs(p));
                }
            }
        }
        if globs.iter().any(|g| g == "*") || (globs.is_empty() && !bare) {
            return None;
        }
        regex::RegexSet::new(globs.iter().map(|g| glob_regex(g))).ok().map(|names| Only { names: Some(names), bare })
    }
}

/// A shell pattern (*, ?, [abc]) as a regular expression, letters of
/// either case.
fn glob_regex(g: &str) -> String {
    let mut out = String::from("(?is)^");
    let mut it = g.chars().peekable();
    while let Some(c) = it.next() {
        match c {
            '*' => out.extend(['.', '*']),
            '?' => out.push('.'),
            '[' if it.clone().any(|c| c == ']') => {
                out.push('[');
                if matches!(it.peek(), Some('!' | '^')) {
                    it.next();
                    out.push('^');
                }
                for c in it.by_ref() {
                    match c {
                        ']' => break,
                        '\\' | '[' | '&' | '~' | '^' => out.extend(['\\', c]),
                        c => out.push(c),
                    }
                }
                out.push(']');
            }
            c => out.push_str(&regex::escape(&c.to_string())),
        }
    }
    out.push('$');
    out
}

/// The system's types: their file names, other names and parents.
#[derive(Default)]
struct MimeFiles {
    globs: Vec<(String, String)>,
    aliases: Vec<(String, String)>,
    parents: Vec<(String, String)>,
}

fn mime_files() -> MimeFiles {
    let mut out = MimeFiles::default();
    let mut dirs: Vec<PathBuf> = dirs::data_dir().into_iter().collect();
    let sys = std::env::var("XDG_DATA_DIRS").ok().filter(|s| !s.is_empty()).unwrap_or_else(|| "/usr/local/share:/usr/share".into());
    dirs.extend(sys.split(':').map(PathBuf::from));
    let pairs = |p: PathBuf| -> Vec<(String, String)> {
        let s = std::fs::read_to_string(p).unwrap_or_default();
        s.lines().filter_map(|l| l.split_once(' ')).map(|(a, b)| (a.to_string(), b.trim().to_string())).collect()
    };
    for d in dirs {
        // weight:type:glob[:flags]
        for l in std::fs::read_to_string(d.join("mime/globs2")).unwrap_or_default().lines() {
            let mut p = l.split(':');
            if let (Some(_), Some(m), Some(g)) = (p.next().filter(|w| !w.starts_with('#')), p.next(), p.next()) {
                out.globs.push((m.to_string(), g.to_string()));
            }
        }
        out.aliases.extend(pairs(d.join("mime/aliases")));
        out.parents.extend(pairs(d.join("mime/subclasses")));
    }
    out
}

impl MimeFiles {
    /// The file names of a type ("image/png", "image/*") and of the types
    /// that are a kind of it (a script is text too).
    fn globs(&self, mime: &str) -> Vec<String> {
        let mime = self.aliases.iter().find(|(a, _)| a == mime).map_or(mime, |(_, m)| m);
        let mut types = vec![mime.to_string()];
        let mut i = 0;
        while i < types.len() {
            for (kid, parent) in &self.parents {
                if *parent == types[i] && !types.contains(kid) {
                    types.push(kid.clone());
                }
            }
            i += 1;
        }
        let family = mime.strip_suffix('*');
        let mut out: Vec<String> = self.globs.iter().filter(|(m, _)| types.contains(m) || family.is_some_and(|f| m.starts_with(f))).map(|(_, g)| g.clone()).collect();
        // (No such list on this system: by the usual endings.)
        if out.is_empty() {
            if let Some(v) = mime_guess::get_mime_extensions_str(mime) {
                out.extend(v.iter().map(|x| format!("*.{x}")));
            }
        }
        out
    }
}

// ---------------------------------------------------------------- where it starts

/// The folder last chosen from.
fn last_file() -> Option<PathBuf> {
    Some(dirs::cache_dir()?.join("polka/pick-folder"))
}

fn last_folder() -> Option<PathBuf> {
    use std::os::unix::ffi::OsStringExt;
    let p = PathBuf::from(std::ffi::OsString::from_vec(std::fs::read(last_file()?).ok()?));
    p.is_dir().then_some(p)
}

fn keep_folder(p: &Path) {
    use std::os::unix::ffi::OsStrExt;
    if let Some(f) = last_file() {
        if let Some(d) = f.parent() {
            let _ = std::fs::create_dir_all(d);
        }
        let _ = std::fs::write(f, p.as_os_str().as_bytes());
    }
}

fn writable(dir: &Path) -> bool {
    use std::os::unix::ffi::OsStrExt;
    std::ffi::CString::new(dir.as_os_str().as_bytes()).is_ok_and(|c| unsafe { libc::access(c.as_ptr(), libc::W_OK | libc::X_OK) } == 0)
}

// ---------------------------------------------------------------- the window

impl App {
    /// The window that chooses for a program.
    pub fn for_pick(ctx: egui::Context, mut ask: Ask) -> Self {
        let mut cfg = Config::load();
        // One pane, whatever the file manager itself has (its settings
        // keep theirs: see Config::save).
        cfg.dual_kept = Some(cfg.dual);
        cfg.dual = false;
        cfg.only = Only::of(&ask);
        let path = |u: &Option<String>| u.as_deref().and_then(crate::fm1::path_of);
        let file = path(&ask.file);
        let folder = file
            .as_deref()
            .and_then(Path::parent)
            .map(Path::to_path_buf)
            .or_else(|| path(&ask.folder))
            .filter(|p| p.is_dir())
            .or_else(last_folder);
        let name = file.as_deref().and_then(Path::file_name).map(|n| n.to_string_lossy().into_owned());
        if let (Kind::Save, true, Some(n)) = (ask.kind, ask.name.is_empty(), &name) {
            ask.name = n.clone();
        }
        let mut app = Self::build(ctx, cfg, folder);
        if let Some(i) = name.and_then(|n| app.pane().entries.iter().position(|e| e.name == n)) {
            app.pane_mut().set_cursor(i);
        }
        let focus_name = ask.kind == Kind::Save;
        app.pick = Some(Pick { ask, typing: false, focus_name, done: None });
        app
    }

    fn pick_kind(&self) -> Option<Kind> {
        self.pick.as_ref().map(|p| p.ask.kind)
    }

    /// Only one can be chosen: one is all that stays marked.
    pub fn pick_tick(&mut self) {
        let Some(p) = &self.pick else { return };
        let many = p.ask.multiple && matches!(p.ask.kind, Kind::Open | Kind::Folder);
        if many || self.pane().selected.len() < 2 {
            return;
        }
        let pane = self.pane_mut();
        let keep = pane.current().map(|e| e.name.clone()).filter(|n| pane.selected.contains(n));
        pane.selected.clear();
        pane.selected.extend(keep);
    }

    /// A click on an item: a folder to choose is the one clicked, a file
    /// lends its name.
    pub fn pick_clicked(&mut self, marking: bool) {
        let Some(kind) = self.pick_kind() else { return };
        let Some(e) = self.pane().current().cloned() else { return };
        match kind {
            Kind::Folder if !marking => {
                let pane = self.pane_mut();
                pane.selected.clear();
                pane.selected.insert(e.name);
            }
            Kind::Save if !e.is_dir => self.pick_take_name(&e),
            _ => {}
        }
    }

    fn pick_take_name(&mut self, e: &Entry) {
        if let Some(p) = &mut self.pick {
            p.ask.name = e.name.rsplit('/').next().unwrap_or(&e.name).to_string();
        }
    }

    /// ✕, Enter or a double click on a file.
    pub fn pick_file(&mut self) {
        let Some(e) = self.pane().current().cloned() else { return };
        match self.pick_kind() {
            Some(Kind::Open) => {
                // Some are marked: this one too.
                let multiple = self.pick.as_ref().is_some_and(|p| p.ask.multiple);
                let pane = self.pane_mut();
                if !multiple {
                    pane.selected.clear();
                } else if !pane.selected.is_empty() {
                    pane.selected.insert(e.name);
                }
                self.pick_confirm();
            }
            Some(Kind::Save) => {
                self.pick_take_name(&e);
                self.pick_confirm();
            }
            _ => {}
        }
    }

    /// The folders "Choose" would take: the marked ones, else the one shown.
    fn pick_folders(&self) -> Option<Vec<PathBuf>> {
        let p = self.pane();
        if p.selected.is_empty() {
            return p.loc.local_path().map(|d| vec![d.to_path_buf()]);
        }
        p.targets().iter().filter(|e| e.is_dir).map(|e| p.entry_path(e)).collect()
    }

    /// The button: what's chosen goes to the program.
    pub fn pick_confirm(&mut self) {
        let Some(pick) = &self.pick else { return };
        let (kind, name, files) = (pick.ask.kind, pick.ask.name.trim().to_string(), pick.ask.files.clone());
        let elsewhere = tr("Choose a place on the disk, not inside an archive");
        match kind {
            Kind::Open => {
                let p = self.pane();
                let picked = p.targets();
                let files: Vec<&Entry> = picked.iter().filter(|e| !e.is_dir).collect();
                if files.is_empty() {
                    // Only a folder: in there.
                    if let Some(e) = picked.first() {
                        let (loc, cfg) = (p.entry_loc(e), self.cfg.clone());
                        self.pane_mut().navigate(loc, None, &cfg);
                    }
                    return;
                }
                match files.iter().map(|e| p.entry_path(e)).collect::<Option<Vec<_>>>() {
                    Some(v) => self.pick_done(v),
                    None => self.toast(elsewhere, true),
                }
            }
            Kind::Folder => match self.pick_folders().filter(|v| !v.is_empty()) {
                Some(v) => self.pick_done(v),
                None => self.toast(elsewhere, true),
            },
            Kind::Save | Kind::SaveMany => {
                let Some(dir) = self.pane().loc.local_path().map(Path::to_path_buf) else { return self.toast(elsewhere, true) };
                if kind == Kind::Save && (name.is_empty() || name.contains('/') || name == "." || name == "..") {
                    return self.toast(tr("Type a file name"), true);
                }
                // A folder's name: in there.
                let to = dir.join(&name);
                if kind == Kind::Save && to.is_dir() {
                    let cfg = self.cfg.clone();
                    self.pane_mut().navigate(Location::Local(to), None, &cfg);
                    return;
                }
                if !writable(&dir) {
                    return self.toast(tr("Can't write to this folder"), true);
                }
                if kind == Kind::SaveMany {
                    // (Nothing there is written over.)
                    let mut out: Vec<PathBuf> = Vec::new();
                    for f in &files {
                        let base = Path::new(f).file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| "file".into());
                        let n = crate::ops::unique_name(&base, |n| dir.join(n).symlink_metadata().is_ok() || out.contains(&dir.join(n)));
                        out.push(dir.join(n));
                    }
                    return self.pick_done(out);
                }
                if to.symlink_metadata().is_ok() {
                    let items = vec![item(tr("Cancel"), Cmd::Nothing), item(tr("Replace"), Cmd::PickNow(to))];
                    self.overlay = Some(Overlay::Menu(Menu::new(format!("«{name}» {}", tr("already exists")), items)));
                    return;
                }
                self.pick_done(vec![to]);
            }
        }
    }

    pub fn pick_done(&mut self, paths: Vec<PathBuf>) {
        if let Some(d) = self.pane().loc.local_path() {
            keep_folder(d);
        }
        if let Some(p) = &mut self.pick {
            p.done = Some(Answer {
                uris: paths.iter().map(|p| crate::thumbs::file_uri(p)).collect(),
                filter: p.ask.filter,
                choices: p.ask.choices.iter().map(|(id, _, _, on)| (id.clone(), on.clone())).collect(),
            });
        }
        self.quit = true;
    }

    /// Another of the program's filters.
    pub fn pick_filter(&mut self, i: usize) {
        let Some(p) = &mut self.pick else { return };
        p.ask.filter = Some(i);
        self.cfg.only = Only::of(&p.ask);
        self.reload_all();
    }

    pub fn pick_choose(&mut self, i: usize, value: String) {
        if let Some(c) = self.pick.as_mut().and_then(|p| p.ask.choices.get_mut(i)) {
            c.3 = value;
        }
    }

    /// The name on the pad's keyboard.
    pub fn pick_name_ask(&mut self) {
        if let Some(p) = &self.pick {
            self.overlay = Some(Overlay::Osk(Osk::new(tr("File name"), &p.ask.name, OskPurpose::PickName)));
        }
    }

    /// Esc with nothing left to step out of: cancelled.
    pub fn pick_escape(&mut self) -> bool {
        let p = self.pane();
        // (A folder clicked on is only pointed at.)
        let marked = !p.selected.is_empty() && self.pick_kind() != Some(Kind::Folder);
        if self.pick.is_none() || self.overlay.is_some() || self.focus != Focus::Panes || self.cur_tab().page_shown() || marked || p.filter.is_some() || p.loc.local_path().is_none() {
            return false;
        }
        self.quit = true;
        true
    }

    /// The menu while choosing.
    pub fn pick_menu(&mut self) {
        let Some(p) = &self.pick else { return };
        let writable = self.pane().loc.dest().is_some();
        let mut items = vec![item(&self.pick_label(), Cmd::PickConfirm)];
        if p.ask.kind == Kind::Save {
            items.push(item(&format!("{}…", tr("File name")), Cmd::PickName));
        }
        items.push(item(tr("Cancel"), Cmd::Quit));
        if p.ask.filters.len() > 1 {
            items.extend(p.ask.filters.iter().enumerate().map(|(i, f)| MenuItem { keep_open: false, ..toggle(&f.0, Cmd::PickFilter(i), p.ask.filter == Some(i)) }));
        }
        for (i, (_, label, options, on)) in p.ask.choices.iter().enumerate() {
            if options.is_empty() {
                let to = if on == "true" { "false" } else { "true" };
                items.push(MenuItem { keep_open: false, ..toggle(label, Cmd::PickChoice(i, to.into()), on == "true") });
            }
            items.extend(options.iter().map(|(id, name)| MenuItem { keep_open: false, ..toggle(&format!("{label}: {name}"), Cmd::PickChoice(i, id.clone()), on == id) }));
        }
        items.extend([
            MenuItem { enabled: writable, ..item(tr("New folder"), Cmd::NewFolder) },
            item(tr("Find…"), Cmd::FindOrFilter),
            item(tr("Go to path…"), Cmd::GoTo),
            item(tr("View and sorting"), Cmd::Submenu(SubMenu::View)),
        ]);
        self.overlay = Some(Overlay::Menu(Menu::new(self.pick_title(), items)));
    }

    /// The button's text: the program's own, or what it does.
    pub fn pick_label(&self) -> String {
        match &self.pick {
            Some(p) if !p.ask.accept.is_empty() => p.ask.accept.clone(),
            Some(p) if matches!(p.ask.kind, Kind::Save | Kind::SaveMany) => tr("Save").into(),
            _ => tr("Choose").into(),
        }
    }

    pub fn pick_title(&self) -> String {
        match &self.pick {
            Some(p) if !p.ask.title.is_empty() => p.ask.title.clone(),
            _ => self.pick_label(),
        }
    }

    /// What the button would hand over, in words.
    fn pick_what(&self) -> String {
        let p = self.pane();
        let name = |p: &Path| p.file_name().map_or_else(|| p.display().to_string(), |n| n.to_string_lossy().into_owned());
        match self.pick_kind() {
            Some(Kind::Open) => {
                let v = p.targets();
                match v.iter().filter(|e| !e.is_dir).count() {
                    0 => String::new(),
                    1 => v.iter().find(|e| !e.is_dir).map(|e| e.name.rsplit('/').next().unwrap_or(&e.name).to_string()).unwrap_or_default(),
                    n => format!("{n} {}", tr("selected")),
                }
            }
            Some(Kind::Folder) => match self.pick_folders().as_deref() {
                Some([one]) => name(one),
                Some(v) if !v.is_empty() => format!("{} {}", v.len(), tr("selected")),
                _ => String::new(),
            },
            Some(Kind::SaveMany) => p.loc.local_path().map(name).unwrap_or_default(),
            _ => String::new(),
        }
    }

    /// The strip under the files.
    pub fn draw_pick(&mut self, ui: &mut Ui) {
        if self.pick.is_none() {
            return;
        }
        let (title, label, what) = (self.pick_title(), self.pick_label(), self.pick_what());
        let nothing = self.pick_kind() == Some(Kind::Open) && self.pane().current().is_none();
        let keys = self.pad_active || self.touch.active;
        let (mut run, mut ask_name) = (None, false);
        let Some(pick) = &mut self.pick else { return };
        egui::Panel::bottom("pick").frame(egui::Frame::side_top_panel(ui.style()).fill(crate::view::chrome_fill(ui.visuals()))).show_separator_line(false).show(ui, |ui| {
            ui.add_space(6.0);
            ui.horizontal(|ui| {
                ui.label(egui::RichText::new(&title).strong().size(15.0));
                if !what.is_empty() {
                    ui.add(egui::Label::new(egui::RichText::new(format!("— {what}")).size(15.0)).truncate());
                }
            });
            ui.add_space(4.0);
            ui.horizontal(|ui| {
                ui.spacing_mut().interact_size.y = 30.0;
                ui.spacing_mut().button_padding = egui::vec2(16.0, 6.0);
                ui.with_layout(egui::Layout::right_to_left(Align::Center), |ui| {
                    let fill = ui.visuals().selection.bg_fill;
                    let text = egui::RichText::new(&label).strong().color(ui.visuals().selection.stroke.color);
                    if ui.add_enabled(!nothing, egui::Button::new(text).fill(fill)).clicked() {
                        run = Some(Cmd::PickConfirm);
                    }
                    if ui.button(tr("Cancel")).clicked() {
                        run = Some(Cmd::Quit);
                    }
                    if pick.ask.filters.len() > 1 {
                        let on = pick.ask.filter.unwrap_or(0);
                        let name = pick.ask.filters.get(on).map(|f| f.0.clone()).unwrap_or_default();
                        egui::ComboBox::from_id_salt("pick-filter").width(170.0).truncate().selected_text(name).show_ui(ui, |ui| {
                            for (i, f) in pick.ask.filters.iter().enumerate() {
                                if ui.selectable_label(i == on, &f.0).clicked() {
                                    run = Some(Cmd::PickFilter(i));
                                }
                            }
                        });
                    }
                    for (i, (id, label, options, on)) in pick.ask.choices.iter().enumerate() {
                        if options.is_empty() {
                            let mut v = on == "true";
                            if ui.checkbox(&mut v, label).changed() {
                                run = Some(Cmd::PickChoice(i, v.to_string()));
                            }
                            continue;
                        }
                        let name = options.iter().find(|o| o.0 == *on).map_or(on.as_str(), |o| &o.1);
                        egui::ComboBox::from_id_salt(("pick-choice", id)).truncate().selected_text(name).show_ui(ui, |ui| {
                            for (v, name) in options {
                                if ui.selectable_label(v == on, name).clicked() {
                                    run = Some(Cmd::PickChoice(i, v.clone()));
                                }
                            }
                        });
                        ui.label(label);
                    }
                    pick.typing = false;
                    if pick.ask.kind == Kind::Save {
                        let w = ui.available_width().max(120.0);
                        let id = egui::Id::new("pick-name");
                        let out = egui::TextEdit::singleline(&mut pick.ask.name)
                            .id(id)
                            .hint_text(tr("File name"))
                            .font(egui::FontId::proportional(16.0))
                            .margin(egui::Margin::symmetric(8, 6))
                            .desired_width(w - 20.0)
                            .show(ui);
                        let r = &out.response;
                        let v = ui.visuals();
                        let edge = if r.has_focus() { v.selection.bg_fill } else { v.widgets.inactive.bg_fill };
                        ui.painter().rect_stroke(r.rect, 4.0, egui::Stroke::new(1.0, edge), egui::StrokeKind::Outside);
                        // The name without its ending chosen: typing puts
                        // another in its place.
                        if std::mem::take(&mut pick.focus_name) {
                            r.request_focus();
                            let n = crate::ops::split_ext(&pick.ask.name).0.chars().count();
                            let mut st = out.state.clone();
                            st.cursor.set_char_range(Some(egui::text::CCursorRange::two(egui::text::CCursor::new(0), egui::text::CCursor::new(n))));
                            st.store(ui.ctx(), id);
                        }
                        // The pad and a finger type on Polka's keyboard.
                        ask_name = keys && r.clicked();
                        pick.typing = r.has_focus() && !ask_name;
                    }
                });
            });
            ui.add_space(6.0);
        });
        if ask_name {
            ui.ctx().memory_mut(|m| m.surrender_focus(egui::Id::new("pick-name")));
            self.pick_name_ask();
        }
        if let Some(c) = run {
            self.run(c);
        }
    }

    /// Keys while the name is typed: the field has them, but for these.
    /// True: nothing's left for the list.
    pub fn pick_keyboard(&mut self, ctx: &egui::Context) -> bool {
        let Some(p) = &self.pick else { return false };
        // A list of filters is open: Esc and Enter are its own.
        if egui::Popup::is_any_open(ctx) {
            return true;
        }
        if !p.typing || self.overlay.is_some() {
            return false;
        }
        let hit = |k| ctx.input(|i| i.key_pressed(k));
        if hit(egui::Key::Enter) {
            self.pick_confirm();
        } else if hit(egui::Key::Escape) {
            self.quit = true;
        } else if hit(egui::Key::Tab) || hit(egui::Key::ArrowDown) || hit(egui::Key::ArrowUp) {
            // Off to the files.
            ctx.memory_mut(|m| {
                if let Some(f) = m.focused() {
                    m.surrender_focus(f);
                }
            });
            if let Some(p) = &mut self.pick {
                p.typing = false;
            }
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn file(name: &str, is_dir: bool) -> Entry {
        Entry { name: name.into(), is_dir, is_link: false, size: 0, mtime: None, mode: 0, tags: Vec::new() }
    }

    #[test]
    fn filters() {
        let mime = MimeFiles {
            globs: vec![("image/png".into(), "*.png".into()), ("image/jpeg".into(), "*.jpg".into()), ("text/plain".into(), "*.txt".into()), ("text/x-python".into(), "*.py".into())],
            aliases: vec![("image/x-png".into(), "image/png".into())],
            parents: vec![("text/x-python".into(), "text/plain".into())],
        };
        let f = |v: &[(u32, &str)]| Only::filter(&("f".into(), v.iter().map(|(k, p)| (*k, p.to_string())).collect()), &mime);
        let shown = |o: &Only, n: &str| o.shows(&file(n, false));
        // Endings, any case; GTK's way of saying so; folders always.
        let o = f(&[(0, "*.[jJ][pP][gG]"), (0, "*.tar.gz")]).unwrap();
        assert!(shown(&o, "a.JPG") && shown(&o, "sub/b.tar.gz") && !shown(&o, "a.png") && !shown(&o, "jpg") && o.shows(&file("a.png", true)));
        // Types: by another name, a family, the kinds of text.
        assert!(shown(&f(&[(1, "image/x-png")]).unwrap(), "a.png"));
        let o = f(&[(1, "image/*")]).unwrap();
        assert!(shown(&o, "a.jpg") && !shown(&o, "a.txt") && shown(&o, "README") && !shown(&o, ".a.txt"));
        assert!(shown(&f(&[(1, "text/plain")]).unwrap(), "a.py"));
        // Everything.
        assert!(f(&[(0, "*")]).is_none() && f(&[(0, "*.x"), (1, "application/octet-stream")]).is_none() && f(&[]).is_none());
        // Odd patterns don't break it.
        assert!(shown(&f(&[(0, "a[b")]).unwrap(), "a[b") && shown(&f(&[(0, "[!a].c++")]).unwrap(), "b.c++"));
        // Folders only.
        let o = Only::of(&Ask { kind: Kind::Folder, ..Default::default() }).unwrap();
        assert!(!shown(&o, "a") && o.shows(&file("d", true)));
    }
}
