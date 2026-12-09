use std::fmt::Display;

use bevy::{ecs::system::SystemParam, prelude::*};
use bevy_egui::egui;
use egui_dock::TabViewer;
use oc_root::WorldConfig;
use oc_utils::let_some;
use strum_macros::EnumIter;

use crate::{fx::BusVolumes, ingame, states::GameConfig, window::widgets, world::World};

use super::{Shortcut, snapshot::DebugSnapshot};

mod components;
mod config;
mod left_click;

#[derive(Debug, Clone, Copy, PartialEq, Eq, EnumIter)]
pub enum Tab {
    States,
    Cursor,
    Components,
    LeftClick,
    Weapons,
    Mixing,
    Config,
}

impl Display for Tab {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Tab::States => "States",
            Tab::Cursor => "Cursor",
            Tab::Components => "Components",
            Tab::LeftClick => "Left click",
            Tab::Weapons => "Weapons",
            Tab::Mixing => "Mixing",
            Tab::Config => "Config",
        })
    }
}

pub(super) fn plugin(app: &mut App) {
    app.init_resource::<components::ComponentsTab>()
        .init_resource::<left_click::LeftClickTool>();
}

/// Everything tabs need to be displayed
#[derive(SystemParam)]
pub struct DebugTabs<'w, 's> {
    pub commands: Commands<'w, 's>,
    g: Res<'w, GameConfig>,
    world: Res<'w, World>,
    ingame: Res<'w, ingame::state::State>,
    volumes: Res<'w, BusVolumes>,
    snapshot: Res<'w, DebugSnapshot>,
    components: ResMut<'w, components::ComponentsTab>,
    left_click: ResMut<'w, left_click::LeftClickTool>,
}

impl DebugTabs<'_, '_> {
    pub fn wcfg(&self) -> Option<&WorldConfig> {
        self.g.0.as_ref().map(|g| &g.w)
    }

    pub fn apply(&mut self, shortcut: Shortcut) {
        let_some!(g = &self.g.0, return);
        match shortcut {
            Shortcut::FireWithFirstRifle => self.left_click.fire_with_first_rifle(&g.mod_),
            Shortcut::LineOfView => self.left_click.line_of_view(&mut self.commands),
        }
    }
}

impl TabViewer for DebugTabs<'_, '_> {
    type Tab = Tab;

    fn id(&mut self, tab: &mut Self::Tab) -> egui::Id {
        egui::Id::new(tab.to_string())
    }

    fn title(&mut self, tab: &mut Self::Tab) -> egui::WidgetText {
        tab.to_string().into()
    }

    fn ui(&mut self, ui: &mut egui::Ui, tab: &mut Self::Tab) {
        let_some!(g = &self.g.0, return);
        let w = &g.w;

        match tab {
            Tab::States => states(ui, &self.ingame),
            Tab::Cursor => cursor(ui, &self.snapshot),
            Tab::Components => self.components.ui(
                ui,
                &mut self.commands,
                w,
                &self.snapshot,
                &self.world,
                &self.ingame,
            ),
            Tab::LeftClick => self.left_click.ui(ui, &mut self.commands, &g.mod_),
            Tab::Weapons => weapons(ui),
            Tab::Mixing => mixing(ui, &mut self.commands, &self.volumes),
            Tab::Config => config::ui(ui, w),
        }
    }
}

fn states(ui: &mut egui::Ui, ingame: &ingame::state::State) {
    // TODO: Auto display state instead hard write it
    ui.label(format!("Selected squads: {:?}", ingame.selected_squads()));
}

fn cursor(ui: &mut egui::Ui, snapshot: &DebugSnapshot) {
    let_some!(cursor = &snapshot.cursor, return);
    ui.label(format!("cursor: {:?}", cursor.screen));
    ui.label(format!("point: {:?}", cursor.point));
    ui.label(format!("tile: {:?} {}", cursor.tile, cursor.tile_debug));
    ui.label(format!("region: {:?}", cursor.region));
}

fn weapons(ui: &mut egui::Ui) {
    let mut inaccuracy = WorldConfig::inaccuracy_spread();
    let mut inaccuracy_enabled = WorldConfig::inaccuracy_spread_enabled();

    ui.checkbox(&mut inaccuracy_enabled, "inaccuracy_spread_enabled");

    ui.spacing_mut().slider_width = ui.available_width() - 50.0;
    ui.add(
        egui::Slider::new(&mut inaccuracy, 0.0..=5.0)
            .step_by(0.001)
            .text("Inaccuracy"),
    );

    WorldConfig::set_inaccuracy_spread(inaccuracy);
    WorldConfig::set_inaccuracy_spread_enabled(inaccuracy_enabled);
}

fn mixing(ui: &mut egui::Ui, commands: &mut Commands, volumes: &BusVolumes) {
    ui.spacing_mut().slider_width = ui.available_width() - 150.0;
    widgets::volume_sliders(ui, commands, volumes);
}
