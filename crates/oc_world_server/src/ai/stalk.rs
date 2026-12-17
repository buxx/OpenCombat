//! Ways of anti-tank squads to tanks, out of enemies view (see [`Stalk`]).
//!
//! A* on a coarse grid ([`CELL`]), from the squad to the cheapest cell from which a lying gunner
//! can fire on the tank. Cells are tested (only when reached) against the view of known enemies:
//!
//! - hidden cells are crossed walking, cells where only a standing individual would be seen are
//!   crossed crawling
//! - cells where a crawling individual would be seen are never crossed, except to leave the
//!   position of the squad when it already is in view
//! - the firing position can be in view (who sees the tank is often seen by it), at a high cost:
//!   squad is exposed only for the last step
use std::{sync::Arc, time::Duration};

use oc_ai::{
    Lazy, Perception,
    perception::{AntiTank, EnemyView, LazyStalks, Stalk, StalkStep},
    tank_hunt::{self, Tank},
};
use oc_geo::tile::WorldTileIndex;
use oc_individual::{BodyGesture, squad::SquadIndex};
use oc_lov::Modifier;
use oc_root::{
    WorldConfig,
    geo::{WorldVec2, WorldVec3},
    physics::Meters,
};
use oc_utils::{
    grid::{GridWindow, NEIGHBORS_8},
    path::{astar, string_pull},
};
use oc_vehicle::VehicleIndex;
use oc_world::World;

use super::{
    covers::{can_fire, protection},
    is_walkable,
};
use crate::{
    cache::KeyedCache,
    index::Indexes,
    visibility::{path_objects, visibility},
};

/// Size of grid cells
const CELL: Meters = Meters(5.0);
/// Distance around the squad and the tank where a way is searched
const MARGIN: Meters = Meters(80.0);
/// Cells from which the way is searched, at most (bounds the computation time)
const MAX_EXPANSIONS: usize = 1500;
/// Enemies considered, at most (nearest to the squad or the tank)
const MAX_WATCHERS: usize = 6;
/// Part of the weapon range within which the squad fires
const RANGE_FACTOR: f32 = 0.85;
/// Squad never goes nearer than this distance to an enemy
const MIN_ENEMY_DISTANCE: Meters = Meters(20.0);
/// Distance to an enemy under which squad crawls, even when hidden
const SNEAK_DISTANCE: Meters = Meters(50.0);
/// Distance from the squad position within which it can cross cells in view, to leave them
const ESCAPE_DISTANCE: Meters = Meters(16.0);
/// Longest straight step (individuals choose their own route between steps)
const MAX_STEP: Meters = Meters(20.0);
/// Cost factor of crawling
const SNEAK_FACTOR: f32 = 2.0;
/// Cost factor of cells in view
const SEEN_FACTOR: f32 = 10.0;
/// Extra cost of a firing position in view
const FIRING_SEEN_COST: Meters = Meters(60.0);
/// Extra cost of a firing position without any protection from the tank
const FIRING_UNPROTECTED_COST: Meters = Meters(30.0);
/// Minimal duration (game time) between two searches of a squad, whatever happens meanwhile (tank
/// moves, other tank, etc.): a search is expensive
const SEARCH_INTERVAL: Duration = Duration::from_secs(60);

/// Last searched way of each squad, with the vehicle it goes to
pub type StalksCache = KeyedCache<SquadIndex, (), (VehicleIndex, Option<Stalk>)>;

pub fn cache(w: &WorldConfig) -> StalksCache {
    KeyedCache::new(SEARCH_INTERVAL.div_f32(w.speed()))
}

/// Ways of each anti-tank squad to each known tank, computed when asked and at most each
/// [`SEARCH_INTERVAL`] by squad (no way to another tank meanwhile)
pub fn lazy<'w>(
    world: &'w World,
    indexes: &'w Indexes,
    perception: &Perception,
    cache: Arc<StalksCache>,
) -> LazyStalks<'w> {
    let tanks = tank_hunt::tanks(perception);
    let squads: Vec<(SquadIndex, WorldVec2, AntiTank)> = perception
        .squads
        .iter()
        .filter_map(|s| Some((s.index, s.position, s.anti_tank.clone()?)))
        .collect();
    let enemies = perception.enemies.clone();
    let keys: Vec<(SquadIndex, VehicleIndex)> = squads
        .iter()
        .flat_map(|(squad, _, _)| tanks.iter().map(|tank| (*squad, tank.vehicle)))
        .collect();

    Lazy::new(keys, move |(squad, vehicle)| {
        let (_, position, anti_tank) = squads.iter().find(|(s, _, _)| *s == squad)?;
        let tank = tanks.iter().find(|t| t.vehicle == vehicle)?;
        let (searched, stalk) = cache.get_or_insert_with(squad, (), || {
            let search = Search::new(world, indexes, *position, tank, anti_tank.range, &enemies);
            (vehicle, search.and_then(Search::stalk))
        });
        stalk.filter(|_| searched == vehicle)
    })
}

