//! Positions where squads can be deployed.
use glam::Vec2;
use oc_ai::{
    perception::{Candidate, CandidateKind, centroid},
    ratio::Cover,
};
use oc_deployment::deployment::{formation, place::PlacementPolicy};
use oc_geo::tile::WorldTileIndex;
use oc_individual::squad::SquadIndex;
use oc_root::{
    geo::WorldVec2, material::MaterialKind, physics::Meters, side::Side, uuids::SquadUuid,
};
use oc_utils::{
    d2::{Angle, bounding_box},
    polygon::Polygon,
};
use oc_world::World;

use super::tile_center;

/// Distance (meters) between two open deployment candidates
const OPEN_CANDIDATES_STEP: Meters = Meters(10.0);
/// Minimal cover of an open deployment candidate
const OPEN_CANDIDATES_MIN_COVER: Cover = Cover(0.3);
/// Radius (meters) around a position used to compute its cover
const COVER_RADIUS: Meters = Meters(3.0);
/// Minimal opacity of a wall tile
const WALL_MIN_OPACITY: f32 = 0.9;
/// Radius (tiles) around the middle of an interior edge where its wall tile is searched
const WALL_SEARCH_RADIUS: i32 = 3;

/// Squads of `side` with uuid in `placed`
pub fn placed_squads(world: &World, side: Side, placed: &[SquadUuid]) -> Vec<SquadIndex> {
    world
        .squads()
        .iter()
        .enumerate()
        .filter(|(i, s)| {
            s.side == side && world.uuids.squad(*i).is_some_and(|u| placed.contains(u))
        })
        .map(|(i, _)| SquadIndex(i as u64))
        .collect()
}

/// Interior wall positions (all walls, enemy can come from anywhere during fight)
pub fn wall_positions(world: &World) -> Vec<WorldVec2> {
    interior_positions(world, None)
        .into_iter()
        .map(|(position, _, _)| position)
        .collect()
}

/// Positions in `side` spawn zones where its biggest squad can be placed: interior walls facing
/// the enemy, map places and high opacity positions.
pub fn candidates(world: &World, side: Side) -> Vec<Candidate> {
    let zones = world.spawn_zones(side);
    let inside = |p: WorldVec2| zones.iter().any(|z| z.contains(p));
    let count = biggest_squad_size(world, side);

    let candidates: Vec<Candidate> = candidate_positions(world, side)
        .into_iter()
        .filter(|(position, _, _)| inside(*position))
        .map(|(position, kind, angle)| Candidate {
            position,
            kind,
            angle,
            cover: cover(world, position),
        })
        .filter(|c| c.kind != CandidateKind::Open || c.cover >= OPEN_CANDIDATES_MIN_COVER)
        .filter(|c| squad_fits(world, side, c.position, c.angle, count))
        .collect();

    tracing::debug!(name="ai-deployment-candidates", side=?side, count=candidates.len());
    candidates
}

/// All possible deployment positions (not yet filtered), with their formation angle: interior
/// walls, map places and a grid over `side` spawn zones
fn candidate_positions(world: &World, side: Side) -> Vec<(WorldVec2, CandidateKind, Angle)> {
    let front = enemy_front(world, side);
    let facing = |(position, kind): (WorldVec2, CandidateKind)| {
        (position, kind, facing_angle(position, front))
    };

    let mut positions = interior_positions(world, front);
    positions.extend(place_positions(world).into_iter().map(facing));
    positions.extend(open_positions(world, side).into_iter().map(facing));
    positions
}

/// Mean position of spawn zones of `side` enemy
fn enemy_front(world: &World, side: Side) -> Option<WorldVec2> {
    let centers: Vec<WorldVec2> = world
        .spawn_zones(side.opposite())
        .iter()
        .filter_map(|zone| centroid(zone.points()))
        .collect();
    centroid(&centers)
}

/// Angle of a line formation at `position` facing `front` (horizontal if no front)
fn facing_angle(position: WorldVec2, front: Option<WorldVec2>) -> Angle {
    let Some(front) = front else {
        return Angle::zero();
    };
    Angle::from_points(&Vec2::from(front), &Vec2::from(position))
}

