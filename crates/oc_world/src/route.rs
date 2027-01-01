// WARNING: AI generated module
//! Weighted route finding for individuals movements (move, move fast, sneak).
//!
//! The navmesh (see [`crate::navmesh`]) gives the shortest any-angle path, ignoring terrain. This
//! module refines it according to a [`RouteProfile`] (time, cover, order direction):
//!
//! 1. Skeleton: the navmesh path. It guarantees reachability and gives the order axis.
//! 2. Corridor: tiles at most [`RouteProfile::corridor`] tiles away from the skeleton. Long
//!    skeletons are routed by pieces of at most [`ROUTE_PIECE_TILES`] (corridor window cost grows
//!    with the square of the piece length).
//! 3. Weighted A* on corridor tiles (8-connectivity, no wall corner cutting).
//! 4. Smoothing: grid path points are removed when the straight segment is not (significantly)
//!    more expensive and keeps clear of walls.
//!
//! Cost of a step, by meter, is (see [`RouteProfile`] for weights):
//!
//! `time · t + cover · e + lateral · (d / corridor)² + backward · recoil`
//!
//! - `t`: nominal speed of the pace divided by effective speed on the tile (tile movement force and
//!   factor, same rules than individual movement)
//! - `e`: exposure, `1 - concealment` where concealment is tile opacity (plus crawling opacity
//!   bonus when crawling), smoke, and a part of the best neighbor tile opacity
//! - `d`: distance (tiles) from skeleton
//! - `recoil`: part of the step going backward compared to skeleton direction
//!
//! Computations are made in tiles units (a tile is a meter).
use glam::Vec2;
use oc_geo::tile::{TileXy, WorldTileIndex};
use oc_individual::behavior::MovePath;
use oc_mod::nature::{IndividualMovement, MovementForce};
use oc_root::{WcfgFrom, WorldConfig, geo::WorldVec2, material::MaterialKind};
use oc_utils::{
    d2::{Xy, bounding_box, segment_distance, segment_parts, segment_points},
    grid::{GridWindow, NEIGHBORS_8},
    path::{astar, string_pull},
};

use crate::{World, tile::Tile};

/// Part of the best neighbor tile opacity added to tile concealment (cover given by a hedge, a
/// wall, etc. next to the individual)
const NEIGHBOR_COVER_FACTOR: f32 = 0.5;
/// Shortcut is accepted (smoothing) if its cost is not more than this factor of the grid path cost
const SMOOTHING_TOLERANCE: f32 = 1.02;
/// Minimal distance (pixels) between a smoothed segment and walls. Must stay a bit under the
/// navmesh agent radius (2.5px) to accept segments joining tiles centers along walls.
const SMOOTHING_CLEARANCE_PX: f32 = 2.0;
/// Segments are sampled with this step (tiles) to compute their cost
const COST_SAMPLING: f32 = 0.5;
/// Under this distance (tiles), no route is computed: skeleton is used
const MIN_ROUTE_TILES: f32 = 2.0;
/// Max skeleton length (tiles) routed at once, longer skeletons are cut in equal pieces
pub const ROUTE_PIECE_TILES: f32 = 250.0;

/// Movement pace (individual behavior used for the move)
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Pace {
    Walk,
    Run,
    Crawl,
}

impl Pace {
    /// Rank of the pace (faster is greater)
    fn rank(&self) -> u8 {
        match self {
            Pace::Crawl => 0,
            Pace::Walk => 1,
            Pace::Run => 2,
        }
    }

    fn from_force(force: MovementForce) -> Option<Self> {
        match force {
            MovementForce::None => None,
            MovementForce::Sneak => Some(Pace::Crawl),
            MovementForce::Walk => Some(Pace::Walk),
            MovementForce::Run => Some(Pace::Run),
        }
    }

    /// Nominal speed (meters by second)
    fn speed(&self, w: &WorldConfig) -> f32 {
        match self {
            Pace::Walk => w.walk_nominal_speed().0,
            Pace::Run => w.run_nominal_speed().0,
            Pace::Crawl => w.crawl_nominal_speed().0,
        }
    }