/// Known enemy able to see the squad
struct Watcher {
    eyes: WorldVec3,
    /// Its own vehicle (doesn't block its view)
    vehicle: [Option<VehicleIndex>; 1],
}

/// How a squad can cross a cell
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum View {
    /// Not crossable
    Blocked,
    /// Hidden from enemies, even standing up
    Hidden,
    /// Hidden from enemies when crawling
    Crawling,
    /// In enemies view
    Seen,
}

struct Search<'a> {
    world: &'a World,
    indexes: &'a Indexes,
    start: WorldVec2,
    /// Aimed point, and vehicle owning it
    target: WorldVec3,
    vehicle: VehicleIndex,
    /// Distance (pixels) to the target from which squad fires
    range: f32,
    watchers: Vec<Watcher>,
    window: GridWindow,
    /// View of window cells, lazily computed
    views: Vec<Option<View>>,
}

impl<'a> Search<'a> {
    fn new(
        world: &'a World,
        indexes: &'a Indexes,
        start: WorldVec2,
        tank: &Tank,
        range: Meters,
        enemies: &[EnemyView],
    ) -> Option<Self> {
        let w = &world.w;
        let cell = CELL.pixels(w);
        let tile = w.geo_pixels_per_tile() as f32;
        let bounds = [w.world_width(), w.world_height()].map(|v| (v as f32 * tile / cell) as i64);
        let (a, b) = (glam::Vec2::from(start), glam::Vec2::from(tank.position));
        let window = GridWindow::around(
            a.min(b) / cell,
            a.max(b) / cell,
            MARGIN.pixels(w) / cell,
            (bounds[0], bounds[1]),
        )?;
        let aim_z = world.individual(tank.crew).aim_point(w).z;

        Some(Self {
            world,
            indexes,
            start,
            target: WorldVec3::new(tank.position.x, tank.position.y, aim_z),
            vehicle: tank.vehicle,
            range: range.pixels(w) * RANGE_FACTOR,
            watchers: watchers(world, start, tank, enemies),
            window,
            views: vec![None; window.len()],
        })
    }

    /// Cheapest way to a firing position
    fn stalk(mut self) -> Option<Stalk> {
        let w = &self.world.w;
        let cell = CELL.pixels(w);
        let (window, target, range) = (self.window, self.target.to_vec2(), self.range);
        let start = window.local((self.start.x / cell) as i64, (self.start.y / cell) as i64)?;
        // Virtual node, after each firing position
        let goal = window.len();
        // Meters to walk before to be in range
        let heuristic = |node: usize| match node == goal {
            true => 0.0,
            false => {
                let remaining = (center(&window, node, cell).distance(target) - range).max(0.0);
                Meters::from_pixels(remaining, w).0
            }
        };

        let mut expansions = 0;
        let path = astar(
            window.len() + 1,
            start,
            goal,
            |node, out| {
                expansions += 1;
                if expansions <= MAX_EXPANSIONS {
                    self.neighbors(node, start, goal, out);
                }
            },
            heuristic,
        );
        tracing::debug!(name = "ai-stalk", start = ?self.start, target = ?target, expansions,
            found = path.is_some());

        let mut path = path?;
        path.pop(); // virtual node
        Some(self.steps(&path))
    }

    /// Cells reachable from `node`, with their cost (meters)
    fn neighbors(&mut self, node: usize, start: usize, goal: usize, out: &mut Vec<(usize, f32)>) {
        let seen = node != start && self.view(node) == View::Seen;
        // Nothing to do at start position: no gunner can fire from it (squad would be firing)
        if node != start && self.is_firing_position(node) {
            let protection = protection(self.world, self.center(node), self.target.to_vec2());
            let cost = FIRING_UNPROTECTED_COST * (1.0 - protection.0)
                + if seen { FIRING_SEEN_COST } else { Meters::ZERO };
            out.push((goal, cost.0));
        }
        if seen && !self.escaping(node) {
            return;
        }

        let (x, y) = self.window.coordinates(node);
        for (dx, dy) in NEIGHBORS_8 {
            let Some(next) = self.window.local(x + dx, y + dy) else {
                continue;
            };
            let factor = match self.view(next) {
                View::Blocked => continue,
                View::Hidden => 1.0,
                View::Crawling => SNEAK_FACTOR,
                View::Seen => SEEN_FACTOR,
            };
            if self.is_free(self.center(node), self.center(next)) {
                let length = CELL.0 * ((dx * dx + dy * dy) as f32).sqrt();
                out.push((next, length * factor));
            }
        }
    }

