use bevy::color::palettes::css::WHITE;
use bevy::light::CascadeShadowConfigBuilder;
use bevy::prelude::*;
use bevy_heightmap::{HeightMap, ValueFunctionHeightMap};
use oc_geo::region::{RegionXy, WorldRegionIndex};
use oc_geo::tile::{TileXy, WorldTileIndex};
use oc_root::files::File;
use oc_root::geo::{ScreenVec3, WorldVec2, WorldVec3};
use oc_root::{WcfgFrom, WcfgInto, WorldConfig};
use oc_utils::d2::Xy;
use oc_utils::let_some;
use oc_world::interior::Interior;
use rustc_hash::FxHashMap;

use super::cursor::spawn_cursor_circle;
use super::interiors::{self, InteriorVolume};
use super::spawn_zones;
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

/// Height map meshes and materials kept between visits: entering the height map again doesn't
/// generate the meshes nor load the textures again. A region is rebuilt when its relief changed
/// (see `relief_key`), an interior when its shape changed.
#[derive(Resource, Default)]
pub(super) struct TerrainCache {
    regions: FxHashMap<WorldRegionIndex, CachedRegion>,
    interiors: FxHashMap<u32, CachedInterior>,
    wall_material: Option<Handle<StandardMaterial>>,
}

struct CachedRegion {
    relief: u64,
    z_pixels: f32,
    mesh: Handle<Mesh>,
    material: Handle<StandardMaterial>,
}

struct CachedInterior {
    points: Vec<oc_root::geo::WorldVec2>,
    /// Walls (no region) and roofs (textured with their region background)
    meshes: Vec<(Handle<Mesh>, Option<WorldRegionIndex>)>,
}

/// Relief fingerprint of a region tiles. Order independent (tiles are in a hash map): sum of
/// tiles hashes, with a non linear hash (a linear one gives the same sum when z are swapped).
fn relief_key<'a>(tiles: impl Iterator<Item = (&'a WorldTileIndex, u8)>) -> u64 {
    tiles.fold(0u64, |key, (i, z)| {
        key.wrapping_add(splitmix64(splitmix64(i.0) ^ z as u64))
    })
}

