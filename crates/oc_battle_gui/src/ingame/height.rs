// WARNING: massively rewroted with AI module
use std::f32::consts::{FRAC_PI_2, PI};

use bevy::color::palettes::css::WHITE;
use bevy::input::mouse::{AccumulatedMouseMotion, AccumulatedMouseScroll};
use bevy::light::CascadeShadowConfigBuilder;
use bevy::prelude::*;
use bevy_egui::{EguiContexts, EguiPrimaryContextPass, egui};
use bevy_heightmap::{HeightMap, HeightMapPlugin, ValueFunctionHeightMap};
use oc_geo::region::{RegionXy, WorldRegionIndex};
use oc_geo::tile::{TileXy, WorldTileIndex};
use oc_root::files::File;
use oc_root::geo::{ScreenVec3, WorldVec3};
use oc_root::{Wcfg, WcfgFrom, WcfgInto, WorldConfig};
use oc_utils::d2::Xy;
use oc_utils::{let_ok, let_some};

use crate::ingame::input::map_switch;
use crate::ingame::{InGameState, QuitHeightMap};
use crate::states::{AppState, GameConfig, PointerIn};
use crate::world::World;

mod interiors;
pub mod sepia;

use interiors::InteriorVolume;

pub struct HeightPlugin;

#[derive(Event)]
pub struct Spawn(pub Vec2);

#[derive(Component, Default)]
struct Height {}

/// A region terrain mesh. `z_pixels` is the real (not exaggerated) relief height of the region.
#[derive(Component)]
struct Terrain {
    z_pixels: f32,
}

/// Marker for the mouse cursor indicator circle
#[derive(Component)]
pub struct CursorCircle;

/// Resource holding the current world-space cursor position
#[derive(Resource, Default)]
pub struct CursorWorldPos(pub Option<ScreenVec3>);

/// Vertical exaggeration of the terrain relief (real relief is very flat compared to map size)
#[derive(Resource)]
pub struct ZScale(pub f32);

impl Default for ZScale {
    fn default() -> Self {
        Self(DEFAULT_Z_SCALE)
    }
}

const DEFAULT_Z_SCALE: f32 = 1.5;
const MIN_Z_SCALE: f32 = 1.;
const MAX_Z_SCALE: f32 = 20.;

const DEFAULT_PITCH: f32 = 50. * PI / 180.;
const MIN_PITCH: f32 = 10. * PI / 180.;
const MAX_PITCH: f32 = 89.5 * PI / 180.;
// Zoom range: around the battle view scale (see `setup_camera3d`, ~1300 for a 1080 pixels high
// window). Beyond: wheel switches to battle map or world map.
const MIN_DISTANCE: f32 = 1_000.;
const MAX_DISTANCE: f32 = 2_000.;
const FOV: f32 = PI / 4.;
/// Duration of the move from the (top-down) battle view to the height map view
const ENTER_DURATION: f32 = 0.5;
/// Max frame duration accounted in the enter move
const ENTER_MAX_FRAME: f32 = 1. / 30.;
/// Duration of the glide toward a clicked point
const CLICK_MOVE_DURATION: f32 = 0.1;

/// Classic "map viewer" camera: it looks at a `target` point on the ground from `distance`,
/// turned around the vertical axis by `yaw` (0 = looking north) and tilted by `pitch`
/// (angle above the horizon: 90° = top-down). Never rolls.
#[derive(Component, Debug, Clone)]
pub struct OrbitCamera {
    pub target: Vec3,
    pub yaw: f32,
    pub pitch: f32,
    pub distance: f32,
    default_distance: f32,
}

impl OrbitCamera {
    fn new(target: Vec3, distance: f32) -> Self {
        Self {
            target,
            yaw: 0.,
            pitch: DEFAULT_PITCH,
            distance,
            default_distance: distance,
        }
    }

    /// Ground direction the camera looks at
    fn forward(&self) -> Vec3 {
        Vec3::new(self.yaw.sin(), self.yaw.cos(), 0.)
    }

    /// Ground direction at the right of the screen
    fn right(&self) -> Vec3 {
        Vec3::new(self.yaw.cos(), -self.yaw.sin(), 0.)
    }

