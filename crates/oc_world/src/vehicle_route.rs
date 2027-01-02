use std::collections::VecDeque;

use crate::{World, utils::oriented_rectangle_tiles};
use glam::Vec2;
use oc_geo::tile::{TileXy, WorldTileIndex};
use oc_individual::behavior::MovePath;
use oc_root::{WcfgFrom, geo::WorldVec2, material::MaterialKind};
use oc_utils::{
    d2::{Direction, Xy, segment_points},
    grid::{GridWindow, NEIGHBORS_8},
    path::{astar, string_pull},
};

/// Added to the chassis half width (tiles) to compute the minimal distance between the vehicle
/// center and blocking tiles
const CLEARANCE_MARGIN: f32 = 0.5;
/// Search window is the move bounding box extended by this distance (tiles) at least
const WINDOW_MIN_MARGIN: f32 = 30.0;
/// Search window is the move bounding box extended by this factor of the move length
const WINDOW_MARGIN_FACTOR: f32 = 0.5;
/// Chassis footprint is tested along segments with this step (tiles)
const FOOTPRINT_SAMPLING: f32 = 0.5;
/// Heuristic weight: among the many equal cost tiles of open ground, expand first the nearest
/// to the target (path at most 0.1% longer than the shortest)
const HEURISTIC_TIE_BREAK: f32 = 1.001;
/// Tiles explored from the target to find it is in a closed pocket (like a walled yard)
const POCKET_LIMIT: usize = 10_000;

impl World {
    /// Path for a vehicle of chassis `size` (width, length in pixels) from `from` to `to`,
    /// bypassing tiles denying vehicles. `None` if there is no such path.
    pub fn vehicle_route(
        &self,
        from: WorldVec2,
        to: WorldVec2,
        size: (f32, f32),
    ) -> Option<MovePath> {
        let tile_px = self.w.geo_pixels_per_tile() as f32;
        let (from_, to_) = (Vec2::from(from) / tile_px, Vec2::from(to) / tile_px);
        let size = (size.0 / tile_px, size.1 / tile_px);

        let mut route = None;
        for (i, window) in self.search_windows(from_, to_).into_iter().enumerate() {
            // Move window failed: before searching a bigger one, also look for a pocket closed by
            // passages too narrow for the chassis (not done first: costs more than most routes)
            let mut router =
                VehicleRouter::new(self, window, size, from_, to_).with_chassis_pocket_check(i > 0);
            route = router.route();
            // Target in a pocket closed by obstacles (not by the window bounds): a bigger window
            // would not find a route either
            if route.is_some() || router.closed_pocket {
                break;
            }
        }
        let Some(route) = route else {
            tracing::trace!(name = "world-vehicle-route-none", from = ?from, to = ?to);
            return None;
        };

        let points = world_points(&route, tile_px, to);
        tracing::trace!(name = "world-vehicle-route", from = ?from, to = ?to, points = ?points);
        Some(MovePath(points))
    }

    /// Windows to search a route in, from the smallest: around the move, then the whole world
    fn search_windows(&self, from: Vec2, to: Vec2) -> Vec<GridWindow> {
        let bounds = (self.w.world_width() as i64, self.w.world_height() as i64);
        let world_max = Vec2::new(bounds.0 as f32, bounds.1 as f32);
        let margin = WINDOW_MIN_MARGIN.max(from.distance(to) * WINDOW_MARGIN_FACTOR);

        let mut windows: Vec<GridWindow> = [
            GridWindow::around(from.min(to), from.max(to), margin, bounds),
            GridWindow::around(Vec2::ZERO, world_max, 0.0, bounds),
        ]
        .into_iter()
        .flatten()
        .collect();
        // Move window may already cover the whole world
        windows.dedup();
        windows
    }

    /// True if tile at given tile coordinates denies vehicles (out of world tiles do)
    fn vehicle_blocked(&self, x: i64, y: i64) -> bool {
        let in_world =
            x >= 0 && y >= 0 && x < self.w.world_width() as i64 && y < self.w.world_height() as i64;
        if !in_world {
            return true;
        }
        let i = WorldTileIndex::from_(TileXy(Xy(x as u64, y as u64)), &self.w);
        self.tile_denies_vehicle(i)
    }

    /// True if the tile denies vehicles (unknown tiles do)
    fn tile_denies_vehicle(&self, i: WorldTileIndex) -> bool {
        self.tile(i)
            .is_none_or(|tile| tile.allow.deny(MaterialKind::Vehicle))
    }
}

