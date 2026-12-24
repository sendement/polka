//! The Properties window: a file's or folder's facts, and for folders
//! what's inside (counted on another thread: the size, the space it takes
//! on the disk, its files and folders). Several chosen: their sum on top,
//! then each one's own.

use std::sync::Arc;

use egui::{Ui, Vec2};

use crate::i18n::tr;
pub use polka_core::measure::{Measure, Target, measure};
use polka_core::measure::{contents, disk_text, size_text};

/// One of several chosen.
pub struct Item {
    pub name: String,
    pub icon: Option<String>,
    pub kind: String,
    pub is_dir: bool,
    pub mtime: Option<i64>,
    pub m: Arc<Measure>,
}

pub struct Props {
    /// Facts that don't change (name, type, place, dates, rights).
    pub rows: Vec<(String, String)>,
    pub icon: Option<String>,
    /// One item that's a folder (its contents counted), or a file.
    pub is_dir: bool,
    pub total: Arc<Measure>,
    /// Several chosen: each one.
    pub items: Vec<Item>,
}

pub fn draw(ui: &mut Ui, p: &Props) -> bool {
    if !p.total.done() {
        ui.ctx().request_repaint_after(std::time::Duration::from_millis(150));
    }
    let w = crate::view::dialog_w().min(if p.items.is_empty() { 420.0 } else { 520.0 });
    ui.set_min_width(w);
    ui.horizontal(|ui| {
        if let Some(u) = &p.icon {
            ui.add(egui::Image::new(u.clone()).fit_to_exact_size(Vec2::splat(64.0)));
        }
        ui.label(egui::RichText::new(tr("Properties")).strong().size(18.0));
    });
    ui.add_space(8.0);
    let t = &p.total;
    let mut rows = p.rows.clone();
    // (After the name, type and place.)
    let at = rows.len().min(3);
    let mut live = vec![(tr("Size").to_string(), size_text(t, true))];
    if let Some(d) = disk_text(t) {
        live.push((tr("On disk").to_string(), d));
    }
    if p.is_dir || !p.items.is_empty() {
        live.push((tr("Contents").to_string(), contents(t)));
    }
    rows.splice(at..at, live);
    egui::Grid::new("props").num_columns(2).spacing([16.0, 6.0]).show(ui, |ui| {
        for (k, v) in &rows {
            ui.label(egui::RichText::new(k).weak());
            ui.add(egui::Label::new(v).wrap());
            ui.end_row();
        }
    });
    if !p.items.is_empty() {
        ui.add_space(10.0);
        ui.separator();
        let max_h = (ui.ctx().content_rect().height() - 380.0).max(160.0);
        egui::ScrollArea::vertical().id_salt("props-items").max_height(max_h).show(ui, |ui| {
            ui.set_min_width(w);
            for (i, it) in p.items.iter().enumerate() {
                ui.push_id(i, |ui| item(ui, it));
                ui.add_space(4.0);
            }
        });
    }
    ui.add_space(8.0);
    ui.button(tr("Close")).clicked()
}

/// One of several: its icon, name, and own figures.
fn item(ui: &mut Ui, it: &Item) {
    let vis = ui.visuals().clone();
    egui::Frame::new().fill(vis.faint_bg_color).corner_radius(6.0).inner_margin(8.0).show(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.horizontal(|ui| {
            match &it.icon {
                Some(u) => {
                    ui.add(egui::Image::new(u.clone()).fit_to_exact_size(Vec2::splat(32.0)));
                }
                None => {
                    ui.add_space(32.0);
                }
            }
            ui.vertical(|ui| {
                ui.add(egui::Label::new(egui::RichText::new(&it.name).strong()).truncate());
                let mut line = vec![it.kind.clone(), size_text(&it.m, false)];
                if let Some(d) = disk_text(&it.m) {
                    line.push(format!("{} {d}", tr("On disk").to_lowercase()));
                }
                ui.add(egui::Label::new(egui::RichText::new(line.join(" · ")).weak()).truncate());
                let mut line2 = Vec::new();
                if it.is_dir {
                    line2.push(contents(&it.m));
                }
                if let Some(t) = it.mtime {
                    line2.push(crate::app::fmt_time(t));
                }
                if !line2.is_empty() {
                    ui.add(egui::Label::new(egui::RichText::new(line2.join(" · ")).weak()).truncate());
                }
            });
        });
    });
}