    fn transform(&self) -> Transform {
        let offset = -self.forward() * self.pitch.cos() + Vec3::Z * self.pitch.sin();
        // Camera looks at -Z with +Y up: tilt it toward the horizon, then turn it around Z
        let rotation =
            Quat::from_rotation_z(-self.yaw) * Quat::from_rotation_x(FRAC_PI_2 - self.pitch);
        Transform::from_translation(self.target + offset * self.distance).with_rotation(rotation)
    }

    /// World units covered by one window pixel at target distance
    fn units_per_pixel(&self, window_height: f32) -> f32 {
        2. * self.distance * (FOV / 2.).tan() / window_height.max(1.)
    }

    fn reset(&mut self) {
        self.yaw = 0.;
        self.pitch = DEFAULT_PITCH;
        self.distance = self.default_distance;
    }
}

#[derive(Component, Debug, Clone)]
pub struct OrbitTransition {
    from: OrbitView,
    to: OrbitView,
    elapsed: f32,
    duration: f32,
}

#[derive(Debug, Clone, Copy)]
struct OrbitView {
    pitch: f32,
    distance: f32,
}

impl OrbitTransition {
    fn new(from: OrbitView, to: OrbitView, duration: f32) -> Self {
        Self {
            from,
            to,
            elapsed: 0.,
            duration,
        }
    }

    fn finished(&self) -> bool {
        self.elapsed >= self.duration
    }

    /// Advance of `dt` and return the (pitch, distance) change to apply
    fn advance(&mut self, dt: f32) -> (f32, f32) {
        let before = ease_in_out(self.elapsed / self.duration);
        self.elapsed = (self.elapsed + dt).min(self.duration);
        let progress = ease_in_out(self.elapsed / self.duration) - before;
        (
            (self.to.pitch - self.from.pitch) * progress,
            (self.to.distance - self.from.distance) * progress,
        )
    }
}

/// Glide of the camera target toward a clicked point. Applied as deltas, so other moves (drag, keys)
/// made during the glide are kept.
#[derive(Component, Debug, Clone)]
pub struct OrbitMove {
    from: Vec2,
    to: Vec2,
    elapsed: f32,
    duration: f32,
}

impl OrbitMove {
    fn new(from: Vec2, to: Vec2, duration: f32) -> Self {
        Self {
            from,
            to,
            elapsed: 0.,
            duration,
        }
    }

    fn finished(&self) -> bool {
        self.elapsed >= self.duration
    }

    /// Advance of `dt` and return the target change to apply
    fn advance(&mut self, dt: f32) -> Vec2 {
        let before = ease_in_out(self.elapsed / self.duration);
        self.elapsed = (self.elapsed + dt).min(self.duration);
        let progress = ease_in_out(self.elapsed / self.duration) - before;
        (self.to - self.from) * progress
    }
}

fn ease_in_out(t: f32) -> f32 {
    let t = t.clamp(0., 1.);
    if t < 0.5 {
        4. * t * t * t
    } else {
        1. - (-2. * t + 2.).powi(3) / 2.
    }
}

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
                    glide_camera3d,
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

