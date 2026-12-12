// WARNING: ai modue is generated and modified by AI
// To see ai behavior, us ai-fight example:
//     OC_SPEED=100 cargo run -p oc_examples --features debug --bin oc_example -- ai-fight --a-ai offensive --b-ai defensive --map demo2 --see-all-enemies --auto-fight
use glam::Vec2;
use oc_ai::{
    AiKind, Command, Commander, Perception, combat,
    perception::{Candidate, CandidateKind, EnemyView, LazyCovers, centroid},
    ratio::Cover,
};
use oc_deployment::deployment::Deployments as Deployment;
use oc_deployment::deployment::place::PlacementPolicy;
use oc_geo::tile::{TileXy, WorldTileIndex};
use oc_individual::{BodyGesture, Individual, IndividualIndex, squad::SquadIndex};
use oc_root::material::MaterialKind;
use oc_root::uuids::SquadUuid;
use oc_root::{
    battle::BattlePhase,
    geo::{WorldVec2, WorldVec3},
    physics::Meters,
    side::Side,
};
use oc_utils::d2::bounding_box;
use oc_utils::{d2::Angle, polygon::Polygon};
use oc_world::World;
use std::{collections::HashMap, sync::Arc, time::Duration};

use crate::{
    cache::KeyedCache,
    index::Indexes,
    runner::{
        input::{request_support, set_leader_position},
        update::Update,
    },
    visibility::{path_objects, visibility},
};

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
/// Distance (meters) between two open cover positions searched around a squad in contact
const COVER_STEP: Meters = Meters(2.0);
/// Distance (meters) from a position, toward enemy, where tiles protect it
const COVER_PROTECT_DISTANCE: Meters = Meters(3.0);
/// Minimal protection of a cover position (see [`protection`])
const COVER_MIN: Cover = Cover(0.25);
/// AI ticks during which a squad stays under fire after a member was shot at (near projectile) or lost
const UNDER_FIRE_TICKS: u64 = 8;
/// AI ticks during which an enemy not seen anymore is remembered (at its last seen position)
const ENEMY_MEMORY_TICKS: u64 = 30;
/// AI ticks during which squads covers are reused (when their leader and threat stay on the same
/// tiles, see [`CoversKey`])
const COVERS_CACHE_TICKS: u64 = 3;
/// Fight ticks between two battle logs of squads state (see `crate::battle_log`)
#[cfg(feature = "battle_instrument")]
const BATTLE_LOG_TICKS: u64 = 10;

/// AI playing one side
#[derive(Debug, Clone)]
pub struct AiConfig {
    pub side: Side,
    pub kind: AiKind,
    /// Squads placed by scenario: AI must not move them
    pub placed: Vec<SquadUuid>,
}

/// AI playing one side: perceives the world, decides commands and converts them into updates
pub struct Ai {
    side: Side,
    commander: Box<dyn Commander>,
    placed: Vec<SquadUuid>,
    /// Computed once, at first deployment tick (squads and map don't change during deployment)
    deployment: Option<DeploymentKnowledge>,
    /// Interior wall positions (cover candidates during fight), computed at first fight tick
    walls: Option<Arc<Vec<WorldVec2>>>,
    /// Squads cover positions (see [`CoversKey`])
    covers: Arc<KeyedCache<SquadIndex, CoversKey, Vec<Candidate>>>,
    /// Fight ticks counter
    fight_ticks: u64,
    /// For each squad: active members count at last fight tick and last tick it was shot at
    fire: HashMap<SquadIndex, (u8, Option<u64>)>,
    /// Enemies seen during fight: last seen position and tick
    seen: HashMap<IndividualIndex, (WorldVec2, u64)>,
}

/// What AI needs to deploy its squads
struct DeploymentKnowledge {
    /// Squads placed by scenario
    placed: Vec<SquadIndex>,
    /// Positions where squads can be placed
    candidates: Vec<Candidate>,
}

