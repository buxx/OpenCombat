use bevy::color::palettes::css::WHITE;
use bevy::light::CascadeShadowConfigBuilder;
use bevy::prelude::*;
use bevy_heightmap::{HeightMap, ValueFunctionHeightMap};
use oc_geo::region::{RegionXy, WorldRegionIndex};
use oc_geo::tile::{TileXy, WorldTileIndex};
use oc_root::files::File;
use oc_root::geo::{ScreenVec3, WorldVec3};
use oc_root::{WcfgFrom, WcfgInto, WorldConfig};
use oc_utils::d2::Xy;
use oc_utils::let_some;
use rustc_hash::FxHashMap;

use super::cursor::spawn_cursor_circle;
use super::interiors::{self, InteriorVolume};
use super::{Height, Spawn};
use crate::states::{GameConfig, GuiFiles};
use crate::world::World;

/// A region terrain mesh. `z_pixels` is the real (not exaggerated) relief height of the region.
#[derive(Component)]
pub(super) struct Terrain {
    z_pixels: f32,
}

/// Vertical exaggeration of the terrain relief (real relief is very flat compared to map size)
#[derive(Resource)]
pub struct ZScale(pub f32);

impl Default for ZScale {
    fn default() -> Self {
        Self(DEFAULT_Z_SCALE)
    }
}

const DEFAULT_Z_SCALE: f32 = 1.5;
pub(super) const MIN_Z_SCALE: f32 = 1.;
pub(super) const MAX_Z_SCALE: f32 = 20.;

// FIXME: avoid blocking way of background + mesh generation by doing it in background and before real need
#[allow(clippy::too_many_arguments)]
pub(super) fn on_spawn(
    center: On<Spawn>,
    g: Res<GameConfig>,
    files: Res<GuiFiles>,
    world: Res<World>,
    z_scale: Res<ZScale>,
    asset_server: Res<AssetServer>,
    mut materials: ResMut<Assets<StandardMaterial>>,
    mut meshes: ResMut<Assets<Mesh>>,
    mut commands: Commands,
) {
    tracing::debug!("Spawn height map");
    let_some!(g = &g.0, return);
    let_some!(files = &files.0, return);
    let center = center.0;
    tracing::trace!(name="ingame-height-on-spawn-center", center=?center);

    let mut region_materials = FxHashMap::default();
    let grid_size = UVec2::new(g.w.region_width() as u32, g.w.region_height() as u32);

    for (&region, tiles) in world.tiles.iter() {
        let background = File::RegionSepia {
            index: region.0,
            width: g.w.region_width(),
            height: g.w.region_height(),
        };
        if !files.fs(background).exists() {
            tracing::warn!(
                "Can't build height map for region {region:?}: background file {} do not exist",
                files.fs(background).display()
            );
            continue;
        }
        let texture: Handle<Image> = asset_server.load(files.asset(background));
        tracing::trace!(name = "ingame-height-on-spawn-mesh-generate", region = ?region);

        let z_max = tiles.values().map(|tile| tile.z).max().unwrap_or_default();
        let mesh: Handle<Mesh> = meshes.add(
            ValueFunctionHeightMap(|p: Vec2| {
                // p is given as relative like (top-left) -0.5,-0.5, (center) 0.0,0.0, etc.
                // So, add 0.5 to have something relative from 0.0 to 1.0,
                // then, * region_width/height to find point is.
                let p_ = Vec2::new(
                    (p.x + 0.5) * g.w.region_width() as f32,
                    (p.y + 0.5) * g.w.region_height() as f32,
                );
                // Remove region_height to adapt to inverted y
                let (x, y) = (p_.x as u64, (g.w.region_height() as f32 - p_.y) as u64);
                let tile = TileXy(Xy(x, y));
                let tile_i: WorldTileIndex = tile.into_(&g.w);

                tiles
                    .get(&tile_i)
                    // A flat region (z_max == 0) would give 0/0 = NaN heights: nothing displayed
                    .map(|tile| match z_max {
                        0 => 0.,
                        z_max => tile.z as f32 / z_max as f32,
                    })
                    .unwrap_or_default()
            })
            .build_mesh(grid_size),
        );

        tracing::trace!(name = "ingame-height-on-spawn-spawn");

        let width = g.w.region_width_pixels() as f32;
        let height = g.w.region_height_pixels() as f32;

        let region_: RegionXy = region.into_(&g.w);
        let x = region_.0.0 as f32 * width + width / 2.;
        let y = region_.0.1 as f32 * height + height / 2.;
        let z_pixels = g.w.z_to_pixels(z_max);

        let material = materials.add(StandardMaterial {
            base_color: Color::WHITE,
            base_color_texture: Some(texture),
            perceptual_roughness: 1.0,
            metallic: 0.0,
            reflectance: 0.0,
            specular_transmission: 0.0,
            ..default()
        });
        region_materials.insert(region, material.clone());

        commands.spawn((
            Height,
            Terrain { z_pixels },
            Mesh3d(mesh),
            MeshMaterial3d(material),
            Transform {
                translation: ScreenVec3::from_(WorldVec3::new(x, y, 0.), &g.w).into(),
                scale: Vec3::new(width, height, terrain_z_scale(z_pixels, z_scale.0)),
                ..default()
            },
        ));
    }

    spawn_interiors(
        g,
        &world,
        z_scale.0,
        &region_materials,
        &mut materials,
        &mut meshes,
        &mut commands,
    );

    //
    spawn_cursor_circle(&mut meshes, &mut materials, &mut commands);
}

