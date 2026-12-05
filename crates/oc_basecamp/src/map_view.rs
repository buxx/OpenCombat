use std::path::Path;

use eframe::egui;

const MAX_SIZE: f32 = 700.;

pub fn button(ui: &mut egui::Ui, id_salt: &str, path: &Path) {
    let open_id = egui::Id::new(("map_view_open", id_salt));
    let mut open = ui.data(|d| d.get_temp::<bool>(open_id)).unwrap_or(false);

    if ui.button("View map").clicked() {
        open = true;
    }

    if open {
        egui::Window::new("Map")
            .id(open_id)
            .open(&mut open)
            .collapsible(false)
            .resizable(false)
            .anchor(egui::Align2::CENTER_CENTER, egui::Vec2::ZERO)
            .show(ui.ctx(), |ui| {
                ui.add(egui::Image::new(uri(path)).max_size(egui::Vec2::splat(MAX_SIZE)));
            });
    }

    ui.data_mut(|d| d.insert_temp(open_id, open));
}

const PANEL_DEFAULT_WIDTH: f32 = 350.;

/// Right panel showing map image, with `below` contents under it
pub fn right_panel(
    ui: &mut egui::Ui,
    id_salt: &str,
    path: &Path,
    below: impl FnOnce(&mut egui::Ui),
) {
    egui::Panel::right(egui::Id::new(("map_view_panel", id_salt)))
        .resizable(true)
        .default_size(PANEL_DEFAULT_WIDTH)
        .show(ui, |ui| {
            let image = egui::Image::new(uri(path)).max_width(ui.available_width());
            ui.add(image);
            below(ui);
        });
}

fn uri(path: &Path) -> String {
    format!("file://{}", path.display())
}

pub fn forget(ctx: &egui::Context, path: &Path) {
    ctx.forget_image(&uri(path));
}