/// Route points (tiles coordinates) to world points, without the start position. Last point is
/// the exact `to` (avoid float conversions approximations).
fn world_points(route: &[Vec2], tile_px: f32, to: WorldVec2) -> Vec<WorldVec2> {
    let mut points: Vec<WorldVec2> = route
        .iter()
        .skip(1)
        .map(|p| WorldVec2::new(p.x * tile_px, p.y * tile_px))
        .collect();
    if let Some(last) = points.last_mut() {
        *last = to;
    }
    points
}

/// Steps exploring a pocket (see [`VehicleRouter::in_pocket`])
#[derive(Debug, Clone, Copy)]
enum Flood {
    /// Tiles not denying vehicles, ignoring the chassis: cheap, and they include the tiles the
    /// vehicle can reach (a closed pocket of them is closed for the vehicle too)
    Loose,
    /// Vehicle steps (chassis clearance and footprint)
    Chassis,
}

struct VehicleRouter<'a> {
    world: &'a World,
    window: GridWindow,
    /// Chassis (width, length) in tiles
    size: (f32, f32),
    from: Vec2,
    to: Vec2,
    /// Minimal distance (tiles) between vehicle center and blocking tiles
    clearance: f32,
    /// Distance (tiles) from blocking tiles beyond which the chassis, whatever its orientation,
    /// can't cover any of them
    reach: f32,
    /// Distance (tiles) from window tiles centers to the nearest blocking tile, capped to
    /// `reach`, lazily computed
    obstacle: Vec<Option<f32>>,
    /// Reachable neighbors of window tiles (bit `i` set if the step toward `NEIGHBORS_8[i]` is
    /// reachable), lazily computed: the chassis pocket check and the A* explore the same tiles
    steps: Vec<Option<u8>>,
    /// Target found in a pocket closed by obstacles only (not by the window bounds, see
    /// [`Self::in_pocket`])
    closed_pocket: bool,
    /// Also look for a pocket with the chassis steps (see [`Flood::Chassis`])
    chassis_pocket_check: bool,
}

impl<'a> VehicleRouter<'a> {
    fn new(world: &'a World, window: GridWindow, size: (f32, f32), from: Vec2, to: Vec2) -> Self {
        Self {
            world,
            window,
            size,
            from,
            to,
            clearance: size.0 / 2. + CLEARANCE_MARGIN,
            reach: Vec2::new(size.0, size.1).length() / 2. + 1.0,
            obstacle: vec![None; window.len()],
            steps: vec![None; window.len()],
            closed_pocket: false,
            chassis_pocket_check: false,
        }
    }

    fn with_chassis_pocket_check(mut self, check: bool) -> Self {
        self.chassis_pocket_check = check;
        self
    }

    /// Route points (tiles coordinates), from the start position to the target
    fn route(&mut self) -> Option<Vec<Vec2>> {
        let tiles = self.tiles_path()?;
        let points = self.waypoints(&tiles);
        let kept = string_pull(points.len(), |a, b| {
            self.footprint_clear(points[a], points[b])
        });
        Some(kept.into_iter().map(|i| points[i]).collect())
    }

    /// Window tiles (local indexes) from the start tile to the goal tile
    fn tiles_path(&mut self) -> Option<Vec<usize>> {
        let start = self.local_at(self.from)?;
        let goal = self.local_at(self.to)?;
        // Target tile itself can't be reached
        if !self.passable(goal) {
            return None;
        }
        // Target in a closed pocket: known without exploring all the window from the start (an
        // unreachable target costs the whole window exploration otherwise, long on big maps).
        // Pockets closed by obstacles are cheaply found ignoring the chassis, pockets closed by
        // passages too narrow for the chassis need its steps.
        if self.in_pocket(goal, start, Flood::Loose, POCKET_LIMIT)
            || (self.chassis_pocket_check
                && self.in_pocket(goal, start, Flood::Chassis, POCKET_LIMIT))
        {
            return None;
        }

        let window = self.window;
        let goal_center = self.center(goal);
        // Octile distance: exact cost on open ground with 8 neighbors steps (euclidean distance
        // underestimates it, making the search expand many more tiles)
        let heuristic = move |local: usize| {
            let (x, y) = window.coordinates(local);
            let delta = (center(x, y) - goal_center).abs();
            let octile =
                delta.max_element() + (std::f32::consts::SQRT_2 - 1.) * delta.min_element();
            octile * HEURISTIC_TIE_BREAK
        };
        astar(
            window.len(),
            start,
            goal,
            |local, out| self.neighbors(local, out),
            heuristic,
        )
    }