    /// Effective pace and speed factor on a tile with given movement. Same rules than individual
    /// movement: tile force replaces the pace only if not faster, and its factor applies only in
    /// this case.
    pub fn on(&self, movement: &IndividualMovement) -> (Pace, f32) {
        match Pace::from_force(movement.force) {
            Some(Pace::Crawl) => (Pace::Crawl, movement.factor),
            Some(forced) if forced.rank() <= self.rank() => (forced, movement.factor),
            _ => (*self, 1.0),
        }
    }
}

/// Weights used to compute route cost. See module documentation.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct RouteProfile {
    pub pace: Pace,
    /// Weight of time spent to cross the tile
    pub time: f32,
    /// Weight of exposure on the tile
    pub cover: f32,
    /// Weight of distance from the skeleton (order direction)
    pub lateral: f32,
    /// Weight of going backward compared to skeleton direction
    pub backward: f32,
    /// Max distance (tiles) from the skeleton
    pub corridor: u32,
}

impl RouteProfile {
    /// Move fast: time first, cover almost ignored
    pub const RUN: Self = Self {
        pace: Pace::Run,
        time: 1.0,
        cover: 0.15,
        lateral: 0.3,
        backward: 2.0,
        corridor: 3,
    };

    /// Move: time first, but prefer cover when cheap
    pub const WALK: Self = Self {
        pace: Pace::Walk,
        time: 1.0,
        cover: 0.6,
        lateral: 0.2,
        backward: 2.0,
        corridor: 5,
    };

    /// Sneak: cover first, accept large detours
    pub const CRAWL: Self = Self {
        pace: Pace::Crawl,
        time: 0.4,
        cover: 2.0,
        lateral: 0.1,
        backward: 2.0,
        corridor: 10,
    };

    /// Same profile with cover weight multiplied by `factor` (when under fire, etc.)
    pub fn with_cover_factor(mut self, factor: f32) -> Self {
        self.cover *= factor;
        self
    }
}

impl World {
    /// Path from `from` to `to` according to given profile. Use the navmesh path if no better
    /// route can be found. `None` if no navmesh path exists.
    pub fn route(
        &self,
        from: WorldVec2,
        to: WorldVec2,
        profile: &RouteProfile,
    ) -> Option<MovePath> {
        self.route_by_pieces(from, to, profile, ROUTE_PIECE_TILES)
    }

    fn route_by_pieces(
        &self,
        from: WorldVec2,
        to: WorldVec2,
        profile: &RouteProfile,
        piece_tiles: f32,
    ) -> Option<MovePath> {
        let navmesh = self.navmesh.path((from.x, from.y), (to.x, to.y))?;
        let path: Vec<WorldVec2> = navmesh
            .path
            .iter()
            .map(|p| WorldVec2::new(p.x, p.y))
            .collect();

        let tile_px = self.w.geo_pixels_per_tile() as f32;
        let skeleton: Vec<Vec2> = std::iter::once(from)
            .chain(path.iter().copied())
            .map(|p| Vec2::from(p) / tile_px)
            .collect();

        let routed = skeleton_pieces(&skeleton, piece_tiles).iter().try_fold(
            vec![],
            |mut points: Vec<Vec2>, piece| {
                let piece_points = Router::new(self, profile, piece)?.route()?;
                // Piece start is previous piece end
                let skip = usize::from(!points.is_empty());
                points.extend(piece_points.into_iter().skip(skip));
                Some(points)
            },
        );
        match routed {
            Some(mut points) => {
                points.remove(0); // start position
                let mut points: Vec<WorldVec2> = points
                    .into_iter()
                    .map(|p| WorldVec2::new(p.x * tile_px, p.y * tile_px))
                    .collect();
                // Exact target (avoid float conversions approximations)
                if let Some(last) = points.last_mut() {
                    *last = to;
                }
                Some(MovePath(points))
            }
            None => {
                tracing::trace!(name = "world-route-skeleton", from = ?from, to = ?to);
                Some(MovePath(path))
            }
        }
    }

    /// Tile at given tile coordinates, `None` if out of world
    fn tile_xy(&self, x: i64, y: i64) -> Option<(WorldTileIndex, &Tile)> {
        let in_world =
            x >= 0 && y >= 0 && x < self.w.world_width() as i64 && y < self.w.world_height() as i64;
        if !in_world {
            return None;
        }
        let i = WorldTileIndex::from_(TileXy(Xy(x as u64, y as u64)), &self.w);
        self.tile(i).map(|tile| (i, tile))
    }

