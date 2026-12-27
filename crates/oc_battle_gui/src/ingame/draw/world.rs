use bevy::prelude::*;
use oc_root::WorldConfig;

const WORLD_MAP_OFFSET_X: f32 = -100_000.;
const WORLD_MAP_OFFSET_Y: f32 = -100_000.;
const WORLD_MAP_WINDOW_PADDING: f32 = 10.0;

/// Where the world map is drawn: the whole world, centered in the window, keeping its ratio
/// (black bands where it doesn't cover the window). Map is drawn not rotated: the camera turns
/// around its center by the battle map orientation (`yaw`), so map is sized to fit the window once
/// rotated.
pub struct WorldMapDisplay {
    /// Bottom left of the map (bevy coordinates)
    pub start: Vec2,
    /// Map size (pixels)
    pub size: Vec2,
    /// Map center, which is the window center (bevy coordinates)
    pub center: Vec2,
    /// Space between window bottom left and map bottom left, when not rotated (pixels)
    pub margin: Vec2,
    /// Map pixels by world pixel (same on both axes)
    pub ratio: Vec2,
}

impl WorldMapDisplay {
    pub fn from_env(w: &WorldConfig, window: Vec2, yaw: f32) -> Self {
        Self::new(w.size_pixels(), window, yaw)
    }

    fn new(world: Vec2, window: Vec2, yaw: f32) -> Self {
        let origin = Vec2::new(WORLD_MAP_OFFSET_X, WORLD_MAP_OFFSET_Y);
        let available = (window - (WORLD_MAP_WINDOW_PADDING * 2.)).max(Vec2::ONE);
        // Rotated map bounding box (for a 1 scale)
        let (sin, cos) = yaw.sin_cos();
        let (sin, cos) = (sin.abs(), cos.abs());
        let rotated = Vec2::new(world.x * cos + world.y * sin, world.x * sin + world.y * cos);
        let scale = (available / rotated).min_element();
        let size = world * scale;
        let margin = (window - size) / 2.;
        let start = origin + margin;
        let center = start + (size / 2.);

        Self {
            start,
            size,
            center,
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
        let display = WorldMapDisplay::new(world, window, 0.);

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
        let display = WorldMapDisplay::new(world, window, 0.);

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
        let display = WorldMapDisplay::new(world, window, std::f32::consts::FRAC_PI_2);

        // Then: world width is displayed along window height
        assert!((display.ratio.x - 0.15).abs() < 1e-4, "{:?}", display.ratio);
        assert!((display.size - Vec2::new(600., 150.)).length() < 1e-2);
        let origin = Vec2::new(WORLD_MAP_OFFSET_X, WORLD_MAP_OFFSET_Y);
        assert!((display.center - (origin + window / 2.)).length() < 1e-2);
    }
}
