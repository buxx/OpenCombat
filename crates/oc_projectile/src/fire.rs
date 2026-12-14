//! Fire geometry: where a fire is aimed, from the shooter perceived target and the fire spread.
//! Shared by infantry and vehicles fire (server) and the accuracy debug display (GUI).
use glam::{Vec2, Vec3};
use oc_root::{
    WorldConfig,
    geo::{Direction3, WorldVec2, WorldVec3},
    inaccuracy::Inaccuracy,
    opacity::FireOpacity,
};
use oc_utils::random::in_disc;

/// Directions of `n` projectiles (a burst) fired from `from` to `target`: the shooter aims at a
/// perceived target (the same for all of them, see [`perceived_target`]) depending on fire
/// `opacity`, the round `k` (0 for the first one) is raised by `k * climb` (muzzle climb, see
/// [`climbed_target`]), then each projectile is deviated by `spread` (see
/// [`aim_with_inaccuracy`]), or the debug forced spread when set. `ground_z` gives ground
/// altitude (pixels) at a point.
#[allow(clippy::too_many_arguments)]
pub fn fire_directions(
    w: &WorldConfig,
    from: WorldVec3,
    target: WorldVec3,
    opacity: FireOpacity,
    spread: Inaccuracy,
    climb: Inaccuracy,
    n: usize,
    ground_z: impl Fn(WorldVec2) -> f32,
) -> Vec<Direction3> {
    let from = Vec3::from(from);
    let perceived = perceived_target(
        from,
        Vec3::from(target),
        ground_z(target.to_vec2()),
        opacity.aim_error(w).pixels(w),
        w.inaccuracy_lateral_factor(),
    );
    let perceived_ground_z = ground_z(WorldVec2::new(perceived.x, perceived.y));
    let spread = w.debug_inaccuracy_spread().unwrap_or(spread);

    (0..n)
        .map(|k| {
            let aim = aim_with_inaccuracy(
                from,
                climbed_target(from, perceived, climb, k),
                perceived_ground_z,
                spread,
                w.inaccuracy_depth_factor(),
                w.inaccuracy_lateral_factor(),
            );
            Direction3::new(aim - from)
        })
        .collect()
}

/// `target` raised by the muzzle climb of the round `k` of a burst (0 for the first one, which
/// is not raised): the line of fire from `from` is turned up by `k * climb` degrees.
pub fn climbed_target(from: Vec3, target: Vec3, climb: Inaccuracy, k: usize) -> Vec3 {
    if climb.0 <= 0.0 || k == 0 {
        return target;
    }

    let distance = from.distance(target);
    let angle = (climb.0 * k as f32).min(89.0).to_radians();
    target.with_z(target.z + distance * angle.tan())
}

/// Point aimed by a fire from `from` to `target` with an inaccuracy of `spread`: the
/// projectile direction is from `from` to this point (and continues beyond it).
///
/// Instead of deviating the fire direction by an angle (which, with a grazing line of fire, makes
/// any downward deviation hit the ground well before the target), the deviation is chosen around
/// the target:
///  - a point is uniformly chosen in the disc of radius `distance * tan(spread)`, centered on
///    `target` and perpendicular to the line of fire, its width multiplied by `lateral_factor`
///    (an ellipse when not 1.0);
///  - if this point is above `ground_z` (ground altitude at target), it is the aimed point (the
///    projectile passes near the target and lands behind it, or flies away);
///  - otherwise, the projectile is aimed at the ground around the target: same lateral deviation,
///    and a depth (along the line of fire) uniformly chosen in `±radius * depth_factor`. Ground
///    impacts are then distributed around the target, before and behind it.
///
/// See [`deviated_aim`] for the deterministic version.
pub fn aim_with_inaccuracy(
    from: Vec3,
    target: Vec3,
    ground_z: f32,
    spread: Inaccuracy,
    depth_factor: f32,
    lateral_factor: f32,
) -> Vec3 {
    if spread.0 <= 0.0 {
        return target;
    }

    deviated_aim(
        from,
        target,
        ground_z,
        spread,
        depth_factor,
        lateral_factor,
        (fastrand::f32(), fastrand::f32(), fastrand::f32()),
    )
}

/// Deterministic part of [`aim_with_inaccuracy`]: `uvw` (each in `[0, 1)`) choose the deviation
/// (`u` the distance from target in the disc, 0 = target itself, `v` the orientation in the disc,
/// `w` the depth when aiming the ground, 0.5 = at target distance). Uniform values give uniform
/// sampling over the disc (and depth).
pub fn deviated_aim(
    from: Vec3,
    target: Vec3,
    ground_z: f32,
    spread: Inaccuracy,
    depth_factor: f32,
    lateral_factor: f32,
    (u, v, w): (f32, f32, f32),
) -> Vec3 {
    let line = target - from;
    let distance = line.length();
    if spread.0 <= 0.0 || distance <= f32::EPSILON {
        return target;
    }

    let (horizontal, lateral, up) = basis(line / distance);
    let radius = distance * spread.0.to_radians().tan();
    let (dx, dz) = in_disc(radius, u, v);
    let dx = dx * lateral_factor.max(0.0);

    let point = target + lateral * dx + up * dz;
    if point.z >= ground_z {
        return point;
    }

    let depth = radius * depth_factor.max(0.0) * (2.0 * w.clamp(0.0, 1.0) - 1.0);
    let xy =
        Vec2::new(target.x, target.y) + Vec2::new(lateral.x, lateral.y) * dx + horizontal * depth;
    xy.extend(ground_z)
}

