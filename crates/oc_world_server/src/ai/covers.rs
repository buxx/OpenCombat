//! Cover positions of squads during fight.
use std::{sync::Arc, time::Duration};

use glam::Vec2;
use oc_ai::{
    Lazy, Perception, combat,
    perception::{Candidate, CandidateKind, LazyCovers},
    ratio::Cover,
};
use oc_geo::tile::WorldTileIndex;
use oc_individual::{BodyGesture, Individual, IndividualIndex, squad::SquadIndex};
use oc_lov::Modifier;
use oc_root::{
    geo::{WorldVec2, WorldVec3},
    physics::Meters,
};
use oc_utils::d2::Angle;
use oc_vehicle::VehicleIndex;
use oc_world::World;

use super::{is_walkable, tile_center};
use crate::{
    cache::KeyedCache,
    index::Indexes,
    visibility::{path_objects, visibility},
};

/// Distance (meters) between two open cover positions searched around a squad in contact
const COVER_STEP: Meters = Meters(2.0);
/// Distance (meters) from a position, toward enemy, where tiles protect it
const COVER_PROTECT_DISTANCE: Meters = Meters(3.0);
/// Minimal protection of a cover position (see [`protection`])
const COVER_MIN: Cover = Cover(0.25);

/// AI ticks during which squads covers are reused (when their leader and threat stay on the same
/// tiles, see [`CoversKey`])
const COVERS_CACHE_TICKS: u64 = 3;

/// Squads cover positions (see [`CoversKey`])
pub type CoversCache = KeyedCache<SquadIndex, CoversKey, Vec<Candidate>>;

pub fn cache() -> CoversCache {
    KeyedCache::new(Duration::MAX)
}

/// Squad covers depend on squad leader and threat tiles, and on the enemy it must be able to fire on.
/// They are recomputed at least each [`COVERS_CACHE_TICKS`] AI ticks (tick bucket), to take into
/// account world changes (like smoke or visibility).
pub type CoversKey = (
    WorldTileIndex,
    Option<WorldTileIndex>,
    Option<IndividualIndex>,
    u64,
);

/// Cover positions (computed when asked, see [`LazyCovers`]) of squads in contact with enemy
/// (protecting from nearest seen enemy and from which it can be fired), under fire (protecting
/// from the threat, see [`Perception::threat`]) or near a known enemy (protecting from it, see
/// [`Perception::known_threat`]). See [`squad_covers`].
pub fn lazy<'w>(
    world: &'w World,
    indexes: &'w Indexes,
    perception: &Perception,
    walls: Arc<Vec<WorldVec2>>,
    cache: Arc<CoversCache>,
    tick: u64,
) -> LazyCovers<'w> {
    let threats = threats(perception);
    let squads: Vec<SquadIndex> = threats.iter().map(|(squad, _, _)| *squad).collect();
    let pixels_per_meter = perception.pixels_per_meter;

    Lazy::new(squads, move |squad| {
        let Some((_, threat, enemy)) = threats.iter().find(|(s, _, _)| *s == squad) else {
            return vec![];
        };
        let leader_tile = world.individual(world.squad(squad).leader()).tile;
        let threat_tile = WorldTileIndex::try_from_pixels(*threat, &world.w);
        let key = (leader_tile, threat_tile, *enemy, tick / COVERS_CACHE_TICKS);
        cache.get_or_insert_with(squad, key, || {
            let enemy = enemy.map(|i| world.individual(i));
            squad_covers(
                world,
                indexes,
                pixels_per_meter,
                squad,
                *threat,
                enemy,
                &walls,
            )
        })
    })
}

/// Squads which need covers, with what they must be protected from: nearest seen enemy (and
/// this enemy, to fire on it), else (when under fire) the threat, else nearest known enemy
fn threats(perception: &Perception) -> Vec<(SquadIndex, WorldVec2, Option<IndividualIndex>)> {
    perception
        .squads
        .iter()
        .filter_map(|squad| {
            let seen = perception
                .enemies
                .iter()
                .filter(|e| e.seen_by.contains(&squad.index));
            let (threat, enemy) = match perception.nearest(squad.position, seen, |e| e.position) {
                Some(enemy) => (enemy.position, Some(enemy.index)),
                None if squad.under_fire => (perception.threat(squad.position)?, None),
                None => (
                    perception.known_threat(squad.position, combat::THREAT_DISTANCE)?,
                    None,
                ),
            };
            Some((squad.index, threat, enemy))
        })
        .collect()
}