impl Ai {
    pub fn new(side: Side, commander: Box<dyn Commander>) -> Self {
        Self {
            side,
            commander,
            placed: vec![],
            deployment: None,
            walls: None,
            covers: Arc::new(KeyedCache::new(Duration::MAX)),
            fight_ticks: 0,
            fire: HashMap::new(),
            seen: HashMap::new(),
        }
    }

    pub fn from_config(config: AiConfig) -> Self {
        let mut ai = Self::new(config.side, config.kind.commander());
        ai.placed = config.placed;
        ai
    }

    pub fn side(&self) -> Side {
        self.side
    }

    /// What AI side knows about `world` (with deployment knowledge during deployment phase, cover
    /// positions during fight phase)
    pub fn perceive<'w>(&mut self, world: &'w World, indexes: &'w Indexes) -> Perception<'w> {
        let perception = Perception::from_world(world, self.side);
        match world.phase {
            BattlePhase::Deployment => self.deployment_perceive(world, perception),
            BattlePhase::Fight => self.fight_perceive(world, indexes, perception),
            _ => perception,
        }
    }

    /// Add squads under fire, enemies seen recently and cover positions of squads in contact,
    /// under fire or near a known enemy to perception
    fn fight_perceive<'w>(
        &mut self,
        world: &'w World,
        indexes: &'w Indexes,
        perception: Perception<'w>,
    ) -> Perception<'w> {
        let tick = self.fight_ticks;
        self.fight_ticks += 1;
        #[cfg(feature = "battle_instrument")]
        crate::battle_log::members(world, self.side);
        #[cfg(feature = "battle_instrument")]
        if tick.is_multiple_of(BATTLE_LOG_TICKS) {
            crate::battle_log::squads(world, self.side);
            if self.side == Side::A {
                crate::battle_log::summary(world, "periodic");
            }
        }
        let under_fire = self.under_fire(world, &perception, tick);
        let remembered = self.remember(world, &perception, tick);
        let perception = perception
            .with_under_fire(&under_fire)
            .with_remembered(remembered);
        let walls = self
            .walls
            .get_or_insert_with(|| Arc::new(wall_positions(world)))
            .clone();
        let covers = lazy_covers(
            world,
            indexes,
            &perception,
            walls,
            self.covers.clone(),
            tick / COVERS_CACHE_TICKS,
        );
        perception.with_lazy_covers(covers)
    }

    /// Squads which had a member shot at (suppressed) or lost during last [`UNDER_FIRE_TICKS`]
    fn under_fire(&mut self, world: &World, perception: &Perception, tick: u64) -> Vec<SquadIndex> {
        perception
            .squads
            .iter()
            .filter(|squad| {
                let (actives, last) = self
                    .fire
                    .entry(squad.index)
                    .or_insert((squad.actives, None));
                if squad.actives < *actives || suppressed(world, squad.index) {
                    *last = Some(tick);
                }
                *actives = squad.actives;
                last.is_some_and(|last| tick - last < UNDER_FIRE_TICKS)
            })
            .map(|squad| squad.index)
            .collect()
    }

    /// Remember currently seen enemies, and return enemies not seen anymore but seen during last
    /// [`ENEMY_MEMORY_TICKS`] (and still operational), at their last seen position
    fn remember(&mut self, world: &World, perception: &Perception, tick: u64) -> Vec<EnemyView> {
        for enemy in &perception.enemies {
            self.seen.insert(enemy.index, (enemy.position, tick));
        }
        self.seen.retain(|i, (_, last)| {
            tick - *last < ENEMY_MEMORY_TICKS && world.individual(*i).status.is_target()
        });

        self.seen
            .iter()
            .filter(|(_, (_, last))| *last < tick)
            .map(|(index, (position, _))| EnemyView {
                index: *index,
                position: *position,
                seen_by: vec![],
            })
            .collect()
    }

    /// Add deployment knowledge (computed at first call) to perception
    fn deployment_perceive<'w>(
        &mut self,
        world: &World,
        perception: Perception<'w>,
    ) -> Perception<'w> {
        let (side, placed) = (self.side, &self.placed);
        let deployment = self.deployment.get_or_insert_with(|| DeploymentKnowledge {
            placed: placed_squads(world, side, placed),
            candidates: deployment_candidates(world, side),
        });
        perception
            .with_placed(&deployment.placed)
            .with_candidates(deployment.candidates.clone())
    }

    /// Commands decided by the AI commander
    pub fn decide(&mut self, perception: &Perception) -> Vec<Command> {
        self.commander.tick(perception)
    }

    /// World updates of given commands
    pub fn updates(&self, world: &World, indexes: &Indexes, commands: Vec<Command>) -> Vec<Update> {
        commands
            .into_iter()
            .flat_map(|command| self.command_updates(world, indexes, command))
            .collect()
    }

    /// World updates of one command. Commands not allowed for this AI (foreign squad, leader
    /// position out of deployment phase) produce no update.
    fn command_updates(&self, world: &World, indexes: &Indexes, command: Command) -> Vec<Update> {
        tracing::debug!(name="ai-command", side=?self.side, command=?command);

        match command {
            Command::SetOrders(squad, orders) if self.owns(world, squad) => {
                vec![Update::UpdateSquad(
                    squad,
                    oc_individual::squad::Update::SetOrders(orders),
                )]
            }
            Command::SetLeaderPosition(squad, position, angle)
                if self.owns(world, squad) && matches!(world.phase, BattlePhase::Deployment) =>
            {
                set_leader_position(world, indexes, squad, position, angle)
            }
            Command::RequestSupport(type_, position) => {
                request_support(world, self.side, type_, position)
            }
            Command::SetOrders(..) | Command::SetLeaderPosition(..) => vec![],
        }
    }

    /// True if `squad` is of AI side (warn if not)
    fn owns(&self, world: &World, squad: SquadIndex) -> bool {
        let own = world.squads().get(squad.0 as usize).map(|s| s.side) == Some(self.side);
        if !own {
            tracing::warn!(name="ai-command-foreign-squad", side=?self.side, squad=?squad);
        }
        own
    }
}