    fn walkable(&self, x: i64, y: i64) -> bool {
        self.tile_xy(x, y)
            .is_some_and(|(_, tile)| !tile.allow.deny(MaterialKind::Individual))
    }
}

/// `skeleton` cut in pieces of equal length, at most `max` long (each piece starts where the
/// previous one ends)
fn skeleton_pieces(skeleton: &[Vec2], max: f32) -> Vec<Vec<Vec2>> {
    let length: f32 = skeleton.windows(2).map(|s| s[0].distance(s[1])).sum();
    let count = (length / max).ceil().max(1.0);
    if count <= 1.0 {
        return vec![skeleton.to_vec()];
    }
    let piece_length = length / count;

    let mut pieces = vec![];
    let mut piece = vec![skeleton[0]];
    // Length still to walk before cutting current piece
    let mut remaining = piece_length;
    for segment in skeleton.windows(2) {
        let (mut a, b) = (segment[0], segment[1]);
        let mut segment_length = a.distance(b);
        while segment_length >= remaining && pieces.len() + 1 < count as usize {
            let cut = a + (b - a).normalize_or_zero() * remaining;
            piece.push(cut);
            pieces.push(std::mem::replace(&mut piece, vec![cut]));
            segment_length -= remaining;
            a = cut;
            remaining = piece_length;
        }
        remaining -= segment_length;
        piece.push(b);
    }
    pieces.push(piece);
    pieces
}

/// Corridor tile data
#[derive(Debug, Clone, Copy)]
struct Lane {
    /// Distance (tiles) from skeleton, infinite if out of corridor
    lateral: f32,
    /// Direction of the nearest skeleton segment
    axis: Vec2,
}

impl Lane {
    const OUT: Lane = Lane {
        lateral: f32::INFINITY,
        axis: Vec2::ZERO,
    };

    fn is_in(&self) -> bool {
        self.lateral.is_finite()
    }
}

/// Tiles at most `width` tiles away from the skeleton
struct Corridor {
    window: GridWindow,
    lanes: Vec<Lane>,
}

impl Corridor {
    /// Corridor around `skeleton` (tiles coordinates) in a world of `bounds` tiles
    fn new(skeleton: &[Vec2], width: f32, bounds: (i64, i64)) -> Option<Self> {
        let (min, max) = bounding_box(skeleton.iter().copied());
        let window = GridWindow::around(min, max, width, bounds)?;
        let mut corridor = Self {
            window,
            lanes: vec![Lane::OUT; window.len()],
        };
        for segment in skeleton.windows(2) {
            corridor.add_segment(segment[0], segment[1], width);
        }
        Some(corridor)
    }

    /// Tiles near segment `[a, b]` take it as nearest segment if no nearer one
    fn add_segment(&mut self, a: Vec2, b: Vec2, width: f32) {
        let axis = (b - a).normalize_or_zero();
        let around = GridWindow::around(a.min(b), a.max(b), width, (i64::MAX, i64::MAX));
        let Some(around) = around.and_then(|around| around.intersection(&self.window)) else {
            return;
        };

        for (x, y) in around.cells() {
            let lateral = segment_distance(center(x, y), a, b);
            let local = self.window.local(x, y).expect("in window");
            if lateral <= width && lateral < self.lanes[local].lateral {
                self.lanes[local] = Lane { lateral, axis };
            }
        }
    }

    /// Lane of the tile, `None` if out of corridor
    fn lane(&self, x: i64, y: i64) -> Option<(usize, &Lane)> {
        let local = self.window.local(x, y)?;
        let lane = &self.lanes[local];
        lane.is_in().then_some((local, lane))
    }

    fn center(&self, local: usize) -> Vec2 {
        let (x, y) = self.window.coordinates(local);
        center(x, y)
    }
}

struct Router<'a> {
    world: &'a World,
    profile: &'a RouteProfile,
    /// Skeleton points (tiles coordinates), from the start position to the target
    skeleton: &'a [Vec2],
    corridor: Corridor,
    /// Per meter cost of tiles (direction independent part), lazily computed
    costs: Vec<Option<f32>>,
}

