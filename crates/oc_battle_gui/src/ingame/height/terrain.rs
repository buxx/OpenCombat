use bevy::color::palettes::css::WHITE;
use bevy::light::CascadeShadowConfigBuilder;
use bevy::prelude::*;
use bevy_heightmap::{HeightMap, ValueFunctionHeightMap};
use oc_geo::region::{RegionXy, WorldRegionIndex};
use oc_geo::tile::{TileXy, WorldTileIndex};
use oc_root::files::File;
use oc_root::geo::{ScreenVec3, WorldVec2, WorldVec3};
use oc_root::{Wcfg, WcfgFrom, WcfgInto, WorldConfig};
use oc_utils::d2::Xy;
use oc_utils::let_some;
use oc_world::interior::Interior;
use rustc_hash::FxHashMap;

use super::camera::OrbitCamera;
use super::cursor::spawn_cursor_circle;
use super::interiors::{self, InteriorVolume};
use super::spawn_zones;
use super::{Height, Spawn};
use crate::ingame::camera::region::{UpdateRegions, region_at};
use crate::ingame::region::ForgottenRegion;
use crate::states::{GameConfig, GuiFiles};
use crate::world::{InsertedTiles, World};

const DEFAULT_Z_SCALE: f32 = 1.5;
pub(super) const MIN_Z_SCALE: f32 = 1.;
pub(super) const MAX_Z_SCALE: f32 = 20.;
const MAX_MESH_VERTICES_PER_SIDE: u64 = 250;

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

#[derive(Component)]
pub(super) struct TerrainPart;

#[derive(Event)]
pub(super) struct SpawnTerrain;

#[derive(Resource, Default)]
pub(super) struct TerrainOutdated(bool);

pub(super) fn on_spawn(
    center: On<Spawn>,
    mut outdated: ResMut<TerrainOutdated>,
    mut materials: ResMut<Assets<StandardMaterial>>,
    mut meshes: ResMut<Assets<Mesh>>,
    mut commands: Commands,
) {
    tracing::debug!("Spawn height map");
    tracing::trace!(name="ingame-height-on-spawn-center", center=?center.0);
    outdated.0 = false;
    commands.trigger(SpawnTerrain);
    spawn_cursor_circle(&mut meshes, &mut materials, &mut commands);
}

pub(super) fn on_inserted_tiles(_: On<InsertedTiles>, mut outdated: ResMut<TerrainOutdated>) {
    outdated.0 = true;
}

pub(super) fn on_forgotten_region(_: On<ForgottenRegion>, mut outdated: ResMut<TerrainOutdated>) {
    outdated.0 = true;
}

/// Spawn terrain again once per frame at most, whatever count of regions changed
pub(super) fn refresh_terrain(mut outdated: ResMut<TerrainOutdated>, mut commands: Commands) {
    if outdated.0 {
        outdated.0 = false;
        commands.trigger(SpawnTerrain);
    }
}

/// Listen regions around the height map center when it moves to another region (like the battle
/// map does when its camera moves)
pub(super) fn follow_regions(
    mut commands: Commands,
    w: Res<Wcfg>,
    cameras: Query<&OrbitCamera, With<Camera3d>>,
    mut last: Local<Option<RegionXy>>,
) {
    let_some!(w = &w.0, return);
    for orbit in &cameras {
        let center = orbit.target.truncate();
        let region = region_at(w, center);
        if *last != Some(region) {
            *last = Some(region);
            commands.trigger(UpdateRegions(center));
        }
    }
}