fn spawn_interiors(
    g: &oc_network::GameConfig,
    world: &World,
    z_scale: f32,
    region_materials: &FxHashMap<WorldRegionIndex, Handle<StandardMaterial>>,
    materials: &mut Assets<StandardMaterial>,
    meshes: &mut Assets<Mesh>,
    commands: &mut Commands,
) {
    let wall_material = materials.add(StandardMaterial {
        base_color: Color::srgb(0.66, 0.62, 0.56),
        perceptual_roughness: 1.0,
        metallic: 0.0,
        reflectance: 0.0,
        ..default()
    });
    let tile = |xy: TileXy| {
        let tile = world.tile(&g.w, xy)?;
        let nature = g.mod_.nature(tile.nature).z.pixels(&g.w);
        Some((tile.z_pixels(&g.w), nature))
    };

    for interior in &world.interiors {
        let_some!(volume = InteriorVolume::new(&g.w, interior, tile), continue);
        tracing::trace!(name = "ingame-height-spawn-interior", id = interior.id, volume = ?volume);

        let walls = interiors::walls_mesh(&g.w, interior);
        let roofs = interiors::interior_regions(&g.w, interior)
            .into_iter()
            .filter_map(|region| {
                let material = region_materials.get(&region)?;
                Some((
                    interiors::roof_mesh(&g.w, interior, region),
                    material.clone(),
                ))
            });
        let parts = std::iter::once((walls, wall_material.clone())).chain(roofs);

        for (mesh, material) in parts.filter(|(mesh, _)| !mesh.is_empty()) {
            commands.spawn((
                Height,
                volume,
                Mesh3d(meshes.add(mesh.build())),
                MeshMaterial3d(material),
                volume.transform(z_scale),
            ));
        }
    }
}

/// Mesh z scale of a region terrain. A zero z scale would collapse the mesh normals (flat region).
fn terrain_z_scale(z_pixels: f32, z_scale: f32) -> f32 {
    (z_pixels * z_scale).max(1.)
}

pub(super) fn apply_z_scale(
    z_scale: Res<ZScale>,
    mut terrains: Query<(&Terrain, &mut Transform), Without<InteriorVolume>>,
    mut interiors: Query<(&InteriorVolume, &mut Transform), Without<Terrain>>,
) {
    if !z_scale.is_changed() {
        return;
    }
    for (terrain, mut transform) in &mut terrains {
        transform.scale.z = terrain_z_scale(terrain.z_pixels, z_scale.0);
    }
    for (volume, mut transform) in &mut interiors {
        *transform = volume.transform(z_scale.0);
    }
}

/// Terrain height (not exaggerated) at given position, 0.0 outside the known world.
pub(super) fn sample_terrain_z(w: &WorldConfig, world: &World, pos: &ScreenVec3) -> f32 {
    world
        .tile_at(w, WorldVec3::from_(*pos, w).into())
        .map(|tile| tile.z_pixels(w))
        .unwrap_or_default()
}

pub fn setup_light3d(commands: &mut Commands) {
    commands.spawn((
        // Classic hillshade: sun from north-west, 40° above the horizon
        Transform::from_xyz(-1., 1., 1.2).looking_at(Vec3::ZERO, Vec3::Z),
        DirectionalLight {
            color: WHITE.into(),
            illuminance: 4500.,
            shadow_maps_enabled: true,
            ..default()
        },
        CascadeShadowConfigBuilder {
            first_cascade_far_bound: 2_000.,
            maximum_distance: 30_000.,
            ..default()
        }
        .build(),
    ));
}
