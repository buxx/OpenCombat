//! Switches between battle, height and world maps.
//!
//! Mouse wheel goes through them like zoom levels: battle map <-> height map <-> world map.
//! The height map has no zoom: the wheel switches directly (see `height::control_camera3d`).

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

/// `center`: world map point (pixels) to center height map (and later battle map) on. Height map
/// is centered where the battle map was if `None`.
pub fn world_to_height(commands: &mut Commands, state: &mut camera::State, center: Option<Vec2>) {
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

/// `from`: height map view, the world map zooms out from it
pub fn height_to_world(commands: &mut Commands, from: ZoomOutWorldMapFrom) {
    tracing::debug!("Trigger switch to world map (from height map)");
    // Battle center is set to the height map center by `QuitHeightMap`
    commands.trigger(QuitHeightMap);
    commands.trigger(SwitchToWorldMap);
    commands.trigger(WindowResizeWhenWorldMap);
    commands.trigger(from);
}

/// Wheel down on battle map opens height map, wheel up on world map opens height map (centered
/// on the world map point under the cursor)
pub fn on_wheel(
    mut commands: Commands,
    scroll: Res<AccumulatedMouseScroll>,
    mut state: ResMut<camera::State>,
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
            world_to_height(&mut commands, &mut state, center)
        }
        _ => {}
    }
}

/// World map point (pixels) under the cursor, `None` if out of the map. Camera projection is
/// used (not window geometry) because the camera can be scaled by the world map zoom out.
fn cursor_world_map_point(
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