    /// True if tiles reachable from `goal` by `flood` steps are less than `limit` and don't
    /// include `start` (steps are symmetric: `start` can't reach `goal` either). Sets
    /// [`Self::closed_pocket`] when the pocket is not closed by the window bounds.
    fn in_pocket(&mut self, goal: usize, start: usize, flood: Flood, limit: usize) -> bool {
        let mut seen = vec![false; self.window.len()];
        seen[goal] = true;
        let mut count = 1;
        let mut queue = VecDeque::from([goal]);
        let mut neighbors = vec![];
        let mut steps = vec![];
        let mut on_window_edge = false;
        while let Some(local) = queue.pop_front() {
            if count > limit {
                return false;
            }
            on_window_edge = on_window_edge || self.on_window_edge(local);
            neighbors.clear();
            match flood {
                Flood::Loose => self.loose_neighbors(local, &mut neighbors),
                Flood::Chassis => {
                    steps.clear();
                    self.neighbors(local, &mut steps);
                    neighbors.extend(steps.iter().map(|(neighbor, _)| *neighbor));
                }
            }
            for neighbor in neighbors.drain(..) {
                if neighbor == start {
                    return false;
                }
                if !std::mem::replace(&mut seen[neighbor], true) {
                    count += 1;
                    queue.push_back(neighbor);
                }
            }
        }
        self.closed_pocket = !on_window_edge;
        true
    }

    /// Window neighbors of the tile not denying vehicles, without cutting the corner of a
    /// denying tile
    fn loose_neighbors(&self, local: usize, out: &mut Vec<usize>) {
        let (x, y) = self.window.coordinates(local);
        let open = |x: i64, y: i64| !self.world.vehicle_blocked(x, y);
        for (dx, dy) in NEIGHBORS_8 {
            let (nx, ny) = (x + dx, y + dy);
            let corners = dx == 0 || dy == 0 || (open(nx, y) && open(x, ny));
            if let Some(neighbor) = self.window.local(nx, ny)
                && open(nx, ny)
                && corners
            {
                out.push(neighbor);
            }
        }
    }

    /// True if a neighbor of the tile is out of the window but in the world (pocket may
    /// continue out of the window)
    fn on_window_edge(&self, local: usize) -> bool {
        let (x, y) = self.window.coordinates(local);
        NEIGHBORS_8.iter().any(|(dx, dy)| {
            let (nx, ny) = (x + dx, y + dy);
            self.window.local(nx, ny).is_none() && !self.world.vehicle_blocked(nx, ny)
        })
    }

    /// Tiles centers, except first and last replaced by exact start and target positions
    fn waypoints(&self, tiles: &[usize]) -> Vec<Vec2> {
        let inner = tiles.len().saturating_sub(2);
        std::iter::once(self.from)
            .chain(tiles.iter().skip(1).take(inner).map(|t| self.center(*t)))
            .chain(std::iter::once(self.to))
            .collect()
    }

    /// Reachable neighbors of the tile, with step cost (distance): neighbor is passable, no
    /// blocked corner cutting, and the chassis oriented along the step covers no blocking tile.
    fn neighbors(&mut self, local: usize, out: &mut Vec<(usize, f32)>) {
        let mask = match self.steps[local] {
            Some(mask) => mask,
            None => {
                let mask = self.steps_mask(local);
                self.steps[local] = Some(mask);
                mask
            }
        };
        let (x, y) = self.window.coordinates(local);
        for (i, (dx, dy)) in NEIGHBORS_8.into_iter().enumerate() {
            if mask & (1 << i) != 0
                && let Some(neighbor) = self.window.local(x + dx, y + dy)
            {
                out.push((neighbor, Vec2::new(dx as f32, dy as f32).length()));
            }
        }
    }

    /// Reachable neighbors of the tile (see [`Self::steps`] and [`Self::neighbors`])
    fn steps_mask(&mut self, local: usize) -> u8 {
        let (x, y) = self.window.coordinates(local);
        let mut mask = 0;
        for (i, (dx, dy)) in NEIGHBORS_8.into_iter().enumerate() {
            if let Some(neighbor) = self.window.local(x + dx, y + dy)
                && self.passable(neighbor)
                && !self.cuts_blocked_corner((x, y), (dx, dy))
                && self.step_footprint_clear(local, neighbor)
            {
                mask |= 1 << i;
            }
        }
        mask
    }

