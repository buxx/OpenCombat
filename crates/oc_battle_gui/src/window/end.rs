use bevy::{app::AppExit, prelude::*};
use bevy_egui::{EguiContexts, EguiPrimaryContextPass, egui};

use crate::window::{ActiveWindow, widgets};

#[derive(Resource, Default)]
pub struct BattleEnd {
    /// Server sent the battle summary: battle end is persisted, application can exit
    pub resumed: bool,
}

pub(super) fn plugin(app: &mut App) {
    app.init_resource::<BattleEnd>().add_systems(
        EguiPrimaryContextPass,
        show.run_if(in_state(ActiveWindow::BattleEnd)),
    );
}

fn show(mut contexts: EguiContexts, mut commands: Commands, end: Res<BattleEnd>) -> Result {
    let ctx = contexts.ctx_mut()?;
    widgets::centered(ctx, "BattleEnd").show(ctx, |ui| {
        ui.label("Battle is end");
        if !end.resumed {
            ui.horizontal(|ui| {
                ui.spinner();
                ui.label("Saving battle ...");
            });
        }
        if ui
            .add_enabled(end.resumed, egui::Button::new("Close"))
            .clicked()
        {
            commands.write_message(AppExit::Success);
        }
    });

    Ok(())
}
