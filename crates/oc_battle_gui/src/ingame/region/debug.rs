use bevy::prelude::*;
use oc_geo::region::{RegionXy, WorldRegionIndex};
use oc_root::y::Y;
use oc_root::{Wcfg, WcfgInto};
use oc_utils::let_some;

use super::{ForgottenRegion, ListeningRegion};
use crate::entity::world::region::RegionWireFrame;
use crate::ingame::draw;
use crate::ingame::draw::world::WorldMapDisplay;

#[derive(Debug, Event)]
pub struct SpawnRegionWireFrameDebug(pub WorldRegionIndex);

#[derive(Debug, Event)]
pub struct DespawnRegionWireFrameDebug(pub WorldRegionIndex);

#[derive(Debug, Component)]
pub struct RegionWireFrameDebug;

pub fn on_listening_region(region: On<ListeningRegion>, mut commands: Commands) {
    commands.trigger(SpawnRegionWireFrameDebug(region.0));
}

pub fn on_spawn_region_wire_frame_debug(
    region: On<SpawnRegionWireFrameDebug>,
    mut commands: Commands,
    w: Res<Wcfg>,
    mut meshes: ResMut<Assets<Mesh>>,
    mut materials: ResMut<Assets<ColorMaterial>>,
    window: Single<&Window>,
    camera: Res<crate::ingame::camera::State>,
) {
    let_some!(w = &w.0, return);

    // Battle display
    // Border regions are smaller when world size isn't a multiple of region size
    let xy: RegionXy = region.0.into_(w);
    let size = xy.size_pixels(w);
    let rectangle = Rectangle::new(size.0 as f32, size.1 as f32);
    let rectangle = rectangle.to_ring(1.0);
    let color = Color::srgba(1., 1., 0., 0.5);
    let (x, y) = xy.center_pixels(w);
    let y = y.to_gui_y(w);
    commands.spawn((
        RegionWireFrame(region.0.into_(w)),
        RegionWireFrameDebug,
        Mesh2d(meshes.add(rectangle)),
        MeshMaterial2d(materials.add(color)),
        Transform::from_xyz(x, y, draw::Z_REGION_WIREFRAME),
    ));

    // World display
    let display = WorldMapDisplay::from_env(w, window.size(), camera.yaw);
    let rectangle = Rectangle::new(
        size.0 as f32 * display.ratio.x,
        size.1 as f32 * display.ratio.y,
    );
    let rectangle = rectangle.to_ring(1.0);
    let color = Color::srgba(1., 1., 0., 0.5);
    let (x, y) = xy.center_pixels(w);
    let x = x * display.ratio.x + display.start.x;
    let y = y * display.ratio.y + display.start.y;
    commands.spawn((
        RegionWireFrame(region.0.into_(w)),
        RegionWireFrameDebug,
        Mesh2d(meshes.add(rectangle)),
        MeshMaterial2d(materials.add(color)),
        Transform::from_xyz(x, y, draw::Z_REGION_WIREFRAME),
    ));
}

pub fn on_forgotten_region(region: On<ForgottenRegion>, mut commands: Commands) {
    commands.trigger(DespawnRegionWireFrameDebug(region.0));
}

pub fn on_despawn_region_wire_frame_debug(
    region: On<DespawnRegionWireFrameDebug>,
    mut commands: Commands,
    w: Res<Wcfg>,
    query: Query<(Entity, &RegionWireFrame), With<RegionWireFrameDebug>>,
) {
    let_some!(w = &w.0, return);
    let region: RegionXy = region.0.into_(w);
    for (entity, region_) in query {
        if region_.0 == region {
            commands.entity(entity).despawn();
        }
    }
}