impl<'a> Router<'a> {
    fn new(world: &'a World, profile: &'a RouteProfile, skeleton: &'a [Vec2]) -> Option<Self> {
        let (first, last) = (skeleton.first()?, skeleton.last()?);
        if first.distance(*last) < MIN_ROUTE_TILES {
            return None;
        }

        let bounds = (world.w.world_width() as i64, world.w.world_height() as i64);
        let corridor = Corridor::new(skeleton, profile.corridor as f32, bounds)?;
        Some(Self {
            world,
            profile,
            skeleton,
            costs: vec![None; corridor.window.len()],
            corridor,
        })
    }

    /// Route points (tiles coordinates), from the start position to the target
    fn route(mut self) -> Option<Vec<Vec2>> {
        let (from, to) = (*self.skeleton.first()?, *self.skeleton.last()?);
        let tiles = self.grid_path(self.local_at(from)?, self.local_at(to)?)?;

        // Tiles centers, except first and last replaced by exact positions
        let inner = tiles.len().saturating_sub(2);
        let points: Vec<Vec2> = std::iter::once(from)
            .chain(
                tiles
                    .iter()
                    .skip(1)
                    .take(inner)
                    .map(|t| self.corridor.center(*t)),
            )
            .chain(std::iter::once(to))
            .collect();

        let points = self.smooth(points);
        tracing::trace!(name = "world-route", points = ?points);
        Some(points)
    }

    /// Cheapest tiles path (local indexes) between corridor tiles
    fn grid_path(&mut self, start: usize, goal: usize) -> Option<Vec<usize>> {
        let goal_center = self.corridor.center(goal);
        let window = self.corridor.window;
        // Every step costs at least time weight by meter (tile speed factors are expected <= 1.0)
        let time = self.profile.time;
        let heuristic = move |local: usize| {
            let (x, y) = window.coordinates(local);
            time * center(x, y).distance(goal_center)
        };

        astar(
            window.len(),
            start,
            goal,
            |local, out| self.neighbors(local, out),
            heuristic,
        )
    }

    /// Walkable corridor neighbors of the tile, with step cost. No wall corner cutting.
    fn neighbors(&mut self, local: usize, out: &mut Vec<(usize, f32)>) {
        let (x, y) = self.corridor.window.coordinates(local);
        let from = center(x, y);
        for (dx, dy) in NEIGHBORS_8 {
            let (nx, ny) = (x + dx, y + dy);
            let Some((neighbor, _)) = self.corridor.lane(nx, ny) else {
                continue;
            };
            let corner_cut = dx != 0
                && dy != 0
                && !(self.world.walkable(x + dx, y) && self.world.walkable(x, y + dy));
            if corner_cut || !self.world.walkable(nx, ny) {
                continue;
            }
            if let Some(cost) = self.segment_cost(from, center(nx, ny)) {
                out.push((neighbor, cost));
            }
        }
    }

    /// Remove points while straight segment is not more expensive (see [`SMOOTHING_TOLERANCE`])
    /// and clear of walls.
    fn smooth(&mut self, points: Vec<Vec2>) -> Vec<Vec2> {
        // Cumulated cost along the grid path
        let mut cumulated = vec![0.0];
        for pair in points.windows(2) {
            let cost = self.segment_cost(pair[0], pair[1]).unwrap_or(f32::INFINITY);
            cumulated.push(cumulated[cumulated.len() - 1] + cost);
        }

        let kept = string_pull(points.len(), |a, b| {
            let grid = cumulated[b] - cumulated[a];
            self.segment_cost(points[a], points[b])
                .is_some_and(|straight| straight <= grid * SMOOTHING_TOLERANCE + f32::EPSILON)
                && self.clear(points[a], points[b])
        });
        kept.into_iter().map(|i| points[i]).collect()
    }

    /// Cost of the straight segment between two points. `None` if it leaves the corridor or
    /// crosses a wall.
    fn segment_cost(&mut self, from: Vec2, to: Vec2) -> Option<f32> {
        let direction = (to - from).normalize_or_zero();
        let (centers, step) = segment_parts(from, to, COST_SAMPLING);
        let mut cost = 0.0;
        for sample in centers {
            let local = self.local_at(sample)?;
            let recoil = (-direction.dot(self.corridor.lanes[local].axis)).max(0.0);
            cost += step * (self.tile_cost(local) + self.profile.backward * recoil);
        }
        Some(cost)
    }