    /// True if the diagonal step from `(x, y)` passes by a non passable tile corner
    fn cuts_blocked_corner(&mut self, (x, y): (i64, i64), (dx, dy): (i64, i64)) -> bool {
        if dx == 0 || dy == 0 {
            return false;
        }
        [(x + dx, y), (x, y + dy)].into_iter().any(|(cx, cy)| {
            !self
                .window
                .local(cx, cy)
                .is_some_and(|corner| self.passable(corner))
        })
    }

    /// True if the chassis, oriented along the step between the two tiles centers, covers no
    /// blocking tile. Not checked far from obstacles, or near start and target (see
    /// [`Self::relaxed`]).
    fn step_footprint_clear(&mut self, local: usize, neighbor: usize) -> bool {
        let (a, b) = (self.center(local), self.center(neighbor));
        let unchecked =
            (self.open(local) && self.open(neighbor)) || self.relaxed(a) || self.relaxed(b);
        unchecked || self.footprint_clear(a, b)
    }

    /// Near the start and target positions, the vehicle may already be (or be ordered) close to
    /// an obstacle: only the tile itself must not be blocking.
    fn relaxed(&self, point: Vec2) -> bool {
        point.distance(self.from) <= self.clearance + 1.0
            || point.distance(self.to) <= self.clearance + 1.0
    }

    /// True if no blocking tile is nearer than clearance from the tile center (except near start
    /// and target, see [`Self::relaxed`])
    fn passable(&mut self, local: usize) -> bool {
        let (x, y) = self.window.coordinates(local);
        match self.relaxed(center(x, y)) {
            true => !self.world.vehicle_blocked(x, y),
            false => self.obstacle_distance(local) >= self.clearance,
        }
    }

    /// True if no blocking tile is nearer than `reach` from the tile center
    fn open(&mut self, local: usize) -> bool {
        self.obstacle_distance(local) >= self.reach
    }

    /// Distance from the tile center to the nearest blocking tile, capped to `reach`
    fn obstacle_distance(&mut self, local: usize) -> f32 {
        if let Some(distance) = self.obstacle[local] {
            return distance;
        }
        let (x, y) = self.window.coordinates(local);
        let r = self.reach.ceil() as i64;
        let mut distance = self.reach;
        for dy in -r..=r {
            for dx in -r..=r {
                // Distance from tile center to nearest point of the other tile
                let nearest = Vec2::new(
                    (dx.abs() as f32 - 0.5).max(0.),
                    (dy.abs() as f32 - 0.5).max(0.),
                )
                .length();
                if nearest < distance && self.world.vehicle_blocked(x + dx, y + dy) {
                    distance = nearest;
                }
            }
        }
        self.obstacle[local] = Some(distance);
        distance
    }

    /// True if the chassis, oriented along the segment, covers no blocking tile when its center
    /// moves along it
    fn footprint_clear(&self, from: Vec2, to: Vec2) -> bool {
        let w = &self.world.w;
        let tile_px = w.geo_pixels_per_tile() as f32;
        let direction = Direction::from_points2d(from, to);
        let (width, length) = (self.size.0 * tile_px, self.size.1 * tile_px);

        segment_points(from, to, FOOTPRINT_SAMPLING).all(|c| {
            let c = c * tile_px;
            oriented_rectangle_tiles([c.x, c.y], width, length, direction, w)
                .all(|i| !self.world.tile_denies_vehicle(i))
        })
    }

    fn local_at(&self, point: Vec2) -> Option<usize> {
        self.window
            .local(point.x.floor() as i64, point.y.floor() as i64)
    }

    fn center(&self, local: usize) -> Vec2 {
        let (x, y) = self.window.coordinates(local);
        center(x, y)
    }
}

/// Center of the tile (tiles coordinates)
fn center(x: i64, y: i64) -> Vec2 {
    Vec2::new(x as f32 + 0.5, y as f32 + 0.5)
}

#[cfg(test)]
mod tests {
    use oc_mod::{Mod, nature::NatureIndex};
    use oc_root::{WcfgInto, WorldConfig};

    use super::*;
    use crate::{
        meta::Meta, snapshot::Snapshot, tile::Tile, utils::oriented_rectangle_covered_tiles,
    };

