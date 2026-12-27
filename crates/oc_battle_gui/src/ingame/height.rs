// WARNING: massively rewritten with AI module
use bevy::prelude::*;
use bevy_egui::EguiPrimaryContextPass;
use bevy_heightmap::HeightMapPlugin;

use crate::ingame::{InGameState, QuitHeightMap};
use crate::states::AppState;

mod camera;
mod controls;
mod cursor;
mod interiors;
pub mod sepia;
mod terrain;

use camera::animate_camera3d;
pub use camera::{OrbitCamera, setup_camera3d};
use controls::{click_to_move, control_camera3d, help};
use cursor::{update_cursor_circle_transform, update_cursor_world_pos};
pub use terrain::{ZScale, setup_light3d};
use terrain::{apply_z_scale, on_spawn};

pub struct HeightPlugin;

#[derive(Event)]
pub struct Spawn(pub Vec2);

#[derive(Component)]
struct Height;

impl Plugin for HeightPlugin {
    fn build(&self, app: &mut App) {
        // NOTE: no MeshPickingPlugin: cursor position is computed by `update_cursor_world_pos`
        app.add_plugins(HeightMapPlugin)
            .init_resource::<ZScale>()
            .add_observer(on_spawn)
            .add_observer(on_quit)
            .add_systems(
                Update,
                (
                    animate_camera3d,
                    control_camera3d,
                    apply_z_scale,
                    update_cursor_world_pos,
                    click_to_move,
                    update_cursor_circle_transform,
                )
                    .chain()
                    .run_if(in_state(AppState::InGame))
                    .run_if(in_state(InGameState::Height)),
            )
            .add_systems(
                EguiPrimaryContextPass,
                help.run_if(in_state(AppState::InGame))
                    .run_if(in_state(InGameState::Height)),
            );
    }
}

fn on_quit(_: On<QuitHeightMap>, mut commands: Commands) {
    tracing::debug!("Despawn height map");
    commands.despawn_all::<With<Height>>();
}
