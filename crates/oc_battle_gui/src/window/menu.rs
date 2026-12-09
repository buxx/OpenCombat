use bevy::prelude::*;
use bevy_egui::{EguiContexts, EguiPrimaryContextPass};

use crate::{
    fx::BusVolumes,
    ingame::exit::ExitBattle,
    window::{ActiveWindow, ToggleWindow, widgets},
};

#[derive(Clone, Copy, Default, PartialEq, Eq)]
enum Tab {
    #[default]
    Main,
    Sounds,
}

#[derive(Resource, Default)]
struct BattleMenu {
    tab: Tab,
}

pub(super) fn plugin(app: &mut App) {
    app.init_resource::<BattleMenu>().add_systems(
        EguiPrimaryContextPass,
        show.run_if(in_state(ActiveWindow::BattleMenu)),
    );
}

fn show(
    mut contexts: EguiContexts,
    mut commands: Commands,
    mut menu: ResMut<BattleMenu>,
    volumes: Res<BusVolumes>,
) -> Result {
    let ctx = contexts.ctx_mut()?;
    let mut open = true;
    widgets::centered(ctx, "Menu")
        .resizable(false)
        .collapsible(false)
        .open(&mut open)
        .show(ctx, |ui| {
            ui.horizontal(|ui| {
                ui.selectable_value(&mut menu.tab, Tab::Main, "Main");
                ui.selectable_value(&mut menu.tab, Tab::Sounds, "Sounds");
            });
            ui.separator();

            match menu.tab {
                Tab::Main => {
                    if ui.button("Exit").clicked() {
                        commands.trigger(ExitBattle);
                    }
                }
                Tab::Sounds => {
                    ui.spacing_mut().slider_width = 200.0;
                    widgets::volume_sliders(ui, &mut commands, &volumes);
                }
            }
        });

    // Title bar cross clicked
    if !open {
        commands.trigger(ToggleWindow(ActiveWindow::BattleMenu));
    }

    Ok(())
}