    const SIZE: u64 = 60;
    /// Chassis (width, length) pixels of a 2.7m x 6.5m vehicle
    const CHASSIS: (f32, f32) = (13.5, 32.5);

    fn mod_() -> Mod {
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../mods/tests1");
        Mod::load(&root, None).unwrap()
    }

    /// World of ShortGrass, with "BigRock" (denies vehicles) at given tiles
    fn world(rocks: &[(u64, u64)]) -> World {
        sized_world(SIZE, rocks)
    }

    /// World of `size` x `size` tiles of ShortGrass, with "BigRock" at given tiles
    fn sized_world(size: u64, rocks: &[(u64, u64)]) -> World {
        let mod_ = mod_();
        let w = WorldConfig::new(size, size).with_geo_pixels_per_tile(5);
        let grass = mod_.nature_index("ShortGrass").unwrap();
        let rock: NatureIndex = mod_.nature_index("BigRock").unwrap();
        let tiles: Vec<Tile> = (0..w.tiles_count())
            .map(|i| {
                let TileXy(Xy(x, y)) = WorldTileIndex(i).into_(&w);
                let nature = match rocks.contains(&(x, y)) {
                    true => rock,
                    false => grass,
                };
                Tile::new(
                    WorldTileIndex(i),
                    nature,
                    0,
                    mod_.nature(nature).traversability.clone(),
                )
            })
            .collect();
        let meta = Meta::new("MyWorld".to_string(), 0, w.geo_meters_per_z().0, None);
        let snapshot = Snapshot::empty(w).with_tiles(tiles);
        World::from_snapshot(mod_, meta, &Default::default(), snapshot)
    }

    /// Center (pixels) of tile
    fn at(x: u64, y: u64) -> WorldVec2 {
        WorldVec2::new(x as f32 * 5. + 2.5, y as f32 * 5. + 2.5)
    }

    /// Wall line on column `x`, with a gap at given lines
    fn wall(x: u64, gap: std::ops::RangeInclusive<u64>) -> Vec<(u64, u64)> {
        (0..SIZE)
            .filter(|y| !gap.contains(y))
            .map(|y| (x, y))
            .collect()
    }

    /// Tiles covered by the chassis (oriented along each segment) moving along the path
    fn covered(world: &World, from: WorldVec2, path: &MovePath) -> Vec<(u64, u64)> {
        let mut covered = vec![];
        let mut previous: Vec2 = from.into();
        for point in &path.0 {
            let point: Vec2 = (*point).into();
            let direction = Direction::from_points2d(previous, point);
            for c in segment_points(previous, point, 1.0) {
                for i in oriented_rectangle_covered_tiles(
                    [c.x, c.y],
                    CHASSIS.0,
                    CHASSIS.1,
                    direction,
                    &world.w,
                ) {
                    let TileXy(Xy(x, y)) = i.into_(&world.w);
                    covered.push((x, y));
                }
            }
            previous = point;
        }
        covered
    }

    #[test]
    fn test_open_field_is_straight() {
        let world = world(&[]);
        let (from, to) = (at(5, 20), at(50, 40));

        let path = world.vehicle_route(from, to, CHASSIS).unwrap();

        assert_eq!(path.0, vec![to]);
    }

    #[test]
    fn test_bypasses_wall_through_gap() {
        let rocks = wall(30, 10..=16);
        let world = world(&rocks);
        let (from, to) = (at(10, 45), at(50, 45));

        let path = world.vehicle_route(from, to, CHASSIS).unwrap();

        assert!(path.0.len() > 1, "path: {path:?}");
        assert_eq!(path.0.last(), Some(&to));
        let covered = covered(&world, from, &path);
        assert!(!covered.iter().any(|t| rocks.contains(t)), "path: {path:?}");
    }

    #[test]
    fn test_bypasses_rock_block() {
        let mut rocks = vec![];
        for y in 20..40 {
            rocks.extend((25..35).map(|x| (x, y)));
        }
        let world = world(&rocks);
        let (from, to) = (at(10, 30), at(50, 30));

        let path = world.vehicle_route(from, to, CHASSIS).unwrap();

        assert!(path.0.len() > 1, "path: {path:?}");
        assert_eq!(path.0.last(), Some(&to));
        let covered = covered(&world, from, &path);
        assert!(!covered.iter().any(|t| rocks.contains(t)), "path: {path:?}");
    }

