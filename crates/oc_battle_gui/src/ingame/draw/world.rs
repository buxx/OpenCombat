use bevy::prelude::*;
use oc_root::WorldConfig;

use crate::ingame::{camera::rotation::yaw_rotation, hud::HUD_HEIGHT};

const WORLD_MAP_OFFSET_X: f32 = -100_000.;
const WORLD_MAP_OFFSET_Y: f32 = -100_000.;
const WORLD_MAP_WINDOW_PADDING: f32 = 10.0;

/// Where the world map is drawn: the whole world, centered in the window part above the hud,
/// keeping its ratio (black bands where it doesn't cover it). Map is drawn not rotated: the camera
/// turns by the battle map orientation (`yaw`), so map is sized to fit this window part once
/// rotated.
#[derive(Debug)]
pub struct WorldMapDisplay {
    /// Bottom left of the map (bevy coordinates)
    pub start: Vec2,
    /// Map size (pixels)
    pub size: Vec2,
    /// Map center, which is the center of the window part above the hud (bevy coordinates)
    pub center: Vec2,
    /// Camera position (window center), below the map center by half the hud height on screen
    pub camera: Vec2,
    /// Space between window bottom left and map bottom left, when not rotated (pixels)
    pub margin: Vec2,
    /// Map pixels by world pixel (same on both axes)
    pub ratio: Vec2,
}

impl WorldMapDisplay {
    pub fn from_env(w: &WorldConfig, window: Vec2, yaw: f32) -> Self {
        Self::new(w.size_pixels(), window, yaw, HUD_HEIGHT)
    }

    fn new(world: Vec2, window: Vec2, yaw: f32, hud: f32) -> Self {
        let origin = Vec2::new(WORLD_MAP_OFFSET_X, WORLD_MAP_OFFSET_Y);
        let hud = hud.min(window.y);
        let above_hud = Vec2::new(window.x, window.y - hud);
        let available = (above_hud - (WORLD_MAP_WINDOW_PADDING * 2.)).max(Vec2::ONE);
        // Rotated map bounding box (for a 1 scale)
        let (sin, cos) = yaw.sin_cos();
        let (sin, cos) = (sin.abs(), cos.abs());
        let rotated = Vec2::new(world.x * cos + world.y * sin, world.x * sin + world.y * cos);
        let scale = (available / rotated).min_element();
        let size = world * scale;
        let margin = (above_hud - size) / 2.;
        let start = origin + margin;
        let center = start + (size / 2.);
        // Map center is seen above window center (half the hud height), whatever the yaw
        let camera = center + (yaw_rotation(yaw) * Vec3::new(0., -hud / 2., 0.)).truncate();

        Self {
            start,
            size,
            center,
            camera,
            margin,
            ratio: Vec2::splat(scale),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wide_world_keeps_ratio_with_bands_above_and_below() {
        // Given
        let (world, window) = (Vec2::new(4000., 1000.), Vec2::new(820., 620.));

        // When
        let display = WorldMapDisplay::new(world, window, 0., 0.);

        // Then
        assert_eq!(display.ratio, Vec2::splat(0.2));
        assert_eq!(display.size, Vec2::new(800., 200.));
        assert_eq!(display.margin, Vec2::new(10., 210.));
        let origin = Vec2::new(WORLD_MAP_OFFSET_X, WORLD_MAP_OFFSET_Y);
        assert_eq!(display.start, origin + display.margin);
        // Map center is window center (where world map camera is)
        assert_eq!(display.center, origin + window / 2.);
    }

    #[test]
    fn tall_world_keeps_ratio_with_bands_on_sides() {
        // Given
        let (world, window) = (Vec2::new(1000., 2000.), Vec2::new(1020., 420.));

        // When
        let display = WorldMapDisplay::new(world, window, 0., 0.);

        // Then
        assert_eq!(display.ratio, Vec2::splat(0.2));
        assert_eq!(display.size, Vec2::new(200., 400.));
        assert_eq!(display.margin, Vec2::new(410., 10.));
    }

    #[test]
    fn quarter_turned_wide_world_fits_window_height() {
        // Given: wide world in a wide window, turned of a quarter (east on top)
        let (world, window) = (Vec2::new(4000., 1000.), Vec2::new(820., 620.));

        // When
        let display = WorldMapDisplay::new(world, window, std::f32::consts::FRAC_PI_2, 0.);

        // Then: world width is displayed along window height
        assert!((display.ratio.x - 0.15).abs() < 1e-4, "{:?}", display.ratio);
        assert!((display.size - Vec2::new(600., 150.)).length() < 1e-2);
        let origin = Vec2::new(WORLD_MAP_OFFSET_X, WORLD_MAP_OFFSET_Y);
        assert!((display.center - (origin + window / 2.)).length() < 1e-2);
    }

    #[test]
    fn map_is_drawn_above_hud() {
        // Given
        let (world, window) = (Vec2::new(1000., 1000.), Vec2::new(1020., 820.));

        // When
        let display = WorldMapDisplay::new(world, window, 0., 200.);

        // Then: map fits the window part above the hud
        assert_eq!(display.size, Vec2::new(600., 600.));
        assert_eq!(display.margin, Vec2::new(210., 10.));
        // Map bottom is above hud top (window bottom is camera y - window half height)
        let window_bottom = display.camera.y - window.y / 2.;
        assert!(display.start.y >= window_bottom + 200., "{display:?}");
    }

    #[test]
    fn camera_is_below_map_center_on_screen_whatever_yaw() {
        let (world, window) = (Vec2::new(4000., 1000.), Vec2::new(820., 620.));
        let yaw = std::f32::consts::FRAC_PI_2;

        let display = WorldMapDisplay::new(world, window, yaw, 200.);

        // Screen up is world east (x) with this yaw
        let from_camera = display.center - display.camera;
        assert!(
            (from_camera - Vec2::new(100., 0.)).length() < 1e-3,
            "{from_camera:?}"
        );
    }
}
