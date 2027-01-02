use bevy::prelude::*;
use oc_root::geo::ScreenVec3;
use oc_root::{Wcfg, WorldConfig};
use oc_utils::{let_ok, let_some};

use super::terrain::sample_terrain_z;
use super::ZScale;
use crate::world::World;

/// Resource holding the current world-space cursor position (not displayed, used by squad symbols drag)
#[derive(Resource, Default)]
pub struct CursorWorldPos(pub Option<ScreenVec3>);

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
