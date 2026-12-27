use bevy::prelude::*;
use oc_root::geo::ScreenVec3;
use oc_root::{Wcfg, WorldConfig};
use oc_utils::{let_ok, let_some};

use super::terrain::sample_terrain_z;
use super::{Height, OrbitCamera, ZScale};
use crate::world::World;

/// Marker for the mouse cursor indicator circle
#[derive(Component)]
pub(super) struct CursorCircle;

/// Resource holding the current world-space cursor position
#[derive(Resource, Default)]
pub(super) struct CursorWorldPos(pub(super) Option<ScreenVec3>);

pub(super) fn spawn_cursor_circle(
    meshes: &mut Assets<Mesh>,
    materials: &mut Assets<StandardMaterial>,
    commands: &mut Commands,
) {
    let mesh = meshes.add(Annulus::new(0.9, 1.0).mesh().resolution(64).build());

    commands.spawn((
        Height,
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

pub(super) fn update_cursor_world_pos(
    windows: Query<&Window>,
    cameras: Query<(&Camera, &GlobalTransform), With<Camera3d>>,
    mut cursor_pos: ResMut<CursorWorldPos>,
    w: Res<Wcfg>,
    world: Res<World>,
    z_scale: Res<ZScale>,
    mut last: Local<Option<(Option<Vec2>, GlobalTransform, f32)>>,
) {
    let_ok!(window = windows.single(), return);
    let_ok!((camera, cam_transform) = cameras.single(), return);
    let_some!(w = &w.0, return);

    // Terrain picking is costly: only redo it when cursor, camera or relief changed
    let cursor = window.cursor_position();
    let inputs = Some((cursor, *cam_transform, z_scale.0));
    if *last == inputs {
        return;
    }
    *last = inputs;

    cursor_pos.0 = cursor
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
    let t_end = -ray.origin.z / dir.z;
    let step = w.geo_pixels_per_tile() as f32 / 2.;

    let mut previous = t_start;
    let mut t = t_start;
    for _ in 0..MAX_STEPS {
        t = t.min(t_end);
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

pub(super) fn update_cursor_circle_transform(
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

            // pos.z is already the terrain z: only add the anti z-fight offset
            transform.translation = ScreenVec3::new(pos.x, pos.y, pos.z + 0.5).into();
            transform.scale = Vec3::new(radius, radius, 1.0);
        }
    }
}
