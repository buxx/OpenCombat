//! Switches between battle, height and world maps.
//!
//! Mouse wheel goes through them like zoom levels: battle map <-> height map <-> world map.
//! The height map has no zoom: the wheel switches directly (see `height::control_camera3d`).

use bevy::input::mouse::AccumulatedMouseScroll;
use bevy::prelude::*;

use crate::ingame::camera::WindowResizeWhenWorldMap;
use crate::ingame::camera::map::SaveCurrentWindowCenterAsBattleCenter;
use crate::ingame::camera::world_zoom::ZoomOutWorldMapFrom;
use crate::ingame::{
    QuitHeightMap, RestoreBattleCenter, SwitchToBattleMap, SwitchToHeightMap, SwitchToWorldMap,
    camera,
};

pub fn battle_to_world(commands: &mut Commands) {
    tracing::debug!("Trigger switch to world map (from battle map)");
    commands.trigger(SaveCurrentWindowCenterAsBattleCenter);
    commands.trigger(SwitchToWorldMap);
    commands.trigger(WindowResizeWhenWorldMap);
}

pub fn world_to_battle(commands: &mut Commands) {
    tracing::debug!("Trigger switch to battle map (from world map)");
    commands.trigger(RestoreBattleCenter);
    commands.trigger(SwitchToBattleMap);
}

pub fn battle_to_height(commands: &mut Commands) {
    tracing::debug!("Trigger switch to height map (from battle map)");
    commands.trigger(SaveCurrentWindowCenterAsBattleCenter);
    commands.trigger(SwitchToHeightMap);
}

pub fn height_to_battle(commands: &mut Commands) {
    tracing::debug!("Trigger switch to battle map (from height map)");
    commands.trigger(QuitHeightMap);
    commands.trigger(RestoreBattleCenter);
    commands.trigger(SwitchToBattleMap);
}

pub fn world_to_height(commands: &mut Commands) {
    tracing::debug!("Trigger switch to height map (from world map)");
    // Height map is centered where the battle map was
    commands.trigger(RestoreBattleCenter);
    commands.trigger(SwitchToHeightMap);
}

/// `from`: height map view, the world map zooms out from it
pub fn height_to_world(commands: &mut Commands, from: ZoomOutWorldMapFrom) {
    tracing::debug!("Trigger switch to world map (from height map)");
    // Battle center is set to the height map center by `QuitHeightMap`
    commands.trigger(QuitHeightMap);
    commands.trigger(SwitchToWorldMap);
    commands.trigger(WindowResizeWhenWorldMap);
    commands.trigger(from);
}

/// Wheel down on battle map opens height map, wheel up on world map opens height map
pub fn on_wheel(
    mut commands: Commands,
    scroll: Res<AccumulatedMouseScroll>,
    camera: Res<camera::State>,
) {
    let up = scroll.delta.y > 0.;
    let down = scroll.delta.y < 0.;

    match camera.focus {
        camera::Focus::Battle if down => battle_to_height(&mut commands),
        camera::Focus::World if up => world_to_height(&mut commands),
        _ => {}
    }
}
