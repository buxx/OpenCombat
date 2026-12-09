use bevy::prelude::*;
use bevy_egui::{EguiContexts, EguiPrimaryContextPass};
use oc_network::ToServer;

use crate::{
    network::output::ToServerEvent,
    window::{ActiveWindow, ToggleWindow, widgets},
};

pub(super) fn plugin(app: &mut App) {
    app.add_systems(
        EguiPrimaryContextPass,
        show.run_if(in_state(ActiveWindow::Fight)),
    );
}

fn show(mut contexts: EguiContexts, mut commands: Commands) -> Result {
    let ctx = contexts.ctx_mut()?;
    widgets::centered(ctx, "Menu").show(ctx, |ui| {
        if ui.button("Fight !").clicked() {
            commands.trigger(ToServerEvent(ToServer::Fight));
            commands.trigger(ToggleWindow(ActiveWindow::Fight));
        }
    });

    Ok(())
}