/// Target perceived by a shooter from `from` who doesn't see its `target` well (see
/// [`WorldConfig::opacity_aim_error`]): a point uniformly
/// chosen in the disc of `radius` centered on `target`, perpendicular to the line of fire (lateral
/// and vertical error, width multiplied by `lateral_factor`), never under `ground_z` (ground
/// altitude at target).
///
/// This is an aim error, independent of the fire spread: it must be chosen once per aim (a whole
/// burst is fired at the same perceived target), then fire spread is applied around it (see
/// [`aim_with_inaccuracy`]).
///
/// See [`deviated_perceived_target`] for the deterministic version.
pub fn perceived_target(
    from: Vec3,
    target: Vec3,
    ground_z: f32,
    radius: f32,
    lateral_factor: f32,
) -> Vec3 {
    if radius <= 0.0 {
        return target;
    }

    deviated_perceived_target(
        from,
        target,
        ground_z,
        radius,
        lateral_factor,
        (fastrand::f32(), fastrand::f32()),
    )
}

/// Deterministic part of [`perceived_target`]: `uv` (each in `[0, 1)`) choose the point in the
/// disc (`u` the distance from target, 0 = target itself, `v` the orientation in the disc).
pub fn deviated_perceived_target(
    from: Vec3,
    target: Vec3,
    ground_z: f32,
    radius: f32,
    lateral_factor: f32,
    (u, v): (f32, f32),
) -> Vec3 {
    let line = target - from;
    let distance = line.length();
    if radius <= 0.0 || distance <= f32::EPSILON {
        return target;
    }

    let (_, lateral, up) = basis(line / distance);
    let (dx, dz) = in_disc(radius, u, v);
    let dx = dx * lateral_factor.max(0.0);
    let point = target + lateral * dx + up * dz;
    point.with_z(point.z.max(ground_z))
}

/// Basis of a line of fire going to `forward` (normalized): its horizontal direction, its lateral
/// (horizontal, perpendicular) direction and its up direction (perpendicular to both others)
fn basis(forward: Vec3) -> (Vec2, Vec3, Vec3) {
    let horizontal = Vec2::new(forward.x, forward.y).normalize_or(Vec2::X);
    let lateral = Vec3::new(-horizontal.y, horizontal.x, 0.0);
    let up = forward.cross(lateral).normalize_or(Vec3::Z);
    (horizontal, lateral, up)
}

#[cfg(test)]
mod tests {
    use super::*;

    const FROM: Vec3 = Vec3::new(0.0, 0.0, 1.5);

    #[test]
    fn no_spread_is_target() {
        let target = Vec3::new(100.0, 0.0, 1.0);
        assert_eq!(
            deviated_aim(
                FROM,
                target,
                0.0,
                Inaccuracy(0.0),
                2.0,
                1.0,
                (0.7, 0.2, 0.1)
            ),
            target
        );
        assert_eq!(
            deviated_aim(
                FROM,
                target,
                0.0,
                Inaccuracy(5.0),
                2.0,
                1.0,
                (0.0, 0.2, 0.1)
            ),
            target
        );
    }

    #[test]
    fn deviation_inside_disc() {
        let target = Vec3::new(100.0, 0.0, 50.0);
        let radius = FROM.distance(target) * 5.0_f32.to_radians().tan();
        for (u, v) in [(1.0, 0.0), (1.0, 0.25), (0.5, 0.6), (0.99, 0.9)] {
            let point = deviated_aim(FROM, target, 0.0, Inaccuracy(5.0), 2.0, 1.0, (u, v, 0.5));
            assert!(point.distance(target) <= radius + 1e-3);
            // In the plane perpendicular to the line of fire
            assert!((point - target).dot(target - FROM).abs() < 1e-2);
        }
    }

    #[test]
    fn below_ground_aims_ground_around_target() {
        // Grazing fire: the lower half of the disc is under the ground
        let target = Vec3::new(100.0, 0.0, 0.0);
        let radius = FROM.distance(target) * 5.0_f32.to_radians().tan();
        let below = |w| deviated_aim(FROM, target, 0.0, Inaccuracy(5.0), 2.0, 1.0, (1.0, 0.75, w));

        let short = below(0.0);
        assert_eq!(short.z, 0.0);
        assert!((short.x - (target.x - radius * 2.0)).abs() < 1e-2);
        let long = below(1.0);
        assert!((long.x - (target.x + radius * 2.0)).abs() < 1e-2);
        let centered = below(0.5);
        assert!(centered.distance(target) < 1e-2);
    }

    #[test]
    fn perceived_target_without_error_is_target() {
        let target = Vec3::new(100.0, 0.0, 1.0);
        assert_eq!(
            deviated_perceived_target(FROM, target, 0.0, 0.0, 1.0, (0.7, 0.2)),
            target
        );
    }

