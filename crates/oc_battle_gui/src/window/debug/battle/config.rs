use bevy_egui::egui;
use oc_root::WorldConfig;

impl super::Context {
    /// Edit live world config (embedded server only)
    pub fn config(&mut self, w: &WorldConfig, ui: &mut egui::Ui) {
        if !WorldConfig::live_allowed() {
            ui.label("Only available with embedded server");
            return;
        }

        if ui.button("Reset").clicked() {
            WorldConfig::set_live(None);
        }

        let mut live = w.live();
        let mut changed = false;
        egui::ScrollArea::vertical().show(ui, |ui| {
            egui::Grid::new("live_config").striped(true).show(ui, |ui| {
                live.tweak(&mut |name, value| {
                    ui.label(name);
                    ui.horizontal(|ui| {
                        value.tweak(&mut |value, integer| {
                            let speed = (value.abs() * 0.01).max(if integer { 0.1 } else { 0.001 });
                            let drag = egui::DragValue::new(value).speed(speed);
                            let drag = if integer { drag.max_decimals(0) } else { drag };
                            changed |= ui.add(drag).changed();
                        });
                    });
                    ui.end_row();
                });
            });
        });

        if changed {
            WorldConfig::set_live(Some(live));
        }
    }
}