    /// Steps of the squad along `path` (cells, from the start one), straight ones being merged
    fn steps(&mut self, path: &[usize]) -> Stalk {
        let max = MAX_STEP.pixels(&self.world.w);
        let sneaks: Vec<bool> = path.iter().map(|node| self.sneak(*node)).collect();
        let kept = string_pull(path.len(), |a, b| {
            let (from, to) = (self.center(path[a]), self.center(path[b]));
            let sneak = sneaks[b];
            from.distance(to) <= max
                && sneaks[a + 1..=b].iter().all(|s| *s == sneak)
                && self.is_free(from, to)
                && self.is_discreet(from, to, sneak)
        });

        let steps = kept.into_iter().skip(1).map(|i| StalkStep {
            position: self.center(path[i]),
            sneak: sneaks[i],
        });
        Stalk(steps.collect())
    }

    /// True if squad must crawl to cell. Out of sight cells are left running.
    fn sneak(&mut self, node: usize) -> bool {
        match self.view(node) {
            View::Crawling => true,
            View::Seen => !self.escaping(node),
            View::Hidden | View::Blocked => false,
        }
    }

    /// True if no cell between `from` and `to` is in enemies view
    fn is_discreet(&mut self, from: WorldVec2, to: WorldVec2, sneak: bool) -> bool {
        let cell = CELL.pixels(&self.world.w);
        segment(from, to, cell / 2.0).all(|p| {
            let node = self.window.local((p.x / cell) as i64, (p.y / cell) as i64);
            node.is_some_and(|node| match self.view(node) {
                View::Hidden => true,
                View::Crawling => sneak,
                View::Seen | View::Blocked => false,
            })
        })
    }

    /// True if individuals can walk straight from `from` to `to`
    fn is_free(&self, from: WorldVec2, to: WorldVec2) -> bool {
        let tile = self.world.w.geo_pixels_per_tile() as f32;
        segment(from, to, tile).all(|p| is_walkable(self.world, p))
    }

    /// True if cell is near enough of the squad position to be crossed in view
    fn escaping(&self, node: usize) -> bool {
        self.center(node).distance(self.start) <= ESCAPE_DISTANCE.pixels(&self.world.w)
    }

    fn is_firing_position(&self, node: usize) -> bool {
        let position = self.center(node);
        position.distance(self.target.to_vec2()) <= self.range
            && can_fire(
                self.world,
                self.indexes,
                self.ground(position),
                self.target,
                Some(self.vehicle),
            )
    }

    fn view(&mut self, node: usize) -> View {
        if let Some(view) = self.views[node] {
            return view;
        }
        let view = self.compute_view(self.center(node));
        self.views[node] = Some(view);
        view
    }

    fn compute_view(&self, position: WorldVec2) -> View {
        let w = &self.world.w;
        let near = |distance: Meters| {
            self.watchers
                .iter()
                .any(|watcher| watcher.eyes.to_vec2().distance(position) <= distance.pixels(w))
        };
        if !is_walkable(self.world, position) || near(MIN_ENEMY_DISTANCE) {
            return View::Blocked;
        }

        let ground = self.ground(position);
        let standing = BodyGesture::Walking(Default::default());
        let crawling = BodyGesture::Crawling(Default::default());
        // Who doesn't see a standing individual doesn't see a crawling one
        let mut sees_standing = self
            .watchers
            .iter()
            .filter(|watcher| self.sees(watcher, ground, &standing, Modifier::LikeStanding))
            .peekable();
        if sees_standing.peek().is_none() && !near(SNEAK_DISTANCE) {
            return View::Hidden;
        }
        match sees_standing.any(|watcher| self.sees(watcher, ground, &crawling, Modifier::Crawling))
        {
            true => View::Seen,
            false => View::Crawling,
        }
    }

    fn sees(
        &self,
        watcher: &Watcher,
        ground: WorldVec3,
        body: &BodyGesture,
        modifier: Modifier,
    ) -> bool {
        let w = &self.world.w;
        let at = path_objects(self.world, self.indexes, &watcher.vehicle);
        let to = ground.add_z(body.target_z().pixels(w));
        visibility(w, at, watcher.eyes, to, modifier).visible
    }