#[cfg(test)]
thread_local! {
    static SQUAD_COVERS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// Count of squad covers computations on this thread
#[cfg(test)]
pub fn computations() -> usize {
    SQUAD_COVERS.with(|c| c.get())
}

/// Positions around squad (interior walls and a grid each [`COVER_STEP`] meters) protected from
/// `threat` (see [`protection`]) and, if given, from which `enemy` is visible (squad can fire)
fn squad_covers(
    world: &World,
    indexes: &Indexes,
    pixels_per_meter: f32,
    squad: SquadIndex,
    threat: WorldVec2,
    enemy: Option<&Individual>,
    walls: &[WorldVec2],
) -> Vec<Candidate> {
    #[cfg(test)]
    SQUAD_COVERS.with(|c| c.set(c.get() + 1));
    let radius = combat::COVER_SEARCH_DISTANCE;
    let leader = world.individual(world.squad(squad).leader());
    let center = leader.position.to_vec2();
    let near = |p: &WorldVec2| Meters(center.distance(*p) / pixels_per_meter) <= radius;

    let interiors = walls
        .iter()
        .filter(|p| near(p))
        .map(|p| (*p, CandidateKind::Interior));
    // Grid points are snapped to their tile center (moved by half a tile diagonal at most), then
    // filtered by distance (`near`)
    let half_tile_diagonal = world.w.geo_pixels_per_tile() as f32 * std::f32::consts::SQRT_2 / 2.;
    let opens = grid(
        center,
        radius.pixels(&world.w),
        COVER_STEP.pixels(&world.w),
        half_tile_diagonal,
    )
    .into_iter()
    .filter_map(|p| tile_center(world, p))
    .filter(|p| near(p) && is_walkable(world, *p))
    .map(|p| (p, CandidateKind::Open));

    interiors
        .chain(opens)
        .filter_map(|(position, kind)| {
            let cover = protection(world, position, threat);
            (cover >= COVER_MIN).then_some((position, kind, cover))
        })
        .filter(|(position, _, _)| {
            enemy.is_none_or(|enemy| {
                let from = WorldVec3::new(position.x, position.y, leader.position.z);
                let vehicle = enemy.embarked.map(|(vehicle, _)| vehicle);
                can_fire(world, indexes, from, enemy.aim_point(&world.w), vehicle)
            })
        })
        .map(|(position, kind, cover)| Candidate {
            position,
            kind,
            angle: Angle::zero(),
            cover,
        })
        .collect()
}

/// Positions each `step` (pixels) in the square of `radius` (pixels) around `center`, except the
/// ones farther than `radius + margin` from it (out of the circle)
fn grid(center: WorldVec2, radius: f32, step: f32, margin: f32) -> Vec<WorldVec2> {
    let count = (radius / step).floor() as i32;
    let max = radius + margin;
    (-count..=count)
        .flat_map(|dy| (-count..=count).map(move |dx| (dx, dy)))
        .filter(|(dx, dy)| ((dx * dx + dy * dy) as f32) * step * step <= max * max)
        .map(|(dx, dy)| WorldVec2::new(center.x + dx as f32 * step, center.y + dy as f32 * step))
        .collect()
}

/// Protection of `position` against fire from `enemy`: sum of protections of tiles from
/// `position` toward `enemy`, until [`COVER_PROTECT_DISTANCE`]. A tile protects as
/// much as it intercepts projectiles or is opaque (fully if it denies projectiles).
pub fn protection(world: &World, position: WorldVec2, enemy: WorldVec2) -> Cover {
    let w = &world.w;
    let tile = w.geo_pixels_per_tile() as f32;
    let toward = (Vec2::from(enemy) - Vec2::from(position)).normalize_or_zero();
    let steps = (COVER_PROTECT_DISTANCE.pixels(w) / tile).ceil() as i32;

    let protection: f32 = (0..=steps)
        .map(|i| Vec2::from(position) + toward * i as f32 * tile)
        .filter_map(|p| {
            WorldTileIndex::try_from_pixels(WorldVec2::new(p.x, p.y), w).and_then(|i| world.tile(i))
        })
        .map(|t| {
            let nature = world.mod_.nature(t.nature);
            match nature.traversability.projectile {
                false => 1.0,
                true => nature
                    .intercept
                    .projectile
                    .probability()
                    .max(nature.opacity),
            }
        })
        .sum();
    Cover(protection.min(1.0))
}

/// True if an individual lying at `from` (ground position) sees `to` (an individual in `vehicle`
/// when embarked)
pub fn can_fire(
    world: &World,
    indexes: &Indexes,
    from: WorldVec3,
    to: WorldVec3,
    vehicle: Option<VehicleIndex>,
) -> bool {
    let w = &world.w;
    // Enemy own vehicle doesn't block the view
    let ignore = [vehicle];
    let at = path_objects(world, indexes, &ignore);
    let weapon_z = BodyGesture::Crawling(Default::default())
        .weapon_z()
        .pixels(w);
    visibility(w, at, from.add_z(weapon_z), to, Modifier::LikeStanding).visible
}

#[cfg(test)]
mod tests {
    use super::*;

    fn p(x: f32, y: f32) -> WorldVec2 {
        WorldVec2::new(x, y)
    }

    #[test]
    fn grid_is_a_circle() {
        let center = p(50., 50.);
        let points = grid(center, 10., 5., 0.);

        assert!(points.iter().all(|p| p.distance(center) <= 10.));
        // Center, 2 by axis direction, 4 diagonal neighbours
        assert_eq!(points.len(), 13);
    }

    /// Grid points are snapped to their tile center afterward: points just outside the circle
    /// (within `margin`) are kept, their tile center may be inside it
    #[test]
    fn grid_circle_keeps_margin() {
        let center = p(50., 50.);
        let points = grid(center, 10., 5., 2.);

        // At 11.18 pixels from center
        assert!(points.contains(&p(60., 55.)));
        assert!(points.iter().all(|p| p.distance(center) <= 12.));
    }
}