    /// True if the segment keeps away (see [`SMOOTHING_CLEARANCE_PX`]) from walls and stays in the
    /// corridor
    fn clear(&self, from: Vec2, to: Vec2) -> bool {
        let r = SMOOTHING_CLEARANCE_PX / self.world.w.geo_pixels_per_tile() as f32;
        // Sampling each `r`: checked squares (half size `r`) overlap
        let offsets = [(-r, -r), (r, -r), (-r, r), (r, r), (0., 0.)].map(Vec2::from);
        segment_points(from, to, r).all(|sample| {
            offsets
                .iter()
                .all(|offset| self.local_at(sample + *offset).is_some())
        })
    }

    /// Local index of the tile (in corridor and walkable) containing given point
    fn local_at(&self, point: Vec2) -> Option<usize> {
        let (x, y) = (point.x.floor() as i64, point.y.floor() as i64);
        let (local, _) = self.corridor.lane(x, y)?;
        self.world.walkable(x, y).then_some(local)
    }

    /// Per meter cost of a tile, direction independent part (time, exposure, lateral)
    fn tile_cost(&mut self, local: usize) -> f32 {
        if let Some(cost) = self.costs[local] {
            return cost;
        }

        let (x, y) = self.corridor.window.coordinates(local);
        let (time, pace) = self.time(x, y);
        let exposure = self.exposure(x, y, pace);
        let lateral = match self.profile.corridor {
            0 => 0.0,
            corridor => self.corridor.lanes[local].lateral / corridor as f32,
        };

        let profile = self.profile;
        let cost =
            profile.time * time + profile.cover * exposure + profile.lateral * lateral.powi(2);
        self.costs[local] = Some(cost);
        cost
    }

    /// Time factor to cross the tile (nominal speed of profile pace divided by effective speed),
    /// with effective pace on the tile
    fn time(&self, x: i64, y: i64) -> (f32, Pace) {
        let w = &self.world.w;
        let pace = self.profile.pace;
        let Some((_, tile)) = self.world.tile_xy(x, y) else {
            return (f32::INFINITY, pace);
        };
        let movement = self.world.mod_.nature(tile.nature).movement.individual;
        let (effective, factor) = pace.on(&movement);
        let speed = effective.speed(w) * factor;
        match speed > 0.0 {
            true => (pace.speed(w) / speed, effective),
            false => (f32::INFINITY, effective),
        }
    }

    /// Exposure (0.0 to 1.0) on the tile when moving with given pace
    fn exposure(&self, x: i64, y: i64, pace: Pace) -> f32 {
        let neighbors = NEIGHBORS_8
            .iter()
            .map(|(dx, dy)| self.concealment(x + dx, y + dy, false))
            .fold(0.0, f32::max);
        let own = self.concealment(x, y, pace == Pace::Crawl);
        1.0 - (own + NEIGHBOR_COVER_FACTOR * neighbors).clamp(0.0, 1.0)
    }

    /// Concealment of the tile (opacity and smoke), `crawling` adds the crawling opacity bonus
    fn concealment(&self, x: i64, y: i64, crawling: bool) -> f32 {
        let Some((i, tile)) = self.world.tile_xy(x, y) else {
            return 0.0;
        };
        let nature = self.world.mod_.nature(tile.nature);
        let bonus = match crawling {
            true => nature.crawling_opacity_bonus,
            false => 0.0,
        };
        nature.opacity + bonus + self.world.smoke_at(i).0 / 100.0
    }
}

/// Center of the tile (tiles coordinates)
fn center(x: i64, y: i64) -> Vec2 {
    Vec2::new(x as f32 + 0.5, y as f32 + 0.5)
}

#[cfg(test)]
mod tests {
    use oc_mod::{Mod, nature::NatureIndex};
    use oc_root::WorldConfig;
    use rstest::rstest;

    use super::*;
    use crate::{meta::Meta, snapshot::Snapshot, tile::Tile};

    const SIZE: u64 = 40;

    fn mod_() -> Mod {
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../mods/tests1");
        Mod::load(&root, None).unwrap()
    }

