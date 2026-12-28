use std::time::Duration;

use glam::{Quat, Vec2, Vec3};
use oc_mod::ricochet::Ricochet;
use oc_root::{geo::WorldVec3, physics::MetersSeconds};

/// Random deviation (degrees) of the exit direction around the surface normal
const EXIT_CONE: f32 = 12.0;
/// Exit angle (degrees) bounds: never stick to the surface, never go back too steep
const EXIT_ANGLE_MIN: f32 = 1.0;
const EXIT_ANGLE_MAX: f32 = 45.0;
/// Box height fraction above which an impact is on the box top
const BOX_TOP: f32 = 0.75;
/// Retained speed (fraction of the impact speed) range after ricochet
const RETAINED_SPEED: (f32, f32) = (0.3, 0.7);
/// Chance that the ricochet is slowed down further
const SLOWDOWN_CHANCE: f32 = 0.3;
/// Retained speed (fraction) range of that further slow down
const SLOWDOWN: (f32, f32) = (0.1, 0.5);

#[oc_derive::archivable]
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum BounceKind {
    Bullet,
    Shell,
}

/// A projectile ricochet to display
#[oc_derive::archivable]
#[derive(Debug, Clone, PartialEq)]
pub struct Bounce {
    pub kind: BounceKind,
    /// Impact position
    pub position: WorldVec3,
    /// Exit direction (unit vector)
    pub direction: WorldVec3,
    /// Exit speed
    pub speed: MetersSeconds,
    /// Delay before display (impact occurred during the physics tick)
    pub lag: Duration,
}

/// Grazing angle (degrees) between `direction` and the surface of `normal`.
pub fn grazing_angle(direction: Vec3, normal: Vec3) -> f32 {
    (-direction.dot(normal))
        .clamp(-1.0, 1.0)
        .asin()
        .to_degrees()
}

pub fn exit_direction(
    rng: &mut fastrand::Rng,
    direction: Vec3,
    normal: Vec3,
    ricochet: &Ricochet,
) -> Option<Vec3> {
    let grazing = grazing_angle(direction, normal);
    if grazing <= 0.0 {
        return None;
    }

    // Direction along the surface. Perpendicular impact: no tangent, pick any one
    let tangent = (direction - direction.dot(normal) * normal)
        .try_normalize()
        .unwrap_or_else(|| normal.any_orthonormal_vector());
    let deviation = Quat::from_axis_angle(normal, between(rng, -EXIT_CONE, EXIT_CONE).to_radians());
    let tangent = deviation * tangent;

    let (min, max) = ricochet.exit_factor;
    let exit = (grazing * between(rng, min, max)).clamp(EXIT_ANGLE_MIN, EXIT_ANGLE_MAX);
    let exit = exit.to_radians();

    Some((tangent * exit.cos() + normal * exit.sin()).normalize())
}

/// Random exit speed of a ricochet of a projectile hitting at `speed`: it loses part of its
/// speed, sometimes much more (see `SLOWDOWN_CHANCE`).
pub fn exit_speed(rng: &mut fastrand::Rng, speed: MetersSeconds) -> MetersSeconds {
    let mut retained = between(rng, RETAINED_SPEED.0, RETAINED_SPEED.1);
    if rng.f32() < SLOWDOWN_CHANCE {
        retained *= between(rng, SLOWDOWN.0, SLOWDOWN.1);
    }
    MetersSeconds(speed.0 * retained)
}

pub fn tile_normal(
    position: Vec3,
    direction: Vec3,
    tile_min: Vec2,
    tile_size: f32,
    ground_z: f32,
    open: impl Fn(Vec3) -> bool,
) -> Vec3 {
    if (position.z - ground_z).abs() <= 1.0 {
        return Vec3::Z;
    }

    let x = (direction.x != 0.0).then(|| Vec3::new(-direction.x.signum(), 0.0, 0.0));
    let y = (direction.y != 0.0).then(|| Vec3::new(0.0, -direction.y.signum(), 0.0));

    match (x.filter(|n| open(*n)), y.filter(|n| open(*n))) {
        (Some(x), None) => x,
        (None, Some(y)) => y,
        _ => entry_side(position, direction, tile_min, tile_min + tile_size)
            .unwrap_or_else(|| horizontal_facing(direction)),
    }
}

/// Normal (unit, horizontal) of the side of the `min`..`max` rectangle by which the line of
/// `direction` through `position` enters it (slab method: last crossed side plane).
fn entry_side(position: Vec3, direction: Vec3, min: Vec2, max: Vec2) -> Option<Vec3> {
    let near =
        |p: f32, d: f32, min: f32, max: f32| (d != 0.0).then(|| ((min - p) / d).min((max - p) / d));
    match (
        near(position.x, direction.x, min.x, max.x),
        near(position.y, direction.y, min.y, max.y),
    ) {
        (Some(x), Some(y)) if x >= y => Some(Vec3::new(-direction.x.signum(), 0.0, 0.0)),
        (Some(_), Some(_)) | (None, Some(_)) => Some(Vec3::new(0.0, -direction.y.signum(), 0.0)),
        (Some(_), None) => Some(Vec3::new(-direction.x.signum(), 0.0, 0.0)),
        (None, None) => None,
    }
}

