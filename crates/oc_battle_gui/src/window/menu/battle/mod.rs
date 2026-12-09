use bevy::{app::AppExit, prelude::*};
use bevy_egui::{EguiContexts, egui};
use oc_physics::fx::SoundBus;

use crate::{
    fx::{BusVolumes, SetBusVolume, SetMasterVolume},
    window::UnmountedWindow,
};

/// Used to cache battle menu window when not displayed
#[derive(Resource, Deref, DerefMut, Default)]
pub struct BattleMenuWindow(pub Option<Window>);

#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub enum Tab {
    #[default]
    Main,
    Sounds,
}

#[derive(Clone, Default)]
pub struct Window {
    tab: Tab,
}

impl Window {
    pub fn show(
        &mut self,
        contexts: &mut EguiContexts,
        commands: &mut Commands,
        volumes: &BusVolumes,
    ) -> Result {
        let ctx = contexts.ctx_mut()?;
        egui::Window::new("Menu")
            .pivot(egui::Align2::CENTER_CENTER)
            .default_pos(ctx.content_rect().center())
            .resizable(false)
            .collapsible(false)
            .show(ctx, |ui| {
                ui.horizontal(|ui| {
                    ui.selectable_value(&mut self.tab, Tab::Main, "Main");
                    ui.selectable_value(&mut self.tab, Tab::Sounds, "Sounds");
                });
                ui.separator();

                match self.tab {
                    Tab::Main => main(ui, commands),
                    Tab::Sounds => sounds(ui, commands, volumes),
                }
            });

        Ok(())
    }
}

fn main(ui: &mut egui::Ui, commands: &mut Commands) {
    if ui.button("Exit").clicked() {
        commands.write_message(AppExit::Success);
    }
}

/// Master and buses volumes sliders
fn sounds(ui: &mut egui::Ui, commands: &mut Commands, volumes: &BusVolumes) {
    ui.spacing_mut().slider_width = 200.0;

    let mut master = volumes.master;
    ui.add(
        egui::Slider::new(&mut master, 0.0..=3.0)
            .step_by(0.05)
            .text("Global"),
    );
    if master != volumes.master {
        commands.trigger(SetMasterVolume(master));
    }
    ui.separator();

    for bus in SoundBus::ALL {
        let before = volumes.linear(bus);
        let mut volume = before;
        ui.add(
            egui::Slider::new(&mut volume, 0.0..=3.0)
                .step_by(0.05)
                .text(format!("{bus:?}")),
        );
        if volume != before {
            commands.trigger(SetBusVolume(bus, volume));
        }
    }
}

#[derive(Debug, Default)]
pub struct BattleMenuWindowPlugin;

impl Plugin for BattleMenuWindowPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<BattleMenuWindow>()
            .add_observer(on_unmounted_window);
    }
}

fn on_unmounted_window(unmounted: On<UnmountedWindow>, mut window: ResMut<BattleMenuWindow>) {
    // Store unmounted window to reuse it later when want to display it again
    if let crate::window::Window::BattleMenu(window_) = &unmounted.0 {
        window.0 = Some(window_.clone())
    }
}