    /// World of ShortGrass, with given natures at given tiles
    fn world(natures: &[(&str, &[(u64, u64)])]) -> World {
        let mod_ = mod_();
        let w = WorldConfig::new(SIZE, SIZE).with_geo_pixels_per_tile(5);
        let grass = mod_.nature_index("ShortGrass").unwrap();
        let mut tiles: Vec<Tile> = (0..w.tiles_count())
            .map(|i| {
                let allow = mod_.nature(grass).traversability.clone();
                Tile::new(WorldTileIndex(i), grass, 0, allow)
            })
            .collect();
        for (name, positions) in natures {
            let nature: NatureIndex = mod_.nature_index(name).unwrap();
            for (x, y) in *positions {
                let i = WorldTileIndex::from_(TileXy(Xy(*x, *y)), &w);
                tiles[i.0 as usize] =
                    Tile::new(i, nature, 0, mod_.nature(nature).traversability.clone());
            }
        }
        let meta = Meta::new("MyWorld".to_string(), 0, w.geo_meters_per_z().0, None);
        let snapshot = Snapshot::empty(w).with_tiles(tiles);
        World::from_snapshot(mod_, meta, &Default::default(), snapshot)
    }

    /// Center (pixels) of tile
    fn at(x: u64, y: u64) -> WorldVec2 {
        WorldVec2::new(x as f32 * 5. + 2.5, y as f32 * 5. + 2.5)
    }

    fn tiles(xs: std::ops::Range<u64>, y: u64) -> Vec<(u64, u64)> {
        xs.map(|x| (x, y)).collect()
    }

    /// All points of the path (from `from`) as tile coordinates, sampled each pixel
    fn crossed(from: WorldVec2, path: &MovePath) -> Vec<(u64, u64)> {
        let mut previous: Vec2 = from.into();
        let mut crossed = vec![];
        for point in &path.0 {
            let point: Vec2 = (*point).into();
            let steps = previous.distance(point).ceil().max(1.0) as usize;
            for k in 0..=steps {
                let p = previous.lerp(point, k as f32 / steps as f32) / 5.;
                crossed.push((p.x as u64, p.y as u64));
            }
            previous = point;
        }
        crossed
    }

    #[rstest]
    #[case(Pace::Run, MovementForce::None, 1.0, (Pace::Run, 1.0))]
    #[case(Pace::Run, MovementForce::Walk, 0.5, (Pace::Walk, 0.5))]
    #[case(Pace::Walk, MovementForce::Walk, 0.5, (Pace::Walk, 0.5))]
    #[case(Pace::Crawl, MovementForce::Walk, 0.5, (Pace::Crawl, 1.0))]
    #[case(Pace::Walk, MovementForce::Run, 0.5, (Pace::Walk, 1.0))]
    #[case(Pace::Walk, MovementForce::Sneak, 0.3, (Pace::Crawl, 0.3))]
    #[case(Pace::Crawl, MovementForce::Sneak, 0.3, (Pace::Crawl, 0.3))]
    fn test_pace_on_tile(
        #[case] pace: Pace,
        #[case] force: MovementForce,
        #[case] factor: f32,
        #[case] expected: (Pace, f32),
    ) {
        assert_eq!(pace.on(&IndividualMovement { force, factor }), expected);
    }

    #[rstest]
    #[case(RouteProfile::RUN)]
    #[case(RouteProfile::WALK)]
    #[case(RouteProfile::CRAWL)]
    fn test_open_field_is_straight(#[case] profile: RouteProfile) {
        let world = world(&[]);
        let (from, to) = (at(5, 20), at(35, 24));

        let path = world.route(from, to, &profile).unwrap();

        assert_eq!(path.0, vec![to]);
    }

    #[test]
    fn test_skeleton_pieces_have_equal_length() {
        let skeleton = [Vec2::new(0., 0.), Vec2::new(6., 0.), Vec2::new(6., 4.)];

        let pieces = skeleton_pieces(&skeleton, 4.);

        let expected = [
            vec![(0., 0.), (3.333, 0.)],
            vec![(3.333, 0.), (6., 0.), (6., 0.667)],
            vec![(6., 0.667), (6., 4.)],
        ];
        assert_eq!(pieces.len(), expected.len(), "pieces: {pieces:?}");
        for (piece, expected) in pieces.iter().zip(expected) {
            let expected: Vec<Vec2> = expected.iter().map(|(x, y)| Vec2::new(*x, *y)).collect();
            assert_eq!(piece.len(), expected.len(), "pieces: {pieces:?}");
            for (point, expected) in piece.iter().zip(expected) {
                assert!(point.distance(expected) < 0.001, "pieces: {pieces:?}");
            }
        }
    }