    fn center(&self, node: usize) -> WorldVec2 {
        center(&self.window, node, CELL.pixels(&self.world.w))
    }

    /// Ground position at `position`
    fn ground(&self, position: WorldVec2) -> WorldVec3 {
        let w = &self.world.w;
        let z = WorldTileIndex::try_from_pixels(position, w).map(|i| self.world.tile_z(w, i));
        WorldVec3::new(position.x, position.y, z.unwrap_or_default())
    }
}

/// Center of window cell `node` (cells of `cell` pixels)
fn center(window: &GridWindow, node: usize, cell: f32) -> WorldVec2 {
    let (x, y) = window.coordinates(node);
    WorldVec2::new((x as f32 + 0.5) * cell, (y as f32 + 0.5) * cell)
}

/// Points from `from` to `to` (included), each `step` pixels at most
fn segment(from: WorldVec2, to: WorldVec2, step: f32) -> impl Iterator<Item = WorldVec2> {
    let count = (from.distance(to) / step).ceil().max(1.0) as usize;
    (0..=count).map(move |i| {
        let t = i as f32 / count as f32;
        WorldVec2::new(from.x + (to.x - from.x) * t, from.y + (to.y - from.y) * t)
    })
}

/// Known enemies nearest to the squad or the tank (one by vehicle), tank first
fn watchers(world: &World, start: WorldVec2, tank: &Tank, enemies: &[EnemyView]) -> Vec<Watcher> {
    let mut enemies: Vec<&EnemyView> = enemies.iter().collect();
    let distance =
        |e: &EnemyView| (e.position.distance(tank.position)).min(e.position.distance(start));
    enemies.sort_by(|a, b| distance(a).total_cmp(&distance(b)));

    let mut vehicles: Vec<VehicleIndex> = vec![];
    enemies
        .into_iter()
        .filter(|enemy| match enemy.vehicle {
            Some(vehicle) if vehicles.contains(&vehicle) => false,
            Some(vehicle) => {
                vehicles.push(vehicle);
                true
            }
            None => true,
        })
        .take(MAX_WATCHERS)
        .map(|enemy| Watcher {
            eyes: WorldVec3::new(
                enemy.position.x,
                enemy.position.y,
                world.individual(enemy.index).weapon_point(&world.w).z,
            ),
            vehicle: [enemy.vehicle],
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use ::tests::{individual::TestIndividual, world::TestWorld};
    use oc_geo::tile::TileXy;
    use oc_individual::IndividualIndex;
    use oc_mod::vehicle::CrewRole;
    use oc_root::{WcfgFrom, side::Side};
    use oc_utils::d2::{Direction, Xy};
    use oc_world::tile::AlteredTile;
    use rstest::rstest;

    use super::*;

    const RANGE: Meters = Meters(60.);
    /// Positions (tiles, a tile is a meter)
    const SQUAD: (f32, f32) = (30., 90.);
    const TANK: (f32, f32) = (60., 10.);

    fn at((x, y): (f32, f32)) -> WorldVec2 {
        WorldVec2::new(x * 5., y * 5.)
    }

    /// World with the tank, and opaque walls (tiles rectangles: x, y, width, height)
    fn world(w: &WorldConfig, walls: &[(u64, u64, u64, u64)]) -> World {
        let mod_ = ::tests::world::mod_();
        let wall = mod_.nature_index("BigRock").expect("Known nature");
        let walls = walls.iter().flat_map(|(x, y, width, height)| {
            (*y..y + height).flat_map(move |y| (*x..x + width).map(move |x| (x, y)))
        });
        let walls = walls
            .map(|(x, y)| AlteredTile::new(WorldTileIndex::from_(TileXy(Xy(x, y)), w), wall))
            .collect();
        let tank = at(TANK);
        let tank = WorldVec3::new(tank.x, tank.y, 0.);
        let crew = TestIndividual::builder()
            .side(Side::B)
            .position(tank)
            .build()
            .make(w)
            .with_embarked(Some((VehicleIndex(0), CrewRole::Commander)));
        let vehicle = oc_vehicle::Vehicle::new(
            &mod_,
            Side::B,
            oc_mod::vehicle::VehicleIndex(0),
            oc_mod::illustration::IllustrationIndex(0),
            tank,
            vec![],
            Direction::SOUTH,
            None,
        );
        TestWorld::builder()
            .individuals(vec![crew])
            .vehicles(vec![vehicle])
            .altered_tiles(walls)
            .build()
            .make(w)
    }

    fn tank() -> Tank {
        Tank {
            vehicle: VehicleIndex(0),
            crew: IndividualIndex(0),
            position: at(TANK),
        }
    }

    fn with_search<R>(
        walls: &[(u64, u64, u64, u64)],
        enemies: &[WorldVec2],
        f: impl FnOnce(Search) -> R,
    ) -> R {
        let w = WorldConfig::new(100, 100);
        let world = world(&w, walls);
        let indexes = Indexes::new(&world, &w);
        let crew = EnemyView {
            index: IndividualIndex(0),
            position: at(TANK),
            seen_by: vec![],
            vehicle: Some(VehicleIndex(0)),
        };
        let infantry = enemies.iter().map(|position| EnemyView {
            position: *position,
            vehicle: None,
            ..crew.clone()
        });
        let enemies: Vec<EnemyView> = std::iter::once(crew.clone()).chain(infantry).collect();
        f(Search::new(&world, &indexes, at(SQUAD), &tank(), RANGE, &enemies).expect("In world"))
    }

    fn stalk(walls: &[(u64, u64, u64, u64)], enemies: &[WorldVec2]) -> Option<Stalk> {
        with_search(walls, enemies, |search| search.stalk())
    }

    /// Wall between the squad and the tank, along the way to it
    const ALONG: (u64, u64, u64, u64) = (40, 30, 2, 70);

    #[rstest]
    #[case::open_ground(&[], false)]
    #[case::wall_along_the_way(&[ALONG], true)]
    // Out of range of the tank from the hidden area
    #[case::wall_too_short(&[(20, 80, 30, 2)], false)]
    // Tank hidden from everywhere in range (walls thicker than obstacles ignored near a gunner)
    #[case::enclosed_tank(&[ALONG, (45, 22, 35, 8), (45, 0, 8, 22), (72, 0, 8, 22)], false)]
    fn way_found_only_when_hidden(#[case] walls: &[(u64, u64, u64, u64)], #[case] found: bool) {
        assert_eq!(stalk(walls, &[]).is_some(), found);
    }

    #[test]
    fn way_is_out_of_view_until_firing_position() {
        let stalk = stalk(&[ALONG], &[]).expect("Way must be found");
        let (last, steps) = stalk.0.split_last().expect("Way must have steps");

        with_search(&[ALONG], &[], |search| {
            let mut from = at(SQUAD);
            for step in steps {
                for p in segment(from, step.position, 5.) {
                    let view = search.compute_view(p);
                    assert!(matches!(view, View::Hidden | View::Crawling), "{p:?}");
                    assert!(step.sneak || view == View::Hidden, "{p:?}");
                }
                from = step.position;
            }
            // Short exposed step, crawling, to a position from which the tank can be fired
            assert!(from.distance(last.position) <= MAX_STEP.0 * 5.);
            assert!(last.sneak);
            assert!(last.position.distance(at(TANK)) <= RANGE.0 * 5.);
            let from = search.ground(last.position);
            assert!(can_fire(
                search.world,
                search.indexes,
                from,
                search.target,
                Some(VehicleIndex(0))
            ));
        });
    }

    /// Cached result is used while a squad has searched recently, for this vehicle only
    #[test]
    fn one_search_by_squad_and_interval() {
        let w = WorldConfig::new(100, 100);
        let world = world(&w, &[ALONG]);
        let indexes = Indexes::new(&world, &w);
        let mut perception = Perception::from_world(&world, Side::A);
        perception.squads[0].position = at(SQUAD);
        perception.squads[0].anti_tank = Some(AntiTank {
            range: RANGE,
            targets: vec![],
        });
        let enemy = |vehicle| EnemyView {
            index: IndividualIndex(0),
            position: at(TANK),
            seen_by: vec![],
            vehicle: Some(VehicleIndex(vehicle)),
        };
        perception.enemies = vec![enemy(0), enemy(1)];
        let cache = Arc::new(cache(&w));
        let squad = perception.squads[0].index;
        let found = |perception: &Perception, vehicle: u64| {
            let stalks = lazy(&world, &indexes, perception, cache.clone());
            stalks
                .get((squad, VehicleIndex(vehicle)))
                .cloned()
                .flatten()
        };

        let way = found(&perception, 0);
        assert!(way.is_some());

        // Tank moved: same way. Other tank: no search yet.
        perception.enemies[0].position = at((80., 60.));
        assert_eq!(found(&perception, 0), way);
        assert_eq!(found(&perception, 1), None);
    }

    #[test]
    fn way_avoids_infantry_view() {
        // Enemy infantry on squad side of the wall sees all the way
        assert_eq!(stalk(&[ALONG], &[at((30., 40.))]), None);
    }
}