/// Positions on interior walls facing `front` (all walls if no front). Individuals inside an
/// interior only see outside from its walls: formation follows the wall.
fn interior_positions(
    world: &World,
    front: Option<WorldVec2>,
) -> Vec<(WorldVec2, CandidateKind, Angle)> {
    world
        .interiors
        .iter()
        .flat_map(|interior| facing_walls(world, interior.points(), front))
        .collect()
}

/// For each edge of polygon facing `front`: a wall tile near the edge middle and the edge angle
fn facing_walls(
    world: &World,
    points: &[WorldVec2],
    front: Option<WorldVec2>,
) -> Vec<(WorldVec2, CandidateKind, Angle)> {
    let Some(center) = centroid(points) else {
        return vec![];
    };

    edges(points)
        .filter(|(a, b)| front.is_none_or(|front| faces(center, *a, *b, front)))
        .filter_map(|(a, b)| {
            let middle = WorldVec2::new((a.x + b.x) / 2.0, (a.y + b.y) / 2.0);
            let position = wall_tile_near(world, middle)?;
            Some((position, CandidateKind::Interior, edge_angle(a, b)))
        })
        .collect()
}

/// Edges (start, end) of polygon
fn edges(points: &[WorldVec2]) -> impl Iterator<Item = (WorldVec2, WorldVec2)> + '_ {
    (0..points.len()).map(|i| (points[i], points[(i + 1) % points.len()]))
}

/// True if outside of edge (`a`, `b`), of a polygon centered on `center`, faces `front`
fn faces(center: WorldVec2, a: WorldVec2, b: WorldVec2, front: WorldVec2) -> bool {
    let (center, a, b, front) = (
        Vec2::from(center),
        Vec2::from(a),
        Vec2::from(b),
        Vec2::from(front),
    );
    let middle = (a + b) / 2.0;
    let mut outside = (b - a).perp();
    if outside.dot(middle - center) < 0.0 {
        outside = -outside;
    }
    outside.dot(front - middle) > 0.0
}

/// Angle of the line from `a` to `b`
fn edge_angle(a: WorldVec2, b: WorldVec2) -> Angle {
    Angle((b.y - a.y).atan2(b.x - a.x))
}

/// Center of the wall tile nearest to `position`, within [`WALL_SEARCH_RADIUS`] tiles
fn wall_tile_near(world: &World, position: WorldVec2) -> Option<WorldVec2> {
    let tile = world.w.geo_pixels_per_tile() as f32;
    let radius = WALL_SEARCH_RADIUS;

    (-radius..=radius)
        .flat_map(|dy| (-radius..=radius).map(move |dx| (dx, dy)))
        .map(|(dx, dy)| {
            WorldVec2::new(position.x + dx as f32 * tile, position.y + dy as f32 * tile)
        })
        .filter_map(|p| tile_center(world, p))
        .filter(|p| is_wall(world, *p))
        .min_by(|a, b| a.distance(position).total_cmp(&b.distance(position)))
}

/// True if tile at `position` is a wall: opaque and individuals can stand on it
fn is_wall(world: &World, position: WorldVec2) -> bool {
    WorldTileIndex::try_from_pixels(position, &world.w)
        .and_then(|i| world.tile(i))
        .is_some_and(|tile| {
            !tile.allow.deny(MaterialKind::Individual)
                && world.mod_.nature(tile.nature).opacity >= WALL_MIN_OPACITY
        })
}

/// Map places
fn place_positions(world: &World) -> Vec<(WorldVec2, CandidateKind)> {
    world
        .places
        .iter()
        .map(|place| (WorldVec2::new(place.x, place.y), CandidateKind::Place))
        .collect()
}

/// Grid (each [`OPEN_CANDIDATES_STEP`] meters) over bounds of `side` spawn zones
fn open_positions(world: &World, side: Side) -> Vec<(WorldVec2, CandidateKind)> {
    let step = OPEN_CANDIDATES_STEP.pixels(&world.w);
    let mut positions = vec![];

    for zone in world.spawn_zones(side) {
        let (min, max) = bounding_box(zone.points().iter().map(|p| Vec2::from(*p)));
        let mut y = min.y + step / 2.0;
        while y < max.y {
            let mut x = min.x + step / 2.0;
            while x < max.x {
                positions.push((WorldVec2::new(x, y), CandidateKind::Open));
                x += step;
            }
            y += step;
        }
    }

    positions
}

