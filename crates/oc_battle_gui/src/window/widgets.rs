use bevy::prelude::*;
use bevy_egui::egui;
use oc_physics::fx::SoundBus;

use crate::fx::{BusVolumes, SetBusVolume, SetMasterVolume};

/// Window centered on screen at its first display
pub fn centered<'a>(ctx: &egui::Context, title: &str) -> egui::Window<'a> {
    egui::Window::new(title)
        .pivot(egui::Align2::CENTER_CENTER)
        .default_pos(ctx.content_rect().center())
}

/// Master and buses volumes sliders
pub fn volume_sliders(ui: &mut egui::Ui, commands: &mut Commands, volumes: &BusVolumes) {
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