/// Interior wall positions (all walls, enemy can come from anywhere during fight)
fn wall_positions(world: &World) -> Vec<WorldVec2> {
    interior_positions(world, None)
        .into_iter()
        .map(|(position, _, _)| position)
        .collect()
}

/// True if an operational member of squad is suppressed (projectiles flew near it)
fn suppressed(world: &World, squad: SquadIndex) -> bool {
    world.squad(squad).members.iter().any(|member| {
        let individual = world.individual(*member);
        individual.status.is_target() && individual.suppress.0 > 0.0
    })
}

/// Squad covers depend on squad leader and threat tiles, and on the enemy it must be able to fire on.
/// They are recomputed at least each [`COVERS_CACHE_TICKS`] AI ticks (tick bucket), to take into
/// account world changes (like smoke or visibility).
type CoversKey = (
    WorldTileIndex,
    Option<WorldTileIndex>,
    Option<IndividualIndex>,
    u64,
);

/// Cover positions (computed when asked, see [`LazyCovers`]) of squads in contact with enemy
/// (protecting from nearest seen enemy and from which it can be fired), under fire (protecting
/// from the threat, see [`Perception::threat`]) or near a known enemy (protecting from it, see
/// [`Perception::known_threat`]). See [`squad_covers`].
fn lazy_covers<'w>(
    world: &'w World,
    indexes: &'w Indexes,
    perception: &Perception,
    walls: Arc<Vec<WorldVec2>>,
    cache: Arc<KeyedCache<SquadIndex, CoversKey, Vec<Candidate>>>,
    tick_bucket: u64,
) -> LazyCovers<'w> {
    let threats = threats(perception);
    let squads: Vec<SquadIndex> = threats.iter().map(|(squad, _, _)| *squad).collect();
    let pixels_per_meter = perception.pixels_per_meter;

    LazyCovers::new(squads, move |squad| {
        let Some((_, threat, enemy)) = threats.iter().find(|(s, _, _)| *s == squad) else {
            return vec![];
        };
        let leader_tile = world.individual(world.squad(squad).leader()).tile;
        let threat_tile = WorldTileIndex::try_from_pixels(*threat, &world.w);
        let key = (leader_tile, threat_tile, *enemy, tick_bucket);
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
fn squad_covers_computations() -> usize {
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
            enemy.is_none_or(|enemy| can_fire(world, indexes, *position, leader.position.z, enemy))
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
fn protection(world: &World, position: WorldVec2, enemy: WorldVec2) -> Cover {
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

/// True if an individual lying at `position` (ground at `z`) sees `enemy`
fn can_fire(
    world: &World,
    indexes: &Indexes,
    position: WorldVec2,
    z: f32,
    enemy: &Individual,
) -> bool {
    let w = &world.w;
    // Enemy own vehicle (when embarked) doesn't block the view
    let ignore = [enemy.embarked.map(|(vehicle, _)| vehicle)];
    let at = path_objects(world, indexes, &ignore);
    let weapon_z = BodyGesture::Crawling(Default::default())
        .weapon_z()
        .pixels(w);
    let from = WorldVec3::new(position.x, position.y, z + weapon_z);
    let to = enemy.aim_point(w);
    visibility(w, at, from, to, oc_lov::Modifier::LikeStanding).visible
}

/// True if individuals can stand on tile at `position`
fn is_walkable(world: &World, position: WorldVec2) -> bool {
    WorldTileIndex::try_from_pixels(position, &world.w)
        .and_then(|i| world.tile(i))
        .is_some_and(|tile| !tile.allow.deny(MaterialKind::Individual))
}

/// Squads of `side` with uuid in `placed`
fn placed_squads(world: &World, side: Side, placed: &[SquadUuid]) -> Vec<SquadIndex> {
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

/// Positions in `side` spawn zones where its biggest squad can be placed: interior walls facing
/// the enemy, map places and high opacity positions.
pub fn deployment_candidates(world: &World, side: Side) -> Vec<Candidate> {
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

/// Center of the tile at `position` (None if outside the map)
fn tile_center(world: &World, position: WorldVec2) -> Option<WorldVec2> {
    let w = &world.w;
    TileXy::try_from_pixels(position, w).map(|tile| tile.center(w))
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
    Deployment::members_positions(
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

    #[test]
    fn test_covers_not_computed_when_unused() {
        // Given: side A individual sees a near side B individual (squads in contact)
        let w = oc_root::WorldConfig::new(100, 100);
        let individuals = [(Side::A, 50.), (Side::B, 80.)]
            .map(|(side, x)| {
                ::tests::individual::TestIndividual::builder()
                    .side(side)
                    .position(WorldVec3::new(x, 50., 0.))
                    .build()
                    .make(&w)
            })
            .to_vec();
        let mut world = ::tests::world::TestWorld::builder()
            .individuals(individuals)
            .build()
            .make(&w);
        world.visibilities = oc_world::visibility::Visibilities::empty(2);
        world.visibilities.values_mut()[0][1].visible = true;
        let indexes = Indexes::new(&world, &w);
        let mut ai = Ai::new(Side::A, oc_ai::AiKind::Defensive.commander());
        let before = squad_covers_computations();

        // When: perception made, but covers not asked
        let perception = ai.perceive(&world, &indexes);

        // Then
        assert!(perception.in_contact(SquadIndex(0)));
        assert_eq!(squad_covers_computations(), before);

        // When / Then: computed once when asked
        let _ = perception.covers_of(SquadIndex(0)).count();
        let _ = perception.covers_of(SquadIndex(0)).count();
        assert_eq!(squad_covers_computations(), before + 1);
    }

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
