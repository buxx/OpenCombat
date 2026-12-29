use bevy::prelude::*;
use oc_root::WorldConfig;

use crate::ingame::{
    camera::{self, rotation::yaw_rotation},
    draw::world::WorldMapDisplay,
};

#[derive(Debug, Event)]
pub struct SaveCurrentWindowCenterAsBattleCenter;

pub fn on_save_current_window_center_as_battle_center(
    _: On<SaveCurrentWindowCenterAsBattleCenter>,
    camera: Single<&mut Transform, With<Camera2d>>,
    mut state: ResMut<camera::State>,
) {
    let point = camera.translation;
    tracing::debug!("Save {point:?} as battle center");
    state.previously = Some(point.into());
}

/// World point (pixels) under a window point, on the world map.
pub fn window_point_to_world_map_point(
    w: &WorldConfig,
    point: Vec2,
    window: Vec2,
    yaw: f32,
) -> Vec2 {
    let display = WorldMapDisplay::from_env(w, window, yaw);
    // From window center, bevy way (y to top)
    let point = Vec2::new(point.x - window.x / 2., window.y / 2. - point.y);
    let point = (yaw_rotation(yaw) * point.extend(0.)).truncate();
    let point = display.camera + point - display.start;
    let ratio = point / display.size;
    ratio * w.size_pixels()
}

pub fn world_map_point_to_bevy_world_point(
    w: &WorldConfig,
    point: Vec2,
    window: Vec2,
    yaw: f32,
) -> Vec2 {
    let display = WorldMapDisplay::from_env(w, window, yaw);
    let ratio = point / w.size_pixels();
    let point = ratio * display.size;
    Vec2::new(point.x + display.start.x, point.y + display.start.y)
}

/// Inverse of `world_map_point_to_bevy_world_point`
pub fn bevy_world_point_to_world_map_point(
    w: &WorldConfig,
    point: Vec2,
    window: Vec2,
    yaw: f32,
) -> Vec2 {
    let display = WorldMapDisplay::from_env(w, window, yaw);
    let ratio = (point - display.start) / display.size;
    ratio * w.size_pixels()
}

#[cfg(test)]
mod tests {
    use std::f32::consts::FRAC_PI_2;

    use super::*;
    use crate::ingame::hud::HUD_HEIGHT;

    fn world() -> WorldConfig {
        // Not square: rotation matters
        WorldConfig::new(200, 100)
    }

    #[test]
    fn window_center_above_hud_is_world_center_whatever_yaw() {
        let w = world();
        let window = Vec2::new(1200., 800.);
        let above_hud_center = Vec2::new(window.x / 2., (window.y - HUD_HEIGHT) / 2.);
        for yaw in [0., 0.6, FRAC_PI_2, 3.] {
            let point = window_point_to_world_map_point(&w, above_hud_center, window, yaw);
            assert!(
                (point - w.size_pixels() / 2.).length() < 0.1,
                "{yaw}: {point:?}"
            );
        }
    }

    #[test]
    fn east_on_top_puts_world_east_at_window_top() {
        // Given
        let w = world();
        let window = Vec2::new(1200., 800.);

        // When: a window point above the center of the window part above the hud
        let point = Vec2::new(600., (window.y - HUD_HEIGHT) / 2. - 100.);
        let point = window_point_to_world_map_point(&w, point, window, FRAC_PI_2);

        // Then: is east of the world center (same y)
        let center = w.size_pixels() / 2.;
        assert!(point.x > center.x, "{point:?}");
        assert!((point.y - center.y).abs() < 0.1, "{point:?}");
    }

    #[test]
    fn bevy_to_world_map_point_is_inverse_of_world_map_to_bevy() {
        let w = world();
        let window = Vec2::new(1200., 800.);
        let point = Vec2::new(4321., 1234.);
        for yaw in [0., 0.6, FRAC_PI_2] {
            let bevy = world_map_point_to_bevy_world_point(&w, point, window, yaw);
            let back = bevy_world_point_to_world_map_point(&w, bevy, window, yaw);
            assert!((back - point).length() < 0.1, "{yaw}: {back:?}");
        }
    }

    #[test]
    fn window_to_world_then_to_bevy_is_the_point_seen_by_camera() {
        // Given
        let w = world();
        let window = Vec2::new(1200., 800.);
        let yaw = 0.6;
        let display = WorldMapDisplay::from_env(&w, window, yaw);
        let cursor = Vec2::new(900., 150.);

        // When
        let point = window_point_to_world_map_point(&w, cursor, window, yaw);
        let point = world_map_point_to_bevy_world_point(&w, point, window, yaw);

        // Then: same as camera (turned by yaw) projection
        let from_center = Vec2::new(cursor.x - window.x / 2., window.y / 2. - cursor.y);
        let expected = display.camera + (yaw_rotation(yaw) * from_center.extend(0.)).truncate();
        assert!(
            (point - expected).length() < 0.1,
            "{point:?} != {expected:?}"
        );
    }
}