    #[test]
    fn test_gap_too_narrow_for_chassis() {
        // Gap of 2 tiles (10px) while chassis is 13.5px wide
        let world = world(&wall(30, 29..=30));
        let (from, to) = (at(10, 30), at(50, 30));

        assert_eq!(world.vehicle_route(from, to, CHASSIS), None);
    }

    #[test]
    fn test_target_in_obstacle() {
        let mut rocks = vec![];
        for y in 25..35 {
            rocks.extend((25..35).map(|x| (x, y)));
        }
        let world = world(&rocks);

        assert_eq!(world.vehicle_route(at(10, 30), at(30, 30), CHASSIS), None);
    }

    /// Rocks ring from (min, min) to (max, max): its inside is a closed yard
    fn ring(min: u64, max: u64) -> Vec<(u64, u64)> {
        let mut rocks = vec![];
        for i in min..=max {
            rocks.extend([(i, min), (i, max), (min, i), (max, i)]);
        }
        rocks
    }

    fn router(world: &World, from: WorldVec2, to: WorldVec2) -> VehicleRouter<'_> {
        let tile_px = world.w.geo_pixels_per_tile() as f32;
        let (from, to) = (Vec2::from(from) / tile_px, Vec2::from(to) / tile_px);
        let size = (CHASSIS.0 / tile_px, CHASSIS.1 / tile_px);
        let window = world.search_windows(from, to)[0];
        VehicleRouter::new(world, window, size, from, to)
    }

    #[test]
    fn test_target_in_closed_yard_is_in_pocket() {
        let world = world(&ring(20, 40));
        let (from, to) = (at(5, 30), at(30, 30));
        let mut router = router(&world, from, to);
        let (start, goal) = (router.local_at(router.from), router.local_at(router.to));

        assert!(router.in_pocket(goal.unwrap(), start.unwrap(), Flood::Loose, POCKET_LIMIT));
        assert_eq!(world.vehicle_route(from, to, CHASSIS), None);
    }

    #[test]
    fn test_reachable_target_is_not_in_pocket() {
        let mut rocks = ring(20, 40);
        // Yard entrance, wide enough for the chassis
        rocks.retain(|(x, y)| !(*x == 20 && (26..=34).contains(y)));
        let world = world(&rocks);
        let (from, to) = (at(5, 30), at(30, 30));
        let mut router = router(&world, from, to);
        let (start, goal) = (router.local_at(router.from), router.local_at(router.to));

        assert!(!router.in_pocket(goal.unwrap(), start.unwrap(), Flood::Loose, POCKET_LIMIT));
        assert!(world.vehicle_route(from, to, CHASSIS).is_some());
    }

    #[test]
    fn test_pocket_closed_by_window_bounds_is_searched_in_whole_world() {
        // Given: target in a yard whose only exit is a corridor going out of the move window
        // (move window spans x 0..=70), then opening
        let border = (30..=50).flat_map(|x| [(x, 90), (x, 110)]);
        let sides = (90..=110).flat_map(|y| [(30, y), (50, y)]);
        let yard = border
            .chain(sides)
            .filter(|(x, y)| !(*x == 50 && (95..=105).contains(y)));
        let corridor = (50..=80).flat_map(|x| [(x, 94), (x, 106)]);
        let rocks: Vec<_> = yard.chain(corridor).collect();
        let world = sized_world(200, &rocks);
        let (from, to) = (at(10, 100), at(40, 100));
        let mut router = router(&world, from, to);
        let (start, goal) = (router.local_at(router.from), router.local_at(router.to));
        assert!(router.in_pocket(goal.unwrap(), start.unwrap(), Flood::Loose, POCKET_LIMIT));
        assert!(!router.closed_pocket);

        // When
        let path = world.vehicle_route(from, to, CHASSIS);

        // Then: route through the corridor, found in the whole world window
        let path = path.expect("route through the corridor");
        assert_eq!(path.0.last(), Some(&to));
        assert!(path.0.iter().any(|p| p.x / 5. > 80.), "path: {path:?}");
    }

    #[test]
    fn test_pocket_closed_by_obstacles_is_final() {
        let world = world(&ring(20, 40));
        let (from, to) = (at(5, 30), at(30, 30));
        let mut router = router(&world, from, to);
        let (start, goal) = (router.local_at(router.from), router.local_at(router.to));

        assert!(router.in_pocket(goal.unwrap(), start.unwrap(), Flood::Loose, POCKET_LIMIT));
        assert!(router.closed_pocket);
    }
}