    #[test]
    fn perceived_target_inside_disc() {
        let target = Vec3::new(100.0, 0.0, 50.0);
        for (u, v) in [(1.0, 0.0), (1.0, 0.25), (0.5, 0.6), (0.99, 0.9)] {
            let point = deviated_perceived_target(FROM, target, 0.0, 3.0, 1.0, (u, v));
            assert!(point.distance(target) <= 3.0 + 1e-3);
            assert!((point - target).dot(target - FROM).abs() < 1e-2);
        }
    }

    #[test]
    fn perceived_target_not_under_ground() {
        let target = Vec3::new(100.0, 0.0, 0.5);
        let point = deviated_perceived_target(FROM, target, 0.0, 3.0, 1.0, (1.0, 0.75));
        assert_eq!(point.z, 0.0);
    }

    #[test]
    fn lateral_factor_changes_width_only() {
        let target = Vec3::new(100.0, 0.0, 50.0);
        let radius = FROM.distance(target) * 5.0_f32.to_radians().tan();
        // Full right (v = 0) and full up (v = 0.25) deviations
        let right = deviated_aim(
            FROM,
            target,
            0.0,
            Inaccuracy(5.0),
            2.0,
            2.0,
            (1.0, 0.0, 0.5),
        );
        let up = deviated_aim(
            FROM,
            target,
            0.0,
            Inaccuracy(5.0),
            2.0,
            2.0,
            (1.0, 0.25, 0.5),
        );
        assert!((right.distance(target) - 2.0 * radius).abs() < 1e-2);
        assert!((up.distance(target) - radius).abs() < 1e-2);

        let right = deviated_perceived_target(FROM, target, 0.0, 3.0, 2.0, (1.0, 0.0));
        let up = deviated_perceived_target(FROM, target, 0.0, 3.0, 2.0, (1.0, 0.25));
        assert!((right.distance(target) - 6.0).abs() < 1e-2);
        assert!((up.distance(target) - 3.0).abs() < 1e-2);
    }

    const CLEAR: FireOpacity = FireOpacity {
        opacity: oc_root::opacity::CumulatedOpacity(0.0),
        opaque: oc_root::physics::Meters(0.0),
    };

    fn dir(direction: Direction3) -> Vec3 {
        Vec3::from(WorldVec3::from(direction))
    }

    fn flat_ground(_: WorldVec2) -> f32 {
        0.0
    }

    #[test]
    fn fire_directions_without_spread_nor_aim_error_go_to_target() {
        let w = WorldConfig::new(100, 100);
        let from = WorldVec3::new(0.0, 0.0, 1.5);
        let target = WorldVec3::new(100.0, 0.0, 1.5);

        let directions = fire_directions(
            &w,
            from,
            target,
            CLEAR,
            Inaccuracy(0.0),
            Inaccuracy(0.0),
            3,
            flat_ground,
        );

        assert_eq!(directions.len(), 3);
        for direction in directions {
            assert!(dir(direction).distance(Vec3::X) < 1e-6);
        }
    }

    #[test]
    fn fire_directions_spread_deviates_inside_cone() {
        let w = WorldConfig::new(100, 100);
        let from = WorldVec3::new(0.0, 0.0, 50.0);
        let target = WorldVec3::new(100.0, 0.0, 50.0);

        let directions = fire_directions(
            &w,
            from,
            target,
            CLEAR,
            Inaccuracy(5.0),
            Inaccuracy(0.0),
            50,
            flat_ground,
        );

        assert!(directions.iter().any(|d| dir(*d).distance(Vec3::X) > 1e-4));
        for direction in directions {
            let angle = dir(direction).angle_between(Vec3::X).to_degrees();
            // Lateral factor may widen the cone
            assert!(angle <= 5.0 * w.inaccuracy_lateral_factor().max(1.0) + 1e-3);
        }
    }
    #[test]
    fn burst_rounds_climb() {
        let w = WorldConfig::new(100, 100);
        let from = WorldVec3::new(0.0, 0.0, 1.5);
        let target = WorldVec3::new(100.0, 0.0, 1.5);

        let directions = fire_directions(
            &w,
            from,
            target,
            CLEAR,
            Inaccuracy(0.0),
            Inaccuracy(1.0),
            3,
            flat_ground,
        );

        // First round goes to target, next ones are raised by 1 degree each
        for (k, direction) in directions.into_iter().enumerate() {
            let direction = dir(direction);
            let elevation = direction.z.asin().to_degrees();
            assert!((elevation - k as f32).abs() < 1e-3, "{k}: {elevation}");
            assert!(direction.y.abs() < 1e-6);
        }
    }

    #[test]
    fn climbed_target_without_climb_or_first_round_is_target() {
        let target = Vec3::new(100.0, 0.0, 1.0);
        assert_eq!(climbed_target(FROM, target, Inaccuracy(0.0), 3), target);
        assert_eq!(climbed_target(FROM, target, Inaccuracy(1.0), 0), target);
    }
}