fn splitmix64(x: u64) -> u64 {
    let x = x.wrapping_add(0x9E37_79B9_7F4A_7C15);
    let x = (x ^ (x >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    let x = (x ^ (x >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    x ^ (x >> 31)
}

// FIXME: avoid blocking way of background + mesh generation by doing it in background and before real need
// (meshes are cached: only the first visit, and changed regions, are blocking)
#[allow(clippy::too_many_arguments)]
pub(super) fn on_spawn(
    center: On<Spawn>,
    g: Res<GameConfig>,
    files: Res<GuiFiles>,
    world: Res<World>,
    z_scale: Res<ZScale>,
    asset_server: Res<AssetServer>,
    mut cache: ResMut<TerrainCache>,
    mut materials: ResMut<Assets<StandardMaterial>>,
    mut meshes: ResMut<Assets<Mesh>>,
    mut commands: Commands,
    zones: spawn_zones::ShadedZones,
    mut images: ResMut<Assets<Image>>,
) {
    tracing::debug!("Spawn height map");
    let_some!(g = &g.0, return);
    let_some!(files = &files.0, return);
    let center = center.0;
    tracing::trace!(name="ingame-height-on-spawn-center", center=?center);
    let zones = zones.get();

    let mut region_materials = FxHashMap::default();

    for (&region, tiles) in world.tiles.iter() {
        let relief = relief_key(tiles.iter().map(|(i, tile)| (i, tile.z)));
        let cached = cache
            .regions
            .get(&region)
            .filter(|cached| cached.relief == relief);
        let (mesh, material, z_pixels) = match cached {
            Some(cached) => (
                cached.mesh.clone(),
                cached.material.clone(),
                cached.z_pixels,
            ),
            None => {
                let_some!(
                    built = build_region(
                        g,
                        files,
                        region,
                        tiles,
                        &asset_server,
                        &mut materials,
                        &mut meshes
                    ),
                    continue
                );
                cache.regions.insert(
                    region,
                    CachedRegion {
                        relief,
                        z_pixels: built.2,
                        mesh: built.0.clone(),
                        material: built.1.clone(),
                    },
                );
                built
            }
        };
        region_materials.insert(region, material.clone());

        // Border regions are smaller when world size isn't a multiple of region size
        let region_: RegionXy = region.into_(&g.w);
        let Xy(width, height) = region_.size_pixels(&g.w);
        let (width, height) = (width as f32, height as f32);
        let (x, y) = region_.center_pixels(&g.w);
        let Xy(tiles_x, tiles_y) = region_.size(&g.w);
        let region_tiles = UVec2::new(tiles_x as u32, tiles_y as u32);

        let transform = Transform {
            translation: ScreenVec3::from_(WorldVec3::new(x, y, 0.), &g.w).into(),
            scale: Vec3::new(width, height, terrain_z_scale(z_pixels, z_scale.0)),
            ..default()
        };

        // Deployment: not owned spawn zones are darkened, like on battle map
        if let Some(overlay) = spawn_zones::overlay(
            WorldVec2::new(x - width / 2., y - height / 2.),
            Vec2::new(width, height),
            region_tiles,
            &zones,
            mesh.clone(),
            transform,
            &mut images,
            &mut materials,
        ) {
            commands.spawn((Height, Terrain { z_pixels }, overlay));
        }

        commands.spawn((
            Height,
            Terrain { z_pixels },
            Mesh3d(mesh),
            MeshMaterial3d(material),
            transform,
        ));
    }

    spawn_interiors(
        g,
        &world,
        z_scale.0,
        &region_materials,
        &mut cache,
        &mut materials,
        &mut meshes,
        &mut commands,
    );

    //
    spawn_cursor_circle(&mut meshes, &mut materials, &mut commands);
}

/// Region terrain mesh, its material (textured with region background) and real relief height.
/// None if region background doesn't exist.
fn build_region(
    g: &oc_network::GameConfig,
    files: &oc_root::files::Files,
    region: WorldRegionIndex,
    tiles: &FxHashMap<WorldTileIndex, oc_world::tile::Tile>,
    asset_server: &AssetServer,
    materials: &mut Assets<StandardMaterial>,
    meshes: &mut Assets<Mesh>,
) -> Option<(Handle<Mesh>, Handle<StandardMaterial>, f32)> {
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
        return None;
    }
    let texture: Handle<Image> = asset_server.load(files.asset(background));
    tracing::trace!(name = "ingame-height-on-spawn-mesh-generate", region = ?region);

    // Border regions are smaller when world size isn't a multiple of region size
    let region_: RegionXy = region.into_(&g.w);
    let size = region_.size(&g.w);
    let origin: TileXy = region_.into_(&g.w);
    let grid_size = UVec2::new(size.0 as u32, size.1 as u32);
    let z_max = tiles.values().map(|tile| tile.z).max().unwrap_or_default();
    let mesh: Handle<Mesh> = meshes.add(
        ValueFunctionHeightMap(|p: Vec2| {
            let tile_i = height_map_tile(p, origin, size, &g.w);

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

    let material = materials.add(StandardMaterial {
        base_color: Color::WHITE,
        base_color_texture: Some(texture),
        perceptual_roughness: 1.0,
        metallic: 0.0,
        reflectance: 0.0,
        specular_transmission: 0.0,
        ..default()
    });

    Some((mesh, material, g.w.z_to_pixels(z_max)))
}

#[allow(clippy::too_many_arguments)]
fn spawn_interiors(
    g: &oc_network::GameConfig,
    world: &World,
    z_scale: f32,
    region_materials: &FxHashMap<WorldRegionIndex, Handle<StandardMaterial>>,
    cache: &mut TerrainCache,
    materials: &mut Assets<StandardMaterial>,
    meshes: &mut Assets<Mesh>,
    commands: &mut Commands,
) {
    let wall_material = cache
        .wall_material
        .get_or_insert_with(|| {
            materials.add(StandardMaterial {
                base_color: Color::srgb(0.66, 0.62, 0.56),
                perceptual_roughness: 1.0,
                metallic: 0.0,
                reflectance: 0.0,
                ..default()
            })
        })
        .clone();
    let tile = |xy: TileXy| {
        let tile = world.tile(&g.w, xy)?;
        let nature = g.mod_.nature(tile.nature).z.pixels(&g.w);
        Some((tile.z_pixels(&g.w), nature))
    };

    for interior in &world.interiors {
        let_some!(volume = InteriorVolume::new(&g.w, interior, tile), continue);
        tracing::trace!(name = "ingame-height-spawn-interior", id = interior.id, volume = ?volume);

        let cached = cache
            .interiors
            .get(&interior.id)
            .filter(|cached| cached.points == interior.points);
        if cached.is_none() {
            let built = build_interior(&g.w, interior, meshes);
            cache.interiors.insert(interior.id, built);
        }
        let_some!(cached = cache.interiors.get(&interior.id), continue);

        for (mesh, region) in &cached.meshes {
            let material = match region {
                None => wall_material.clone(),
                Some(region) => {
                    let_some!(material = region_materials.get(region), continue);
                    material.clone()
                }
            };
            commands.spawn((
                Height,
                volume,
                Mesh3d(mesh.clone()),
                MeshMaterial3d(material),
                volume.transform(z_scale),
            ));
        }
    }
}

/// Walls mesh and roof meshes (one per region the interior is on) of an interior
fn build_interior(
    w: &WorldConfig,
    interior: &Interior,
    meshes: &mut Assets<Mesh>,
) -> CachedInterior {
    let walls = (interiors::walls_mesh(w, interior), None);
    let roofs = interiors::interior_regions(w, interior)
        .into_iter()
        .map(|region| (interiors::roof_mesh(w, interior, region), Some(region)));
    let meshes = std::iter::once(walls)
        .chain(roofs)
        .filter(|(mesh, _)| !mesh.is_empty())
        .map(|(mesh, region)| (meshes.add(mesh.build()), region))
        .collect();
    CachedInterior {
        points: interior.points.clone(),
        meshes,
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
pub fn sample_terrain_z(w: &WorldConfig, world: &World, pos: &ScreenVec3) -> f32 {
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

/// World tile under height map point `p` of a region starting at tile `origin`, of `size`
/// tiles. `p` is given relative to the mesh like (top-left) -0.5,-0.5, (center) 0.0,0.0.
fn height_map_tile(p: Vec2, origin: TileXy, size: Xy, w: &WorldConfig) -> WorldTileIndex {
    // Add 0.5 to have something relative from 0.0 to 1.0, then * region size in tiles
    let p_ = Vec2::new((p.x + 0.5) * size.0 as f32, (p.y + 0.5) * size.1 as f32);
    // Mesh y is inverted
    let x = (p_.x.max(0.) as u64).min(size.0 - 1);
    let y = ((size.1 as f32 - p_.y).max(0.) as u64).min(size.1 - 1);
    TileXy(Xy(origin.0.0 + x, origin.0.1 + y)).into_(w)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn relief_key_ignores_tiles_order() {
        // Given
        let tiles = [
            (WorldTileIndex(1), 3),
            (WorldTileIndex(2), 7),
            (WorldTileIndex(3), 0),
        ];

        // When
        let key = relief_key(tiles.iter().map(|(i, z)| (i, *z)));
        let reversed = relief_key(tiles.iter().rev().map(|(i, z)| (i, *z)));

        // Then
        assert_eq!(key, reversed);
    }

    #[test]
    fn relief_key_changes_with_relief() {
        // Given
        let tiles = [(WorldTileIndex(1), 3), (WorldTileIndex(2), 7)];
        let altered = [(WorldTileIndex(1), 3), (WorldTileIndex(2), 6)];
        let swapped = [(WorldTileIndex(1), 7), (WorldTileIndex(2), 3)];

        // When
        let key = relief_key(tiles.iter().map(|(i, z)| (i, *z)));

        // Then
        assert_ne!(key, relief_key(altered.iter().map(|(i, z)| (i, *z))));
        assert_ne!(key, relief_key(swapped.iter().map(|(i, z)| (i, *z))));
        assert_ne!(key, relief_key(tiles[..1].iter().map(|(i, z)| (i, *z))));
    }

    #[test]
    fn height_map_tile_in_border_region() {
        // Given: 25x9 world, 10x5 regions, corner region (2, 1) is 5x4 tiles from (20, 5)
        let w = WorldConfig::new(25, 9)
            .with_region_width(10)
            .with_region_height(5);
        let region = RegionXy(Xy(2, 1));
        let origin: TileXy = region.into_(&w);
        let cases = [
            // Mesh top-left (-0.5,-0.5) is region bottom-left tile (y inverted)
            (Vec2::new(-0.5, -0.5), (20, 8)),
            (Vec2::new(0.5, 0.5), (24, 5)),
            (Vec2::new(0.0, 0.0), (22, 7)),
        ];

        for (p, (x, y)) in cases {
            // When
            let tile = height_map_tile(p, origin, region.size(&w), &w);

            // Then
            let expected: WorldTileIndex = TileXy(Xy(x, y)).into_(&w);
            assert_eq!(tile, expected, "p={p:?}");
        }
    }
}