/// Normal (unit) of the box face hit at `position` by a projectile moving with `direction`.
pub fn box_normal(
    position: Vec3,
    direction: Vec3,
    center: Vec3,
    size: Vec3,
    rotation: Quat,
) -> Vec3 {
    let local = rotation.inverse() * (position - center);
    match local.z >= size.z * BOX_TOP {
        true => rotation * Vec3::Z,
        false => rotation * horizontal_facing(rotation.inverse() * direction),
    }
}

/// Horizontal axis normal facing `direction` (the side its main horizontal component hits)
fn horizontal_facing(direction: Vec3) -> Vec3 {
    match direction.x.abs() >= direction.y.abs() {
        true => Vec3::new(-direction.x.signum(), 0.0, 0.0),
        false => Vec3::new(0.0, -direction.y.signum(), 0.0),
    }
}

fn between(rng: &mut fastrand::Rng, min: f32, max: f32) -> f32 {
    min + (max - min) * rng.f32()
}

#[cfg(test)]
mod tests {
    use super::*;

    const TILE: f32 = 5.0;

    fn ricochet(exit_factor: (f32, f32)) -> Ricochet {
        Ricochet {
            critical_angle: 30.0,
            chance: 1.0,
            exit_factor,
        }
    }

    /// Unit direction going toward +x and descending with `angle` degrees
    fn descending(angle: f32) -> Vec3 {
        let angle = angle.to_radians();
        Vec3::new(angle.cos(), 0.0, -angle.sin())
    }

    #[test]
    fn test_grazing_angle() {
        assert!((grazing_angle(descending(10.0), Vec3::Z) - 10.0).abs() < 1e-3);
        assert!((grazing_angle(-Vec3::Z, Vec3::Z) - 90.0).abs() < 1e-3);
        assert!(grazing_angle(Vec3::X, Vec3::Z).abs() < 1e-3);
        assert!(grazing_angle(Vec3::Z, Vec3::Z) < 0.0);
    }

    #[test]
    fn test_exit_direction_mirrors_on_ground() {
        let mut rng = fastrand::Rng::with_seed(42);
        let exit =
            exit_direction(&mut rng, descending(10.0), Vec3::Z, &ricochet((1.0, 1.0))).unwrap();

        // Goes up with the same angle, keeps going forward (deviation is limited)
        assert!((exit.length() - 1.0).abs() < 1e-4);
        assert!(
            (grazing_angle(-exit, Vec3::Z) - 10.0).abs() < 1e-2,
            "{exit:?}"
        );
        assert!(exit.x > (EXIT_CONE + 1.0).to_radians().cos() * 10f32.to_radians().cos());
    }

    #[test]
    fn test_exit_direction_factor() {
        let mut rng = fastrand::Rng::with_seed(1);
        let exit =
            exit_direction(&mut rng, descending(10.0), Vec3::Z, &ricochet((0.5, 0.5))).unwrap();
        assert!((grazing_angle(-exit, Vec3::Z) - 5.0).abs() < 1e-2);

        let exit =
            exit_direction(&mut rng, descending(10.0), Vec3::Z, &ricochet((2.0, 2.0))).unwrap();
        assert!((grazing_angle(-exit, Vec3::Z) - 20.0).abs() < 1e-2);
    }

    #[test]
    fn test_exit_direction_bounded() {
        let mut rng = fastrand::Rng::with_seed(1);
        let exit =
            exit_direction(&mut rng, descending(30.0), Vec3::Z, &ricochet((3.0, 3.0))).unwrap();
        assert!((grazing_angle(-exit, Vec3::Z) - EXIT_ANGLE_MAX).abs() < 1e-2);
    }

    #[test]
    fn test_exit_direction_moving_away() {
        let mut rng = fastrand::Rng::with_seed(1);
        let exit = exit_direction(&mut rng, Vec3::Z, Vec3::Z, &ricochet((1.0, 1.0)));
        assert!(exit.is_none());
    }

    #[test]
    fn test_exit_speed_bounds() {
        let mut rng = fastrand::Rng::with_seed(3);
        let speeds: Vec<f32> = (0..1000)
            .map(|_| exit_speed(&mut rng, MetersSeconds(100.0)).0)
            .collect();
        let min = RETAINED_SPEED.0 * SLOWDOWN.0 * 100.0;
        let max = RETAINED_SPEED.1 * 100.0;
        assert!(speeds.iter().all(|s| (min..=max).contains(s)));
        // Some are slowed down below the regular retained speed range
        assert!(speeds.iter().any(|s| *s < RETAINED_SPEED.0 * 100.0));
        assert!(speeds.iter().any(|s| *s >= RETAINED_SPEED.0 * 100.0));
    }

