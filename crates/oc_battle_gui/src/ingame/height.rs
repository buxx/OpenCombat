// WARNING: massively rewritten with AI module
use bevy::prelude::*;
use bevy_heightmap::HeightMapPlugin;

use crate::ingame::{InGameState, QuitHeightMap};
use crate::states::AppState;

mod camera;
mod controls;
pub(crate) mod cursor;
mod interiors;
pub mod sepia;
mod spawn_zones;
mod terrain;

use camera::animate_camera3d;
pub use camera::{OrbitCamera, setup_camera3d};
use controls::{click_to_move, control_camera3d, on_move_to};
use cursor::{update_cursor_circle_transform, update_cursor_world_pos};
use terrain::{TerrainCache, apply_z_scale, on_spawn};
pub use terrain::{ZScale, sample_terrain_z, setup_light3d};

pub struct HeightPlugin;

#[derive(Event)]
pub struct Spawn(pub Vec2);

#[derive(Debug, Event)]
pub struct MoveTo(pub Vec2);

#[derive(Component)]
pub struct Height;

impl Plugin for HeightPlugin {
    fn build(&self, app: &mut App) {
        // NOTE: no MeshPickingPlugin: cursor position is computed by `update_cursor_world_pos`
        app.add_plugins(HeightMapPlugin)
            .init_resource::<ZScale>()
            .init_resource::<TerrainCache>()
            .add_observer(on_spawn)
            .add_observer(on_quit)
            .add_observer(on_move_to)
            .add_observer(spawn_zones::on_hide_spawn_zones)
            .add_systems(
                Update,
                (
                    // Enter move is seen from its start
                    animate_camera3d.run_if(crate::ingame::fade::revealing),
                    control_camera3d,
                    apply_z_scale,
                    update_cursor_world_pos,
                    click_to_move,
                    // After the click on the map, which ignores drag release
                    crate::ingame::symbol::height::drag_symbols,
                    update_cursor_circle_transform,
                    crate::ingame::symbol::height::update_squad_symbols,
                )
                    .chain()
                    .run_if(in_state(AppState::InGame))
                    .run_if(in_state(InGameState::Height)),
            );
    }
}

fn on_quit(_: On<QuitHeightMap>, mut commands: Commands) {
    tracing::debug!("Despawn height map");
    commands.despawn_all::<With<Height>>();
}