// FIXME: avoid blocking way of background + mesh generation by doing it in background and before real need
// (meshes are cached: only the first visit, and changed regions, are blocking)
#[allow(clippy::too_many_arguments)]
pub(super) fn on_spawn_terrain(
    _: On<SpawnTerrain>,
    parts: Query<Entity, With<TerrainPart>>,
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
    let_some!(g = &g.0, return);
    let_some!(files = &files.0, return);
    tracing::debug!("Spawn height map terrain ({} regions)", world.tiles.len());
    for entity in &parts {
        commands.entity(entity).despawn();
    }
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
            commands.spawn((Height, TerrainPart, Terrain { z_pixels }, overlay));
        }

        commands.spawn((
            Height,
            TerrainPart,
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
    let step = mesh_step(size);
    let z_max = tiles.values().map(|tile| tile.z).max().unwrap_or_default();
    let mesh: Handle<Mesh> = meshes.add(
        ValueFunctionHeightMap(|p: Vec2| {
            // A flat region (z_max == 0) would give 0/0 = NaN heights: nothing displayed
            if z_max == 0 {
                return 0.;
            }
            let z = height_map_z(p, origin, size, step, &g.w, |i| tiles.get(&i).map(|t| t.z));
            z / z_max as f32
        })
        .build_mesh(mesh_grid(size, step)),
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
                TerrainPart,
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

/// Tiles between two terrain mesh vertices of a region of `size` tiles (same on both axes)
fn mesh_step(size: Xy) -> u64 {
    size.0
        .max(size.1)
        .div_ceil(MAX_MESH_VERTICES_PER_SIDE)
        .max(1)
}

/// Terrain mesh grid (vertices count on each axis) of a region of `size` tiles
fn mesh_grid(size: Xy, step: u64) -> UVec2 {
    // At least 2 vertices per axis: a grid of one vertex has no quad (and divides by zero)
    let count = |tiles: u64| tiles.div_ceil(step).max(2) as u32;
    UVec2::new(count(size.0), count(size.1))
}

/// Region tile (relative to region origin) under height map point `p` of a region of `size`
/// tiles. `p` is given relative to the mesh like (top-left) -0.5,-0.5, (center) 0.0,0.0.
fn height_map_local_tile(p: Vec2, size: Xy) -> Xy {
    // Add 0.5 to have something relative from 0.0 to 1.0, then * region size in tiles
    let p_ = Vec2::new((p.x + 0.5) * size.0 as f32, (p.y + 0.5) * size.1 as f32);
    // Mesh y is inverted
    let x = (p_.x.max(0.) as u64).min(size.0 - 1);
    let y = ((size.1 as f32 - p_.y).max(0.) as u64).min(size.1 - 1);
    Xy(x, y)
}

/// World tile under height map point `p` of a region starting at tile `origin`, of `size` tiles
#[cfg(test)]
fn height_map_tile(p: Vec2, origin: TileXy, size: Xy, w: &WorldConfig) -> WorldTileIndex {
    let Xy(x, y) = height_map_local_tile(p, size);
    TileXy(Xy(origin.0.0 + x, origin.0.1 + y)).into_(w)
}

/// Mean z of the tiles around height map point `p` (see [`height_map_local_tile`]), in a square
/// of `step` tiles (the mesh resolution), so relief between two vertices is not skipped. Unknown
/// tiles count as 0.
fn height_map_z(
    p: Vec2,
    origin: TileXy,
    size: Xy,
    step: u64,
    w: &WorldConfig,
    z: impl Fn(WorldTileIndex) -> Option<u8>,
) -> f32 {
    let Xy(x, y) = height_map_local_tile(p, size);
    let around = |v: u64, size: u64| {
        let from = v.saturating_sub(step / 2);
        from..(from + step).min(size)
    };
    let (mut sum, mut count) = (0u32, 0u32);
    for y in around(y, size.1) {
        for x in around(x, size.0) {
            let i: WorldTileIndex = TileXy(Xy(origin.0.0 + x, origin.0.1 + y)).into_(w);
            sum += z(i).unwrap_or_default() as u32;
            count += 1;
        }
    }
    sum as f32 / count.max(1) as f32
}

#[cfg(test)]
mod tests {
    use oc_root::physics::Meters;

    use super::*;

    /// 20x20 tiles world of 5 pixels tiles, 10x10 tiles regions (50x50 pixels)
    fn world() -> WorldConfig {
        WorldConfig::new(20, 20)
            .with_geo_pixels_per_meters(5.)
            .with_geo_pixels_per_tile(5)
            .with_geo_meters_per_z(Meters(0.1))
            .with_region_width(10)
            .with_region_height(10)
    }

    #[derive(Resource, Default)]
    struct Received(Vec<Vec2>, u32);

    fn app() -> App {
        let mut app = App::new();
        app.insert_resource(Wcfg(Some(world())))
            .init_resource::<Received>()
            .init_resource::<TerrainOutdated>()
            .add_observer(|e: On<UpdateRegions>, mut r: ResMut<Received>| r.0.push(e.0))
            .add_observer(|_: On<SpawnTerrain>, mut r: ResMut<Received>| r.1 += 1)
            .add_observer(on_inserted_tiles)
            .add_observer(on_forgotten_region)
            .add_systems(Update, (follow_regions, refresh_terrain));
        app
    }

    fn move_camera(app: &mut App, target: Vec2) {
        let mut query = app.world_mut().query::<&mut OrbitCamera>();
        query.single_mut(app.world_mut()).unwrap().target = target.extend(0.);
    }

    #[test]
    fn regions_follow_height_map_center_when_it_changes_of_region() {
        // Given: camera in region (0, 1)
        let mut app = app();
        let camera = OrbitCamera::new(Vec3::new(10., 10., 0.), 1.);
        app.world_mut().spawn((Camera3d::default(), camera));

        // When / Then: first frame listens regions around center
        app.update();
        assert_eq!(app.world().resource::<Received>().0, [Vec2::new(10., 10.)]);

        // When / Then: move in the same region, nothing to do
        move_camera(&mut app, Vec2::new(40., 10.));
        app.update();
        assert_eq!(app.world().resource::<Received>().0.len(), 1);

        // When / Then: move to region (1, 1)
        move_camera(&mut app, Vec2::new(60., 10.));
        app.update();
        assert_eq!(app.world().resource::<Received>().0[1], Vec2::new(60., 10.));
    }

    #[test]
    fn terrain_is_spawned_again_once_when_regions_change() {
        // Given
        let mut app = app();
        app.update();
        assert_eq!(app.world().resource::<Received>().1, 0);

        // When: tiles of two regions received and one region forgotten in the same frame
        app.world_mut().trigger(InsertedTiles(WorldRegionIndex(1)));
        app.world_mut().trigger(InsertedTiles(WorldRegionIndex(3)));
        app.world_mut()
            .trigger(ForgottenRegion(WorldRegionIndex(0)));
        app.update();
        app.update();

        // Then
        assert_eq!(app.world().resource::<Received>().1, 1);
    }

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
    fn mesh_has_a_vertex_per_tile_in_small_regions() {
        // Given
        let size = Xy(200, 120);

        // When
        let step = mesh_step(size);

        // Then
        assert_eq!(step, 1);
        assert_eq!(mesh_grid(size, step), UVec2::new(200, 120));
    }

    #[test]
    fn mesh_vertices_are_capped_in_big_regions() {
        // Given: huge map region, and its smaller border region
        let (full, border) = (Xy(1000, 1000), Xy(1000, 532));

        // When
        let (full_step, border_step) = (mesh_step(full), mesh_step(border));

        // Then: same resolution on both axes
        assert_eq!(full_step, 4);
        assert_eq!(mesh_grid(full, full_step), UVec2::new(250, 250));
        assert_eq!(border_step, 4);
        assert_eq!(mesh_grid(border, border_step), UVec2::new(250, 133));
    }

    #[test]
    fn mesh_grid_has_at_least_two_vertices_per_axis() {
        assert_eq!(mesh_grid(Xy(1, 1), 1), UVec2::new(2, 2));
    }

    #[test]
    fn height_map_z_is_mean_of_tiles_around() {
        // Given: 20x20 world, z is 10 on tile (9, 10) only, 0 elsewhere
        let w = world();
        let peak: WorldTileIndex = TileXy(Xy(9, 10)).into_(&w);
        let z = |i| Some(if i == peak { 10 } else { 0 });
        // Mesh center is tile (10, 10)
        let center = Vec2::ZERO;

        // When
        let one = height_map_z(center, TileXy(Xy(0, 0)), Xy(20, 20), 1, &w, z);
        let four = height_map_z(center, TileXy(Xy(0, 0)), Xy(20, 20), 2, &w, z);

        // Then: step 1 reads its tile only; step 2 averages tiles (9..11, 9..11)
        assert_eq!(one, 0.);
        assert_eq!(four, 10. / 4.);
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
