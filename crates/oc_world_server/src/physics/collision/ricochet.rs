use std::time::Duration;

use glam::{Quat, Vec2, Vec3};
use oc_geo::tile::{TileXy, WorldTileIndex};
use oc_mod::ricochet::Ricochet;
use oc_projectile::{
    Projectile, ProjectileId,
    ricochet::{
        Bounce, BounceKind, box_normal, exit_direction, exit_speed, grazing_angle, tile_normal,
    },
};
use oc_root::{Client, WcfgInto, physics::MetersSeconds, y::V};
use oc_utils::d2::Xy;
use oc_world::wreck::Wreck;

use crate::{physics::Processor, state::ObjectId};

impl<'x, E: Client> Processor<'x, E> {
    /// Does `projectile` ricochet on `other` ?
    /// Returns the ricochet to display (no physics: the projectile is removed anyway).
    pub fn ricochet(
        &self,
        projectile: ProjectileId,
        other: ObjectId,
        lag: Duration,
    ) -> Option<Bounce> {
        let state = &self.ctx.state;
        let (w, mod_) = (&state.w, state._mod());
        let world = state.world();
        let projectile = world.projectile(&projectile)?;
        let position = Vec3::from(projectile.position());
        let origin = Vec3::from(projectile.origin());
        let direction = (position - origin).try_normalize()?;

        let (ricochet, normal) = match other {
            ObjectId::Tile(i) => {
                let ground_z = world.tile(i)?.z_pixels(w);
                let nature = mod_.nature(world.tile_nature(i)?);
                let tile: TileXy = i.into_(w);
                let tile_min = Vec2::from(tile.point(w));
                let tile_size = w.geo_pixels_per_tile() as f32;
                // Neighbor tile on `normal` side is lower than impact (or out of world)
                let open = |normal: Vec3| {
                    let Xy(x, y) = tile.0;
                    let (x, y) = (x as i64 + normal.x as i64, y as i64 + normal.y as i64);
                    let neighbor = TileXy(Xy(x.max(0) as u64, y.max(0) as u64));
                    if x < 0 || y < 0 || !neighbor.in_world(w) {
                        return true;
                    }
                    let neighbor: WorldTileIndex = neighbor.into_(w);
                    match (world.tile(neighbor), world.tile_nature(neighbor)) {
                        (Some(tile), Some(nature)) => {
                            let top = tile.physic_z_pixels(w)
                                + mod_.nature(nature).z.0 * w.geo_pixels_per_meters();
                            top < position.z
                        }
                        _ => true,
                    }
                };
                let normal = tile_normal(position, direction, tile_min, tile_size, ground_z, open);
                (nature.ricochet, normal)
            }
            ObjectId::Vehicle(i) => {
                let vehicle = world.vehicle(i);
                let type_ = mod_.vehicle(vehicle.type_);
                let rotation = vehicle.chassis_direction.quat(V::Server);
                let size = chassis_size(type_, w);
                let normal =
                    box_normal(position, direction, vehicle.position.into(), size, rotation);
                (type_.ricochet, normal)
            }
            ObjectId::Wreck(i) => match world.wreck(i) {
                Wreck::Vehicle {
                    type_,
                    position: center,
                    chassis_direction,
                } => {
                    let type_ = mod_.vehicle(*type_);
                    let rotation: Quat = chassis_direction.quat(V::Server);
                    let size = chassis_size(type_, w);
                    let normal = box_normal(position, direction, (*center).into(), size, rotation);
                    (type_.ricochet, normal)
                }
            },
            ObjectId::Individual(_) | ObjectId::Projectile(_) => return None,
        };

        let (kind, factors) = match projectile {
            Projectile::Bullet(_) => (BounceKind::Bullet, Factors::NEUTRAL),
            Projectile::Shell(_) => (
                BounceKind::Shell,
                Factors {
                    angle: w.ricochet_shell_angle_factor(),
                    chance: w.ricochet_shell_chance_factor(),
                },
            ),
        };

        bounce(
            &mut fastrand::Rng::new(),
            &ricochet,
            kind,
            factors,
            position,
            direction,
            projectile.speed(),
            normal,
            lag,
        )
    }
}

