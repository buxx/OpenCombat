use eframe::egui;

/// What is sent, shown to the player
pub const DESCRIPTION: &str = "Open Combat can send anonymous usage reports to help improve the \
     game: kind of game played (solo, multiplayer), battle and map, whether the battle was left \
     before its end, error messages and crash messages. Nothing identifying you is sent (no name, \
     no address, file paths of your home folder are removed). You can change your choice later \
     in the \"Other\" menu.";

/// Show the popin asking the player. Player choice, once answered.
pub fn ask(ctx: &egui::Context) -> Option<bool> {
    let mut answer = None;

    egui::Window::new("Anonymous usage reports")
        .collapsible(false)
        .resizable(false)
        .anchor(egui::Align2::CENTER_CENTER, egui::Vec2::ZERO)
        .show(ctx, |ui| {
            ui.set_max_width(450.0);
            ui.label(DESCRIPTION);
            ui.add_space(4.0);
            ui.horizontal_wrapped(|ui| {
                ui.label("Open Combat is open source: you can verify how reports work in");
                ui.hyperlink_to("its source code", crate::REPOSITORY_URL);
                ui.label(".");
            });
            ui.add_space(8.0);
            ui.horizontal(|ui| {
                if ui.button("Send anonymous reports").clicked() {
                    answer = Some(true);
                }
                if ui.button("Don't send").clicked() {
                    answer = Some(false);
                }
            });
        });

    answer
}