    #[test]
    fn test_exit_speed_proportional() {
        let speed = |speed| exit_speed(&mut fastrand::Rng::with_seed(5), MetersSeconds(speed)).0;
        assert!((speed(800.0) - 2.0 * speed(400.0)).abs() < 1e-3);
        assert_eq!(speed(0.0), 0.0);
    }

    #[test]
    fn test_exit_direction_perpendicular() {
        let mut rng = fastrand::Rng::with_seed(1);
        let exit = exit_direction(&mut rng, -Vec3::Z, Vec3::Z, &ricochet((1.0, 1.0))).unwrap();
        assert!(exit.z > 0.0);
    }

    /// Tile (1, 1) of 5 pixels tiles
    const TILE_MIN: Vec2 = Vec2::new(5.0, 5.0);

    /// All neighbors lower than impact
    fn tile_normal_(position: Vec3, direction: Vec3, ground_z: f32) -> Vec3 {
        tile_normal(position, direction, TILE_MIN, TILE, ground_z, |_| true)
    }

    #[test]
    fn test_tile_normal_ground() {
        // Descending, reaching the tile ground
        let normal = tile_normal_(Vec3::new(7.0, 7.0, 0.0), descending(10.0), 0.0);
        assert_eq!(normal, Vec3::Z);
    }

    #[test]
    fn test_tile_normal_side() {
        assert_eq!(
            tile_normal_(Vec3::new(5.2, 7.0, 3.0), Vec3::X, 0.0),
            -Vec3::X
        );
        assert_eq!(
            tile_normal_(Vec3::new(7.0, 5.2, 3.0), Vec3::Y, 0.0),
            -Vec3::Y
        );
        assert_eq!(
            tile_normal_(Vec3::new(9.8, 7.0, 3.0), -Vec3::X, 0.0),
            Vec3::X
        );
        // Mostly southward, entered by the north side
        let direction = Vec3::new(0.3, -1.0, 0.0).normalize();
        assert_eq!(
            tile_normal_(Vec3::new(8.3, 9.0, 3.0), direction, 0.0),
            Vec3::Y
        );
    }

    #[test]
    fn test_tile_normal_grazing_side() {
        // Mostly eastward (4°), entered by the north side (y = 5.0), not the west one
        let direction = Vec3::new(4f32.to_radians().cos(), 4f32.to_radians().sin(), 0.0);
        assert_eq!(
            tile_normal_(Vec3::new(8.0, 5.1, 3.0), direction, 0.0),
            -Vec3::Y
        );
        // Same, detected before entering the tile
        assert_eq!(
            tile_normal_(Vec3::new(6.0, 4.9, 3.0), direction, 0.0),
            -Vec3::Y
        );
    }

    #[test]
    fn test_tile_normal_covered_side() {
        // Pixel snapped on the tile corner: geometry says west side, but the west neighbor is a
        // wall too (not an exposed face)
        let direction = Vec3::new(4f32.to_radians().cos(), 4f32.to_radians().sin(), 0.0);
        let west_covered = |n: Vec3| n != -Vec3::X;
        let normal = tile_normal(
            Vec3::new(5.0, 5.0, 3.0),
            direction,
            TILE_MIN,
            TILE,
            0.0,
            west_covered,
        );
        assert_eq!(normal, -Vec3::Y);
        // Without the neighbor wall
        assert_eq!(
            tile_normal_(Vec3::new(5.0, 5.0, 3.0), direction, 0.0),
            -Vec3::X
        );
    }

    #[test]
    fn test_tile_normal_higher_ground_side() {
        // Under the higher tile ground: its side
        let normal = tile_normal_(Vec3::new(5.4, 7.0, 3.0), descending(10.0), 5.0);
        assert_eq!(normal, -Vec3::X);
    }

    #[test]
    fn test_box_normal_faces() {
        let size = Vec3::new(2.0, 4.0, 2.0);
        let (center, rotation) = (Vec3::ZERO, Quat::IDENTITY);

        assert_eq!(
            box_normal(Vec3::new(-1.0, 0.5, 1.0), Vec3::X, center, size, rotation),
            -Vec3::X
        );
        assert_eq!(
            box_normal(Vec3::new(0.2, 2.0, 1.0), -Vec3::Y, center, size, rotation),
            Vec3::Y
        );
        assert_eq!(
            box_normal(
                Vec3::new(0.2, 0.5, 2.0),
                descending(10.0),
                center,
                size,
                rotation
            ),
            Vec3::Z
        );
    }

    #[test]
    fn test_box_normal_rotated() {
        let size = Vec3::new(2.0, 4.0, 2.0);
        // Quarter turn: box length is now along x
        let rotation = Quat::from_rotation_z(std::f32::consts::FRAC_PI_2);
        let direction = Vec3::new(-1.0, 0.2, 0.0).normalize();
        let normal = box_normal(
            Vec3::new(2.0, 0.2, 1.0),
            direction,
            Vec3::ZERO,
            size,
            rotation,
        );
        assert!(normal.abs_diff_eq(Vec3::X, 1e-5), "{normal:?}");
    }
}