/// Projectile kind modifiers of a surface ricochet ability.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Factors {
    /// Applied to the critical angle
    angle: f32,
    /// Applied to the chance
    chance: f32,
}

impl Factors {
    const NEUTRAL: Self = Self {
        angle: 1.0,
        chance: 1.0,
    };
}

/// Roll the ricochet chance of a projectile hitting at `position` with (unit) `direction` and
/// `speed` a surface of (unit) `normal` and `ricochet` ability, modified by projectile kind
/// `factors`.
/// Returns the ricochet if any.
#[allow(clippy::too_many_arguments)]
fn bounce(
    rng: &mut fastrand::Rng,
    ricochet: &Ricochet,
    kind: BounceKind,
    factors: Factors,
    position: Vec3,
    direction: Vec3,
    speed: MetersSeconds,
    normal: Vec3,
    lag: Duration,
) -> Option<Bounce> {
    let grazing = grazing_angle(direction, normal);
    let probability = ricochet.probability(grazing, factors.angle) * factors.chance;
    tracing::trace!(name="physics-collision-ricochet", position=?position, direction=?direction, grazing=?grazing, probability=?probability, normal=?normal);
    if probability <= 0.0 || rng.f32() >= probability {
        return None;
    }

    let exit = exit_direction(rng, direction, normal, ricochet)?;
    Some(Bounce {
        kind,
        position: position.to_array().into(),
        direction: exit.to_array().into(),
        speed: exit_speed(rng, speed),
        lag,
    })
}

fn chassis_size(type_: &oc_mod::vehicle::Vehicle, w: &oc_root::WorldConfig) -> Vec3 {
    let (width, length) = type_.size;
    Vec3::new(width.pixels(w), length.pixels(w), type_.height.pixels(w))
}

#[cfg(test)]
mod tests {
    use super::*;

    const GROUND: Ricochet = Ricochet {
        critical_angle: 10.0,
        chance: 1.0,
        exit_factor: (1.0, 1.0),
    };

    fn descending(angle: f32) -> Vec3 {
        let angle = angle.to_radians();
        Vec3::new(angle.cos(), 0.0, -angle.sin())
    }

    fn bounce_(angle: f32, factors: Factors) -> Option<Bounce> {
        bounce(
            &mut fastrand::Rng::with_seed(7),
            &GROUND,
            BounceKind::Bullet,
            factors,
            Vec3::ZERO,
            descending(angle),
            MetersSeconds(800.0),
            Vec3::Z,
            Duration::ZERO,
        )
    }

    #[test]
    fn test_bounce_grazing() {
        let bounce = bounce_(3.0, Factors::NEUTRAL).unwrap();
        assert!(bounce.direction.z > 0.0);
        assert!(bounce.speed.0 > 0.0 && bounce.speed.0 < 800.0);
    }

    #[test]
    fn test_no_bounce_steep() {
        assert!(bounce_(30.0, Factors::NEUTRAL).is_none());
    }

    #[test]
    fn test_no_bounce_reduced_critical_angle() {
        // Critical angle is 4.0 with this factor (6.0 would bounce with 1.0)
        assert!(
            bounce_(
                6.0,
                Factors {
                    angle: 0.4,
                    chance: 1.0
                }
            )
            .is_none()
        );
        assert!(bounce_(4.5, Factors::NEUTRAL).is_some());
    }

    #[test]
    fn test_no_bounce_null_chance_factor() {
        assert!(
            bounce_(
                3.0,
                Factors {
                    angle: 1.0,
                    chance: 0.0
                }
            )
            .is_none()
        );
    }
}