// FIXME: avoid blocking way of background + mesh generation by doing it in background and before real need
#[allow(clippy::too_many_arguments)]
fn on_spawn(
    center: On<Spawn>,
    g: Res<GameConfig>,
    files: Res<crate::states::GuiFiles>,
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

    let regions: Vec<WorldRegionIndex> = world.tiles.keys().cloned().collect();
    let mut region_materials = rustc_hash::FxHashMap::default();
    let grid_size = UVec2::new(g.w.region_width() as u32, g.w.region_height() as u32);

    for region in regions {
        let background = File::RegionSepia {
            index: region.0,
            width: g.w.region_width(),
            height: g.w.region_height(),
        };
        if !files.fs(background).exists() {
            tracing::warn!(
                "Can't build heigh map for region {region:?}: background file {} do not exist",
                files.fs(background).display()
            );
            continue;
        }
        let texture: Handle<Image> = asset_server.load(files.asset(background));
        tracing::trace!(name = "ingame-height-on-spawn-mesh-generate", region = ?region);

        let Some(tiles) = world.tiles.get(&region) else {
            tracing::warn!("Can't build heigh map for region {region:?}: no known tiles",);
            continue;
        };
        let z_max = tiles.values().map(|tile| tile.z).max().unwrap_or_default();
        let mesh: Handle<Mesh> = meshes.add(
            ValueFunctionHeightMap(|p: Vec2| {
                // p is given as retlative like (top-left) -0.5,-0.5, (center) 0.0,0.0, etc.
                // So, add 0.5 to have something relative from 0.0 to 1.0,
                // then, * region_width/ieght to find point is.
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
        let x = region_.0.0 as f32 * width;
        let y = region_.0.1 as f32 * height;
        let x = x + width / 2.;
        let y = y + height / 2.;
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
            Height::default(),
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
    let mesh = meshes.add(Annulus::new(0.9, 1.0).mesh().resolution(64).build());

    commands.spawn((
        Height::default(),
        CursorCircle,
        Mesh3d(mesh),
        MeshMaterial3d(materials.add(StandardMaterial {
            base_color: Color::srgba(1.0, 1.0, 1.0, 0.8),
            alpha_mode: AlphaMode::Blend,
            unlit: true, // ignore lighting so it's always visible
            double_sided: true,
            cull_mode: None,
            ..default()
        })),
        Transform::default(),
        Visibility::Hidden, // hide until we have a valid hit
    ));

    commands.insert_resource(CursorWorldPos::default());
}

fn spawn_interiors(
    g: &oc_network::GameConfig,
    world: &World,
    z_scale: f32,
    region_materials: &rustc_hash::FxHashMap<WorldRegionIndex, Handle<StandardMaterial>>,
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
        let i: WorldTileIndex = xy.into_(&g.w);
        let region = WorldRegionIndex::from_(i, &g.w);
        let tile = world.tiles.get(&region)?.get(&i)?;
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
                Height::default(),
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

fn on_quit(_: On<QuitHeightMap>, mut commands: Commands, heights: Query<Entity, With<Height>>) {
    tracing::debug!("Despawn height map");
    for entity in &heights {
        commands.entity(entity).despawn();
    }
}

fn apply_z_scale(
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

fn update_cursor_world_pos(
    windows: Query<&Window>,
    cameras: Query<(&Camera, &GlobalTransform), With<Camera3d>>,
    mut cursor_pos: ResMut<CursorWorldPos>,
    w: Res<Wcfg>,
    world: Res<World>,
    z_scale: Res<ZScale>,
) {
    let_ok!(window = windows.single(), return);
    let_ok!((camera, cam_transform) = cameras.single(), return);
    let_some!(w = &w.0, return);

    cursor_pos.0 = window
        .cursor_position()
        .and_then(|cursor| camera.viewport_to_world(cam_transform, cursor).ok())
        .and_then(|ray| pick_terrain(ray, w, &world, z_scale.0))
        .map(Into::into);
}

/// Find where the ray hits the terrain by marching along it (tile by tile) in the band where relief can be,
/// then refining by bisection.
fn pick_terrain(ray: Ray3d, w: &WorldConfig, world: &World, z_scale: f32) -> Option<Vec3> {
    const MAX_STEPS: usize = 20_000;
    const REFINE_STEPS: usize = 10;

    let dir = *ray.direction;
    if dir.z >= -1e-6 {
        return None;
    }

    let ground = |p: Vec3| sample_terrain_z(w, world, &p.into()) * z_scale;
    let above = |t: f32| {
        let p = ray.get_point(t);
        p.z > ground(p)
    };

    let top = w.z_to_pixels(u8::MAX) * z_scale;
    let t_start = ((top - ray.origin.z) / dir.z).max(0.);
    let t_end = (0. - ray.origin.z) / dir.z;
    let step = w.geo_pixels_per_tile() as f32 / 2.;

    let mut previous = t_start;
    let mut t = t_start;
    for _ in 0..MAX_STEPS {
        if t >= t_end {
            t = t_end;
        }
        if !above(t) {
            let (mut lo, mut hi) = (previous, t);
            for _ in 0..REFINE_STEPS {
                let mid = (lo + hi) / 2.;
                if above(mid) {
                    lo = mid;
                } else {
                    hi = mid;
                }
            }
            let p = ray.get_point(hi);
            return Some(Vec3::new(p.x, p.y, ground(p)));
        }
        if t >= t_end {
            break;
        }
        previous = t;
        t += step;
    }

    let p = ray.get_point(t_end);
    Some(Vec3::new(p.x, p.y, 0.))
}

fn update_cursor_circle_transform(
    cursor_pos: Res<CursorWorldPos>,
    cameras: Query<&OrbitCamera>,
    mut circle: Query<(&mut Transform, &mut Visibility), With<CursorCircle>>,
) {
    let Ok((mut transform, mut visibility)) = circle.single_mut() else {
        return;
    };

    match cursor_pos.0 {
        None => {
            *visibility = Visibility::Hidden;
        }
        Some(pos) => {
            *visibility = Visibility::Inherited;
            // Keep the circle readable whatever the zoom
            let radius = cameras
                .single()
                .map(|c| (c.distance * 0.01).clamp(3., 200.))
                .unwrap_or(5.);

            // pos.z est déjà terrain_z, on ajoute juste l'offset anti z-fight
            transform.translation = ScreenVec3::new(pos.x, pos.y, pos.z + 0.5).into();
            transform.scale = Vec3::new(radius, radius, 1.0);
        }
    }
}

/// Terrain height (not exaggerated) at given position, 0.0 outside the known world.
fn sample_terrain_z(w: &WorldConfig, world: &World, pos: &ScreenVec3) -> f32 {
    let pos = WorldVec3::from_(*pos, w);
    if pos.x < 0.
        || pos.y < 0.
        || pos.x >= w.world_width_pixels() as f32
        || pos.y >= w.world_height_pixels() as f32
    {
        return 0.;
    }
    let (x, y) = (
        (pos.x / w.geo_pixels_per_tile() as f32) as u64,
        (pos.y / w.geo_pixels_per_tile() as f32) as u64,
    );
    let tile = TileXy(Xy(x, y));
    let tile = WorldTileIndex::from_(tile, w);
    let region = WorldRegionIndex::from_(tile, w);

    world
        .tiles
        .get(&region)
        .and_then(|tiles| tiles.get(&tile).map(|tile| w.z_to_pixels(tile.z)))
        .unwrap_or_default()
}

fn animate_camera3d(
    time: Res<Time<Real>>,
    keys: Res<ButtonInput<KeyCode>>,
    mut commands: Commands,
    mut cameras: Query<(
        Entity,
        &mut OrbitCamera,
        &mut OrbitTransition,
        &mut Transform,
    )>,
) {
    let dt = time.delta_secs().min(ENTER_MAX_FRAME);
    for (entity, mut orbit, mut transition, mut transform) in &mut cameras {
        // View reset: the move is no longer relevant
        if keys.just_pressed(KeyCode::Home) {
            commands.entity(entity).remove::<OrbitTransition>();
            continue;
        }
        let (pitch, distance) = transition.advance(dt);
        orbit.pitch = (orbit.pitch + pitch).clamp(MIN_PITCH, MAX_PITCH);
        orbit.distance = (orbit.distance + distance).clamp(MIN_DISTANCE, MAX_DISTANCE);
        *transform = orbit.transform();

        if transition.finished() {
            commands.entity(entity).remove::<OrbitTransition>();
        }
    }
}

fn glide_camera3d(
    time: Res<Time<Real>>,
    mut commands: Commands,
    mut cameras: Query<(Entity, &mut OrbitCamera, &mut OrbitMove, &mut Transform)>,
) {
    // Ground z of the target is then followed by `control_camera3d`
    let dt = time.delta_secs().min(ENTER_MAX_FRAME);
    for (entity, mut orbit, mut move_, mut transform) in &mut cameras {
        let delta = move_.advance(dt);
        orbit.target += delta.extend(0.);
        *transform = orbit.transform();
        if move_.finished() {
            commands.entity(entity).remove::<OrbitMove>();
        }
    }
}

/// Left click (press and release without moving, which would be a drag): move the map to the
/// clicked point.
#[allow(clippy::too_many_arguments)]
fn click_to_move(
    mut commands: Commands,
    buttons: Res<ButtonInput<MouseButton>>,
    keys: Res<ButtonInput<KeyCode>>,
    pointer: Res<State<PointerIn>>,
    window: Single<&Window>,
    cursor: Res<CursorWorldPos>,
    cameras: Query<(Entity, &OrbitCamera), With<Camera3d>>,
    mut pressed_at: Local<Option<Vec2>>,
) {
    let on_map = *pointer.get() == PointerIn::Battle;
    let ctrl = keys.any_pressed([KeyCode::ControlLeft, KeyCode::ControlRight]);

    if buttons.just_pressed(MouseButton::Left) {
        *pressed_at = window.cursor_position().filter(|_| on_map && !ctrl);
    }
    if !buttons.just_released(MouseButton::Left) {
        return;
    }
    if !on_map || ctrl {
        return;
    }
    let_some!(point = cursor.0, return);
    let point: Vec3 = point.into();

    for (entity, orbit) in &cameras {
        tracing::debug!("Move height map to {point:?}");
        commands.entity(entity).insert(OrbitMove::new(
            orbit.target.truncate(),
            point.truncate(),
            CLICK_MOVE_DURATION,
        ));
    }
}

/// Map viewer controls:
/// - right (or ctrl + left) drag: grab and move the map, like in the battle view
/// - middle drag: rotate around the vertical axis only (camera height and tilt are kept)
/// - left click: move the map to the clicked point (see `click_to_move`)
/// - wheel: zoom toward the cursor, beyond max zoom out: world map, beyond max zoom in: battle map
/// - arrows / WASD (ZQSD on azerty): move, Q/E (A/E on azerty): rotate, R/F: tilt
/// - page up/down: relief exaggeration, home: reset view
#[allow(clippy::too_many_arguments)]
fn control_camera3d(
    mut commands: Commands,
    motion: Res<AccumulatedMouseMotion>,
    scroll: Res<AccumulatedMouseScroll>,
    buttons: Res<ButtonInput<MouseButton>>,
    keys: Res<ButtonInput<KeyCode>>,
    pointer: Res<State<PointerIn>>,
    time: Res<Time<Real>>,
    window: Single<&Window>,
    cursor: Res<CursorWorldPos>,
    w: Res<Wcfg>,
    world: Res<World>,
    mut z_scale: ResMut<ZScale>,
    mut cameras: Query<(&mut OrbitCamera, &mut Transform), With<Camera3d>>,
) {
    const ROTATE_SPEED: f32 = 0.005; // radians per pixel
    const ZOOM_SPEED: f32 = 0.15;
    const KEY_MOVE_SPEED: f32 = 900.; // window pixels per second
    const KEY_ROTATE_SPEED: f32 = 1.5; // radians per second
    const Z_SCALE_SPEED: f32 = 1.5; // factor per second

    let_some!(w = &w.0, return);
    let dt = time.delta_secs();
    let on_map = *pointer.get() == PointerIn::Battle;
    let ctrl = keys.any_pressed([KeyCode::ControlLeft, KeyCode::ControlRight]);
    let panning =
        buttons.pressed(MouseButton::Right) || (buttons.pressed(MouseButton::Left) && ctrl);
    let rotating = !panning && buttons.pressed(MouseButton::Middle);

    // Relief exaggeration
    let mut z_factor = 1.;
    if keys.pressed(KeyCode::PageUp) {
        z_factor *= Z_SCALE_SPEED.powf(dt);
    }
    if keys.pressed(KeyCode::PageDown) {
        z_factor /= Z_SCALE_SPEED.powf(dt);
    }
    if z_factor != 1. {
        z_scale.0 = (z_scale.0 * z_factor).clamp(MIN_Z_SCALE, MAX_Z_SCALE);
    }

    for (mut orbit, mut transform) in &mut cameras {
        let before = orbit.clone();
        let units_per_pixel = orbit.units_per_pixel(window.height());

        // Mouse
        if on_map && motion.delta != Vec2::ZERO {
            let delta = motion.delta;
            if rotating {
                orbit.yaw += delta.x * ROTATE_SPEED;
            } else if panning {
                // Ground follows the cursor. Vertical screen moves cover more ground when camera is tilted.
                let (right, forward) = (orbit.right(), orbit.forward());
                let pitch_sin = orbit.pitch.sin().max(0.3);
                orbit.target -= right * delta.x * units_per_pixel;
                orbit.target += forward * delta.y * units_per_pixel / pitch_sin;
            }
        }

        // Wheel beyond zoom limits leaves the height map (only from an already reached limit, so
        // the wheel move which reaches it doesn't also switch)
        if on_map && scroll.delta.y < 0. && orbit.distance >= MAX_DISTANCE {
            map_switch::height_to_world(&mut commands);
            return;
        }
        if on_map && scroll.delta.y > 0. && orbit.distance <= MIN_DISTANCE {
            map_switch::height_to_battle(&mut commands);
            return;
        }

        if on_map && scroll.delta.y != 0. {
            let distance = (orbit.distance * (-scroll.delta.y * ZOOM_SPEED).exp())
                .clamp(MIN_DISTANCE, MAX_DISTANCE);
            // Zoom toward the point under the cursor
            if let Some(cursor) = cursor.0 {
                let cursor: Vec3 = cursor.into();
                let ratio = 1. - distance / orbit.distance;
                let shift = (cursor - orbit.target) * Vec3::new(ratio, ratio, 0.);
                orbit.target += shift;
            }
            orbit.distance = distance;
        }

        // Keyboard
        let mut move_ = Vec2::ZERO;
        if keys.any_pressed([KeyCode::ArrowLeft, KeyCode::KeyA]) {
            move_.x -= 1.;
        }
        if keys.any_pressed([KeyCode::ArrowRight, KeyCode::KeyD]) {
            move_.x += 1.;
        }
        if keys.any_pressed([KeyCode::ArrowUp, KeyCode::KeyW]) {
            move_.y += 1.;
        }
        if keys.any_pressed([KeyCode::ArrowDown, KeyCode::KeyS]) {
            move_.y -= 1.;
        }
        if move_ != Vec2::ZERO && !ctrl {
            let move_ = move_.normalize() * KEY_MOVE_SPEED * units_per_pixel * dt;
            let (right, forward) = (orbit.right(), orbit.forward());
            orbit.target += right * move_.x + forward * move_.y;
        }
        if keys.pressed(KeyCode::KeyQ) {
            orbit.yaw -= KEY_ROTATE_SPEED * dt;
        }
        if keys.pressed(KeyCode::KeyE) {
            orbit.yaw += KEY_ROTATE_SPEED * dt;
        }
        if keys.pressed(KeyCode::KeyR) {
            orbit.pitch += KEY_ROTATE_SPEED * dt;
        }
        if keys.pressed(KeyCode::KeyF) && !ctrl {
            orbit.pitch -= KEY_ROTATE_SPEED * dt;
        }
        if keys.just_pressed(KeyCode::Home) {
            orbit.reset();
        }

        // Constraints
        orbit.yaw = orbit.yaw.rem_euclid(2. * PI);
        orbit.pitch = orbit.pitch.clamp(MIN_PITCH, MAX_PITCH);
        orbit.target.x = orbit.target.x.clamp(0., w.world_width_pixels() as f32);
        orbit.target.y = orbit.target.y.clamp(0., w.world_height_pixels() as f32);
        // Orbit around the ground, not around z=0
        let target = orbit.target;
        orbit.target.z = sample_terrain_z(w, &world, &target.into()) * z_scale.0;

        if orbit.target != before.target
            || orbit.yaw != before.yaw
            || orbit.pitch != before.pitch
            || orbit.distance != before.distance
            || transform.is_added()
        {
            *transform = orbit.transform();
        }
    }
}

fn help(mut contexts: EguiContexts, z_scale: Res<ZScale>) {
    let_ok!(ctx = contexts.ctx_mut(), return);
    egui::Area::new(egui::Id::new("height-help"))
        .anchor(egui::Align2::LEFT_BOTTOM, egui::vec2(8., -8.))
        .interactable(false)
        .show(ctx, |ui| {
            egui::Frame::popup(ui.style()).show(ui, |ui| {
                ui.small(format!(
                    "Relief x{:.1} (PgUp/PgDn) · Right/Ctrl+left drag: move · Left drag: rotate · Left click: go to\n\
                     Wheel: zoom (beyond max: world map, beyond min: battle map) · Arrows/WASD: move · Q/E: rotate · R/F: tilt · Home: reset",
                    z_scale.0
                ));
            });
        });
}

/// Map the height map is entered from
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EnterFrom {
    Battle,
    World,
}

/// Camera distance when entering the height map
fn enter_distance(from: EnterFrom, window_height: f32) -> f32 {
    match from {
        // Same ground size as in the 2D view at the window center
        EnterFrom::Battle => {
            (window_height / 2. / (FOV / 2.).tan()).clamp(MIN_DISTANCE, MAX_DISTANCE)
        }
        // Coming from the most zoomed out view: start at max zoom out
        EnterFrom::World => MAX_DISTANCE,
    }
}

pub fn setup_camera3d(commands: &mut Commands, center: &Vec2, window_height: f32, from: EnterFrom) {
    let distance = enter_distance(from, window_height);
    let mut orbit = OrbitCamera::new(center.extend(0.), distance);
    // Start from the battle view (top-down) and move to the height map view
    let to = OrbitView {
        pitch: orbit.pitch,
        distance: orbit.distance,
    };
    let from = OrbitView {
        pitch: MAX_PITCH,
        distance: orbit.distance,
    };
    orbit.pitch = from.pitch;
    let transition = OrbitTransition::new(from, to, ENTER_DURATION);
    let transform = orbit.transform();

    commands.spawn((
        // Camera2d is despawned: egui windows must be displayed by this camera (see `spawn_camera2d`)
        bevy_egui::PrimaryEguiContext,
        Camera3d::default(),
        Projection::Perspective(PerspectiveProjection {
            fov: FOV,
            near: 1.,
            // Low tilt sees far beyond the target
            far: 200_000.,
            ..default()
        }),
        AmbientLight {
            brightness: 250.,
            ..default()
        },
        orbit,
        transition,
        transform,
    ));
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

#[cfg(test)]
mod tests {
    use super::*;

    fn assert_close(a: Vec3, b: Vec3) {
        assert!(a.distance(b) < 1e-4, "{a:?} != {b:?}");
    }

    #[test]
    fn enter_from_world_is_max_zoom_out_and_from_battle_is_battle_scale() {
        // Given
        let window_height = 1080.;

        // When
        let from_world = enter_distance(EnterFrom::World, window_height);
        let from_battle = enter_distance(EnterFrom::Battle, window_height);

        // Then
        assert_eq!(from_world, MAX_DISTANCE);
        assert!(from_battle > MIN_DISTANCE && from_battle < MAX_DISTANCE);
    }

    #[test]
    fn orbit_camera_looks_at_target() {
        for yaw in [0., 0.7, PI, 4.] {
            for pitch in [MIN_PITCH, DEFAULT_PITCH, MAX_PITCH] {
                // Given
                let mut orbit = OrbitCamera::new(Vec3::new(100., 200., 10.), 500.);
                orbit.yaw = yaw;
                orbit.pitch = pitch;

                // When
                let transform = orbit.transform();

                // Then
                let to_target = (orbit.target - transform.translation).normalize();
                assert_close(*transform.forward(), to_target);
                assert!((transform.translation.distance(orbit.target) - 500.).abs() < 1e-3);
                // Never rolls: screen right stays horizontal and matches ground right
                assert_close(*transform.right(), orbit.right());
            }
        }
    }

    #[test]
    fn orbit_transition_reaches_target_whatever_frame_rate() {
        for dt in [1. / 144., 1. / 60., 0.1, 0.5, 2.] {
            // Given
            let from = OrbitView {
                pitch: MAX_PITCH,
                distance: 1000.,
            };
            let to = OrbitView {
                pitch: DEFAULT_PITCH,
                distance: 600.,
            };
            let mut transition = OrbitTransition::new(from, to, 1.2);
            let (mut pitch, mut distance) = (from.pitch, from.distance);

            // When
            let mut frames = 0;
            while !transition.finished() {
                let (dp, dd) = transition.advance(dt);
                pitch += dp;
                distance += dd;
                frames += 1;
                assert!(frames < 10_000);
            }

            // Then
            assert!((pitch - to.pitch).abs() < 1e-4, "dt={dt}: {pitch}");
            assert!((distance - to.distance).abs() < 1e-2, "dt={dt}: {distance}");
        }
    }

    #[test]
    fn orbit_move_reaches_clicked_point_whatever_frame_rate() {
        for dt in [1. / 144., 1. / 60., 0.1, 0.5, 2.] {
            // Given
            let (from, to) = (Vec2::new(100., 200.), Vec2::new(5_000., -300.));
            let mut move_ = OrbitMove::new(from, to, 0.4);
            let mut target = from;

            // When
            let mut frames = 0;
            while !move_.finished() {
                target += move_.advance(dt);
                frames += 1;
                assert!(frames < 10_000);
            }

            // Then
            assert!(target.distance(to) < 1e-2, "dt={dt}: {target}");
        }
    }

    #[test]
    fn orbit_camera_default_looks_north() {
        // Given
        let orbit = OrbitCamera::new(Vec3::ZERO, 500.);

        // When
        let transform = orbit.transform();

        // Then
        let forward = transform.forward();
        assert!(forward.y > 0. && forward.z < 0. && forward.x.abs() < 1e-5);
    }
}