    #[test]
    fn test_short_skeleton_is_one_piece() {
        let skeleton = [Vec2::new(0., 0.), Vec2::new(3., 0.)];

        assert_eq!(skeleton_pieces(&skeleton, 4.), vec![skeleton.to_vec()]);
    }

    #[test]
    fn test_short_move_uses_navmesh() {
        let world = world(&[]);
        let (from, to) = (at(5, 20), at(6, 20));

        let path = world.route(from, to, &RouteProfile::CRAWL).unwrap();

        assert_eq!(path.0, vec![to]);
    }

    /// Hedge line parallel to the order, 3 tiles aside
    fn hedge_world() -> World {
        world(&[("Hedge", &tiles(5..36, 23))])
    }

    #[test]
    fn test_sneak_follows_hedge() {
        let world = hedge_world();
        let (from, to) = (at(5, 20), at(35, 20));

        let path = world.route(from, to, &RouteProfile::CRAWL).unwrap();

        let crossed = crossed(from, &path);
        let in_hedge = crossed.iter().filter(|(_, y)| *y == 23).count();
        assert!(in_hedge > crossed.len() / 2, "path: {path:?}");
        assert_eq!(path.0.last(), Some(&to));
    }

    #[test]
    fn test_move_fast_ignores_hedge() {
        let world = hedge_world();
        let (from, to) = (at(5, 20), at(35, 20));

        let path = world.route(from, to, &RouteProfile::RUN).unwrap();

        assert_eq!(path.0, vec![to]);
    }

    /// Barbed wire line across the order, with a gap at given lines
    fn barbed_world(gap: std::ops::RangeInclusive<u64>) -> World {
        let barbed: Vec<(u64, u64)> = (0..SIZE)
            .filter(|y| !gap.contains(y))
            .map(|y| (20, y))
            .collect();
        world(&[("Barbed", &barbed)])
    }

    #[test]
    fn test_move_fast_bypasses_barbed() {
        // Gap is in the corridor
        let world = barbed_world(22..=23);
        let (from, to) = (at(5, 20), at(35, 20));

        let path = world.route(from, to, &RouteProfile::RUN).unwrap();

        let crossed = crossed(from, &path);
        let barbed = crossed
            .iter()
            .filter(|(x, y)| *x == 20 && !(22..=23).contains(y))
            .count();
        assert_eq!(barbed, 0, "path: {path:?}");
        assert_eq!(path.0.last(), Some(&to));
    }

    #[test]
    fn test_sneak_crosses_barbed() {
        // Barbed movement force (walk) doesn't slow crawling individuals
        let world = barbed_world(22..=23);
        let (from, to) = (at(5, 20), at(35, 20));

        let path = world.route(from, to, &RouteProfile::CRAWL).unwrap();

        assert_eq!(path.0, vec![to]);
    }

    #[test]
    fn test_move_fast_ignores_gap_out_of_corridor() {
        // Gap is 4 tiles aside, out of the move fast corridor: barbed is crossed
        let world = barbed_world(24..=25);
        let (from, to) = (at(5, 20), at(35, 20));

        let path = world.route(from, to, &RouteProfile::RUN).unwrap();

        assert_eq!(path.0, vec![to]);
    }

    #[rstest]
    #[case(RouteProfile::RUN, ROUTE_PIECE_TILES)]
    #[case(RouteProfile::WALK, ROUTE_PIECE_TILES)]
    #[case(RouteProfile::CRAWL, ROUTE_PIECE_TILES)]
    // Routed by pieces
    #[case(RouteProfile::RUN, 8.)]
    #[case(RouteProfile::WALK, 8.)]
    #[case(RouteProfile::CRAWL, 8.)]
    fn test_route_never_crosses_walls(#[case] profile: RouteProfile, #[case] piece_tiles: f32) {
        // Rock block in the middle, hedge along it
        let mut rocks = vec![];
        for y in 14..27 {
            rocks.extend(tiles(18..22, y));
        }
        let world = world(&[("BigRock", &rocks), ("Hedge", &tiles(10..30, 27))]);
        let (from, to) = (at(5, 20), at(35, 20));

        let path = world
            .route_by_pieces(from, to, &profile, piece_tiles)
            .unwrap();

        let crossed = crossed(from, &path);
        assert!(!crossed.iter().any(|t| rocks.contains(t)), "path: {path:?}");
        assert_eq!(path.0.last(), Some(&to));
    }
}
