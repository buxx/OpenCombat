use bevy::prelude::*;
use bevy_egui::{EguiContexts, EguiPrimaryContextPass, egui};
use egui_dock::{DockArea, DockState, Style, TabIndex};
use oc_root::WorldConfig;
use strum::IntoEnumIterator;

use crate::{
    ingame::{
        BattlePhase,
        camera::{debug::tile::ToggleShowTiles, squad::ToggleShowFormationPositions},
        debug::visibility::ToggleShowVisibility,
    },
    states::AppState,
    window::{ActiveWindow, widgets},
};

mod end_battle;
mod snapshot;
mod tabs;

use snapshot::Refresh;
use tabs::{DebugTabs, Tab};

#[derive(Resource)]
struct DebugWindow {
    dock: DockState<Tab>,
    refresh: Refresh,
    show_tiles: bool,
    show_formation_positions: bool,
    show_visibilities: bool,
}

impl Default for DebugWindow {
    fn default() -> Self {
        Self {
            dock: DockState::new(Tab::iter().collect()),
            refresh: Refresh::default(),
            show_tiles: false,
            show_formation_positions: false,
            show_visibilities: false,
        }
    }
}

impl DebugWindow {
    fn focus_tab(&mut self, tab: Tab) {
        let found = self
            .dock
            .iter_all_tabs()
            .find(|(_, t)| **t == tab)
            .map(|(path, _)| path);

        if let Some(path) = found
            && let Some(node_tabs) = self.dock[path.surface][path.node].tabs()
            && let Some(index) = node_tabs.iter().position(|t| *t == tab)
        {
            let _ = self.dock.set_active_tab(egui_dock::TabPath {
                surface: path.surface,
                node: path.node,
                tab: TabIndex(index),
            });
        }
    }
}

#[derive(Clone, Copy)]
pub enum Shortcut {
    FireWithFirstRifle,
    LineOfView,
}

pub(super) fn plugin(app: &mut App) {
    app.init_resource::<DebugWindow>()
        .add_plugins((snapshot::plugin, tabs::plugin))
        .add_systems(
            EguiPrimaryContextPass,
            (
                show.run_if(in_state(ActiveWindow::Debug)),
                end_battle::show
                    .run_if(in_state(AppState::InGame))
                    .run_if(not(in_state(BattlePhase::End))),
            ),
        );
}

fn show(
    mut contexts: EguiContexts,
    mut window: ResMut<DebugWindow>,
    mut tabs: DebugTabs,
) -> Result {
    let Some(speed) = tabs.wcfg().map(|w| w.speed()) else {
        return Ok(());
    };
    let ctx = contexts.ctx_mut()?;
    let window = &mut *window;
    let mut speed = speed;
    let mut shortcut = None;

    widgets::centered(ctx, "Dock window")
        .default_size(egui::vec2(600.0, 400.0))
        .show(ctx, |ui| {
            ui.horizontal(|ui| {
                egui::ComboBox::from_label("Refresh every")
                    .selected_text(format!("{:?}", window.refresh))
                    .show_ui(ui, |ui| {
                        ui.selectable_value(&mut window.refresh, Refresh::EachFrame, "frame");
                        ui.selectable_value(&mut window.refresh, Refresh::X100ms, "100ms");
                        ui.selectable_value(&mut window.refresh, Refresh::X1s, "1s");
                    });

                ui.separator();

                if ui.checkbox(&mut window.show_tiles, "Tiles").changed() {
                    tabs.commands.trigger(ToggleShowTiles);
                }
                if ui
                    .checkbox(&mut window.show_formation_positions, "Formations")
                    .changed()
                {
                    tabs.commands.trigger(ToggleShowFormationPositions);
                }
                if ui
                    .checkbox(&mut window.show_visibilities, "Visibility")
                    .changed()
                {
                    tabs.commands.trigger(ToggleShowVisibility);
                }

                egui::ComboBox::from_label("Speed")
                    .selected_text(speed.to_string())
                    .show_ui(ui, |ui| {
                        for value in [0.1, 0.5, 1.0, 2.0, 5.0, 10.0] {
                            ui.selectable_value(&mut speed, value, format!("{value:.1}"));
                        }
                    });

                ui.separator();

                if ui.button("f1").clicked() {
                    shortcut = Some(Shortcut::FireWithFirstRifle);
                }
                if ui.button("f2").clicked() {
                    shortcut = Some(Shortcut::LineOfView);
                }
            });

            DockArea::new(&mut window.dock)
                .style(Style::from_egui(ctx.style_of(ctx.theme()).as_ref()))
                .show_inside(ui, &mut tabs);
        });

    WorldConfig::set_speed((speed * 10.) as u32);

    if let Some(shortcut) = shortcut {
        window.focus_tab(Tab::LeftClick);
        tabs.apply(shortcut);
    }

    Ok(())
}