/// Members count of the biggest squad of `side`
fn biggest_squad_size(world: &World, side: Side) -> usize {
    world
        .squads()
        .iter()
        .filter(|s| s.side == side)
        .map(|s| s.members.len())
        .max()
        .unwrap_or(1)
}

/// True if all members of a squad of `count` individuals, led from `position` in a line along
/// `angle`, are placed inside `side` spawn zones
fn squad_fits(world: &World, side: Side, position: WorldVec2, angle: Angle, count: usize) -> bool {
    let zones = world.spawn_zones(side);
    formation::members_positions(
        &world.w,
        &world.mod_,
        &world.tiles,
        zones,
        position,
        angle,
        count,
        &PlacementPolicy::Squad,
    )
    .into_iter()
    .all(|p| zones.iter().any(|z| z.contains(p)))
}

/// Mean cover of tiles around position. Tile cover is its opacity, hiding opacity
/// bonus and hiding save (see [`oc_mod::nature::Nature::hiding_cover`]), bounded to 1.0.
fn cover(world: &World, position: WorldVec2) -> Cover {
    let w = &world.w;
    let tile = w.geo_pixels_per_tile() as f32;
    let radius = (COVER_RADIUS.pixels(w) / tile).ceil() as i32;

    let opacities: Vec<f32> = (-radius..=radius)
        .flat_map(|dy| (-radius..=radius).map(move |dx| (dx, dy)))
        .map(|(dx, dy)| {
            WorldVec2::new(position.x + dx as f32 * tile, position.y + dy as f32 * tile)
        })
        .filter_map(|p| WorldTileIndex::try_from_pixels(p, w).and_then(|i| world.tile(i)))
        .map(|t| world.mod_.nature(t.nature).hiding_cover().min(1.0))
        .collect();

    if opacities.is_empty() {
        return Cover::ZERO;
    }
    Cover(opacities.iter().sum::<f32>() / opacities.len() as f32)
}

#[cfg(test)]
mod tests {
    use std::f32::consts::{FRAC_PI_2, PI};

    use super::*;

    fn p(x: f32, y: f32) -> WorldVec2 {
        WorldVec2::new(x, y)
    }

    /// Square of 10 pixels, clockwise (in server coordinates, y going down)
    fn square() -> Vec<WorldVec2> {
        vec![p(0., 0.), p(10., 0.), p(10., 10.), p(0., 10.)]
    }

    #[test]
    fn edges_close_polygon() {
        let edges: Vec<_> = edges(&square()).collect();
        assert_eq!(edges.len(), 4);
        assert_eq!(edges[3], (p(0., 10.), p(0., 0.)));
    }

    #[test]
    fn only_edges_facing_front() {
        let center = p(5., 5.);
        let facing: Vec<_> = edges(&square())
            .filter(|(a, b)| faces(center, *a, *b, p(5., -100.)))
            .collect();
        // Enemy at north (negative y): only top edge faces it
        assert_eq!(facing, vec![(p(0., 0.), p(10., 0.))]);

        // Enemy at north east: top and right edges face it
        let facing = edges(&square())
            .filter(|(a, b)| faces(center, *a, *b, p(100., -100.)))
            .count();
        assert_eq!(facing, 2);
    }

    #[test]
    fn formation_follows_edge() {
        assert_eq!(edge_angle(p(0., 0.), p(10., 0.)), Angle(0.));
        assert_eq!(edge_angle(p(10., 0.), p(10., 10.)), Angle(FRAC_PI_2));
        assert_eq!(edge_angle(p(0., 10.), p(0., 0.)), Angle(-FRAC_PI_2));
        assert_eq!(edge_angle(p(10., 10.), p(0., 10.)), Angle(PI));
    }

    #[test]
    fn formation_faces_front() {
        // Enemy at north: horizontal line
        let angle = facing_angle(p(0., 0.), Some(p(0., -100.)));
        assert!(angle.0.abs() < f32::EPSILON);
        // Enemy at east: vertical line
        let angle = facing_angle(p(0., 0.), Some(p(100., 0.)));
        assert!((angle.0 - FRAC_PI_2).abs() < f32::EPSILON);
        assert_eq!(facing_angle(p(0., 0.), None), Angle::zero());
    }
}
