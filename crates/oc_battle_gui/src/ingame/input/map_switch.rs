//! Switches between battle, height and world maps.
//!
//! Mouse wheel goes through them like zoom levels: battle map <-> height map <-> world map.
//! The height map has no zoom: the wheel switches directly (see `height::control_camera3d`).
//! Switches go through a fade to black (see `fade`).

use bevy::input::mouse::AccumulatedMouseScroll;
use bevy::prelude::*;

use oc_root::Wcfg;
use oc_root::geo::ScreenVec3;

use crate::ingame::camera::WindowResizeWhenWorldMap;
use crate::ingame::camera::map::{
    SaveCurrentWindowCenterAsBattleCenter, bevy_world_point_to_world_map_point,
};
use crate::ingame::camera::move_::UpdateVisibleBattleSquare;
use crate::ingame::camera::region::UpdateRegions;
use crate::ingame::camera::world_zoom::ZoomOutWorldMapFrom;
use crate::ingame::fade::FadeToMap;
use crate::ingame::{
    QuitHeightMap, RestoreBattleCenter, SwitchToBattleMap, SwitchToHeightMap, SwitchToWorldMap,
    camera,
};

/// A switch between maps. Requested through a fade (see `fade`), which applies it once the
/// screen is black.
#[derive(Debug, Clone)]
pub enum MapSwitch {
    BattleToWorld,
    WorldToBattle,
    BattleToHeight,
    HeightToBattle,
    /// World map point (pixels) to center height map (and later battle map) on. Height map is
    /// centered where the battle map was if `None`.
    WorldToHeight(Option<Vec2>),
    /// Height map view, the world map zooms out from it
    HeightToWorld(ZoomOutWorldMapFrom),
}

pub fn battle_to_world(commands: &mut Commands) {
    commands.trigger(FadeToMap(MapSwitch::BattleToWorld));
}

pub fn world_to_battle(commands: &mut Commands) {
    commands.trigger(FadeToMap(MapSwitch::WorldToBattle));
}

pub fn battle_to_height(commands: &mut Commands) {
    commands.trigger(FadeToMap(MapSwitch::BattleToHeight));
}

pub fn height_to_battle(commands: &mut Commands) {
    commands.trigger(FadeToMap(MapSwitch::HeightToBattle));
}

/// `center`: world map point (pixels) to center height map (and later battle map) on. Height map
/// is centered where the battle map was if `None`.
pub fn world_to_height(commands: &mut Commands, center: Option<Vec2>) {
    commands.trigger(FadeToMap(MapSwitch::WorldToHeight(center)));
}

/// `from`: height map view, the world map zooms out from it
pub fn height_to_world(commands: &mut Commands, from: ZoomOutWorldMapFrom) {
    commands.trigger(FadeToMap(MapSwitch::HeightToWorld(from)));
}

/// Apply the switch at once (screen is expected to be hidden, see `fade`)
pub fn apply(commands: &mut Commands, state: &mut camera::State, switch: MapSwitch) {
    match switch {
        MapSwitch::BattleToWorld => {
            tracing::debug!("Trigger switch to world map (from battle map)");
            commands.trigger(SaveCurrentWindowCenterAsBattleCenter);
            commands.trigger(SwitchToWorldMap);
            commands.trigger(WindowResizeWhenWorldMap);
        }
        MapSwitch::WorldToBattle => {
            tracing::debug!("Trigger switch to battle map (from world map)");
            commands.trigger(RestoreBattleCenter);
            commands.trigger(SwitchToBattleMap);
        }
        MapSwitch::BattleToHeight => {
            tracing::debug!("Trigger switch to height map (from battle map)");
            commands.trigger(SaveCurrentWindowCenterAsBattleCenter);
            commands.trigger(SwitchToHeightMap);
        }
        MapSwitch::HeightToBattle => {
            tracing::debug!("Trigger switch to battle map (from height map)");
            commands.trigger(QuitHeightMap);
            commands.trigger(RestoreBattleCenter);
            commands.trigger(SwitchToBattleMap);
        }
        MapSwitch::WorldToHeight(center) => {
            tracing::debug!("Trigger switch to height map (from world map, center={center:?})");
            if let Some(center) = center {
                let z = state.previously.map(|p| p.z).unwrap_or_default();
                state.previously = Some(ScreenVec3::new(center.x, center.y, z));
                commands.trigger(UpdateRegions(center));
                commands.trigger(UpdateVisibleBattleSquare(center));
            }
            commands.trigger(RestoreBattleCenter);
            commands.trigger(SwitchToHeightMap);
        }
        MapSwitch::HeightToWorld(from) => {
            tracing::debug!("Trigger switch to world map (from height map)");
            // Battle center is set to the height map center by `QuitHeightMap`
            commands.trigger(QuitHeightMap);
            commands.trigger(SwitchToWorldMap);
            commands.trigger(WindowResizeWhenWorldMap);
            commands.trigger(from);
        }
    }
}

/// Wheel down on battle map opens height map, wheel up on world map opens height map (centered
/// on the world map point under the cursor)
pub fn on_wheel(
    mut commands: Commands,
    scroll: Res<AccumulatedMouseScroll>,
    state: Res<camera::State>,
    w: Res<Wcfg>,
    window: Single<&Window>,
    camera2d: Query<(&Camera, &GlobalTransform), With<Camera2d>>,
) {
    let up = scroll.delta.y > 0.;
    let down = scroll.delta.y < 0.;

    match state.focus {
        camera::Focus::Battle if down => battle_to_height(&mut commands),
        camera::Focus::World if up => {
            let center = cursor_world_map_point(&w, &window, &camera2d, state.yaw);
            world_to_height(&mut commands, center)
        }
        _ => {}
    }
}

/// World map point (pixels) under the cursor, `None` if out of the map. Camera projection is
/// used (not window geometry) because the camera can be scaled by the world map zoom out.
pub fn cursor_world_map_point(
    w: &Wcfg,
    window: &Window,
    camera2d: &Query<(&Camera, &GlobalTransform), With<Camera2d>>,
    yaw: f32,
) -> Option<Vec2> {
    let w = w.0.as_ref()?;
    let cursor = window.cursor_position()?;
    let (camera, transform) = camera2d.single().ok()?;
    let point = camera.viewport_to_world_2d(transform, cursor).ok()?;
    let point = bevy_world_point_to_world_map_point(w, point, window.size(), yaw);
    let out = point.cmplt(Vec2::ZERO).any() || point.cmpgt(w.size_pixels()).any();
    (!out).then_some(point)
}
