//! Height map to world map transition: world map starts zoomed in so that it shows the ground
//! as the height map did (same point at window center, same ground size), then zooms out to the
//! whole world map.

use bevy::prelude::*;
use oc_root::{Wcfg, WorldConfig};
use oc_utils::let_some;

use crate::ingame::{
    camera::{self, map::world_map_point_to_bevy_world_point},
    draw::world::WorldMapDisplay,
};

/// Duration of the zoom out to the whole world map
const DURATION: f32 = 0.35;
/// Max frame duration accounted in the zoom (first frames can be long: maps switch)
const MAX_FRAME: f32 = 1. / 30.;

/// Start the world map zoom out from a view of the ground
#[derive(Debug, Clone, Event)]
pub struct ZoomOutWorldMapFrom {
    /// Ground point at window center (battle/world pixels)
    pub center: Vec2,
    /// Ground pixels covered by one window pixel
    pub units_per_pixel: f32,
}

/// World map zoom out in progress
#[derive(Debug, Default, Resource)]
pub struct WorldZoom(Option<Zoom>);

#[derive(Debug, Clone, Copy)]
struct Zoom {
    center: Vec2,
    units_per_pixel: f32,
    elapsed: f32,
}

/// Start view is applied at once: no frame of the whole world map before the zoom
pub fn on_zoom_out_world_map_from(
    from: On<ZoomOutWorldMapFrom>,
    w: Res<Wcfg>,
    window: Single<&Window>,
    state: Res<camera::State>,
    mut zoom: ResMut<WorldZoom>,
    camera: Single<(&mut Transform, &mut Projection), With<Camera2d>>,
) {
    tracing::debug!("Zoom out world map from {from:?}");
    let_some!(w = &w.0, return);
    let zoom_ = Zoom {
        center: from.center,
        units_per_pixel: from.units_per_pixel,
        elapsed: 0.,
    };
    let (mut transform, mut projection) = camera.into_inner();
    apply(
        &zoom_,
        w,
        window.size(),
        state.yaw,
        &mut transform,
        &mut projection,
        0.,
    );
    zoom.0 = Some(zoom_);
}

/// Set camera view at `progress` of the zoom
fn apply(
    zoom: &Zoom,
    w: &WorldConfig,
    window: Vec2,
    yaw: f32,
    transform: &mut Transform,
    projection: &mut Projection,
    progress: f32,
) {
    let Projection::Orthographic(ortho) = projection else {
        return;
    };
    let display = WorldMapDisplay::from_env(w, window, yaw);
    let start_center = world_map_point_to_bevy_world_point(w, zoom.center, window, yaw);
    // Window pixel = `units_per_pixel` ground pixels = this many world map pixels
    let start_scale = (zoom.units_per_pixel * display.ratio.x).clamp(1e-4, 1.);

    let (center, scale) = view_at((start_center, start_scale), display.camera, progress);
    transform.translation.x = center.x;
    transform.translation.y = center.y;
    ortho.scale = scale;
}

/// Camera (center, scale) at `progress` (0: start view, 1: whole world map) of a zoom from
/// `start` (center, scale) to `end` (center, scale 1).
///
/// Scale changes geometrically (each frame zooms by the same factor). Center moves linearly
/// with the scale, so one map point stays still on screen (the zoom has a fixed point).
fn view_at(start: (Vec2, f32), end: Vec2, progress: f32) -> (Vec2, f32) {
    let (center, scale) = start;
    let progress = ease_out(progress.clamp(0., 1.));
    let current = scale.powf(1. - progress);
    if (1. - scale).abs() < f32::EPSILON {
        return (center.lerp(end, progress), current);
    }
    let along = (current - scale) / (1. - scale);
    (center.lerp(end, along), current)
}

fn ease_out(t: f32) -> f32 {
    1. - (1. - t).powi(3)
}

/// Apply the zoom out to the world map camera. Finishes at once on click (world map clicks expect
/// the whole map).
#[allow(clippy::too_many_arguments)]
pub fn zoom_world_map(
    time: Res<Time<Real>>,
    w: Res<Wcfg>,
    window: Single<&Window>,
    buttons: Res<ButtonInput<MouseButton>>,
    state: Res<camera::State>,
    mut zoom: ResMut<WorldZoom>,
    camera: Single<(&mut Transform, &mut Projection), With<Camera2d>>,
) {
    let_some!(current = zoom.0.as_mut(), return);
    let_some!(w = &w.0, return);
    let (mut transform, mut projection) = camera.into_inner();

    current.elapsed += time.delta_secs().min(MAX_FRAME);
    let mut progress = current.elapsed / DURATION;
    if buttons.get_just_pressed().next().is_some() {
        progress = 1.;
    }
    apply(
        current,
        w,
        window.size(),
        state.yaw,
        &mut transform,
        &mut projection,
        progress,
    );

    if progress >= 1. {
        tracing::debug!("World map zoom out finished");
        zoom.0 = None;
    }
}

/// Other maps expect a not scaled camera
pub fn stop_world_map_zoom(
    mut zoom: ResMut<WorldZoom>,
    mut cameras: Query<&mut Projection, With<Camera2d>>,
) {
    zoom.0 = None;
    for mut projection in &mut cameras {
        if let Projection::Orthographic(ortho) = projection.as_mut()
            && ortho.scale != 1.
        {
            ortho.scale = 1.;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn zoom_starts_at_start_view_and_ends_at_whole_map() {
        // Given
        let start = (Vec2::new(500., -300.), 0.05);
        let end = Vec2::new(-100_000., -100_000.);

        // When
        let first = view_at(start, end, 0.);
        let last = view_at(start, end, 1.);

        // Then
        assert!(first.0.distance(start.0) < 1e-3 && (first.1 - start.1).abs() < 1e-6);
        assert!(last.0.distance(end) < 1e-2 && (last.1 - 1.).abs() < 1e-6);
    }

    #[test]
    fn zoom_scale_grows_whatever_progress() {
        let start = (Vec2::ZERO, 0.05);
        let mut previous = 0.;
        for i in 0..=20 {
            let (_, scale) = view_at(start, Vec2::ONE, i as f32 / 20.);
            assert!(scale >= previous, "{i}: {scale} < {previous}");
            previous = scale;
        }
    }

    #[test]
    fn zoom_keeps_one_map_point_still_on_screen() {
        // Given: a screen point p is at world `center + p * scale`
        let (start, end) = ((Vec2::new(10., 20.), 0.1), Vec2::new(1_000., 500.));
        // Fixed point: center_start + p * s0 == end + p * 1
        let p = (start.0 - end) / (1. - start.1);
        let fixed = start.0 + p * start.1;

        for t in [0.2, 0.5, 0.8] {
            // When
            let (center, scale) = view_at(start, end, t);

            // Then
            assert!((center + p * scale).distance(fixed) < 1e-2, "{t}");
        }
    }
}
