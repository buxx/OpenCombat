use glam::Vec2;
use oc_individual::{
    BodyGesture, Individual, IndividualIndex, Update,
    order::Order,
    squad::{Squad, SquadIndex},
};
use oc_root::WcfgFrom;
use oc_root::{
    geo::{WorldVec2, WorldVec3},
    physics::Meters,
    y::V,
};
use oc_utils::{
    d2::{AlmostEqual, Direction},
    let_some,
};

use super::{POSITION_TOLERANCE, Processor};
use crate::index::FormationPlacesKey;
use crate::{runner, visibility::visibility};
use oc_geo::tile::WorldTileIndex;

// When defending/hiding/engaging/suppress, formation positions must permit to fire at least this distance (meters)
// in the order direction.
const FORMATION_MIN_FIRE: Meters = Meters(10.0);
// When holding a position (defend/hide/engage/suppress), a member already holding near its
// formation place (or already moving to a place near it) keeps doing it if position under this range.
// Permit avoid constant moves when leader look direction change.
const FORMATION_HOLD_TOLERANCE: Meters = Meters(4.0);
// Members (in addition to the leader) throwing a smoke for a squad smoke order: a smoke screen,
// not all squad smokes at once
const SMOKE_THROWERS: usize = 2;
// Distance between smokes of a squad smoke screen (perpendicular to the throw direction)
const SMOKE_SCREEN_SPACING: Meters = Meters(10.0);

/// Members of squad taking a formation place: living members (dead ones keep no place), leader
/// excluded. The leader is not always the first member (a dead leader is replaced by another
/// member, see `squad::Processor::step`).
fn formation_members(world: &oc_world::World, squad: &Squad) -> Vec<IndividualIndex> {
    squad
        .members
        .iter()
        .filter(|m| **m != squad.leader())
        .filter(|m| world.individual(**m).status.is_target())
        .copied()
        .collect()
}

#[cfg(test)]
thread_local! {
    static FIREABLE_COMPUTATIONS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// Count of fireable positions computations (with their line of view rays) on this thread
#[cfg(test)]
pub fn fireable_computations() -> usize {
    FIREABLE_COMPUTATIONS.with(|c| c.get())
}

impl Processor<'_> {
    /// Build updates to ensure each member of squad receive order according to situation.
    pub fn distribute(&self) -> Vec<runner::update::Update> {
        let squad_i = self.index.individual_squad(self.i);
        let squad = self.world.squad(squad_i);
        let is_squad_leader = self.i == squad.leader();
        let leader = self.world.individual(squad.leader());

        // Skip function because executed on non leader
        if !is_squad_leader {
            tracing::trace!(name="individual-step-distribute-not-leader", i=?self.i);
            return vec![];
        }

        // Skip function because leader can't leadership (eeg. dead and news leader has not been set)
        if !leader.can_leadership() {
            tracing::trace!(name="individual-step-distribute-leader-cant-leadership", i=?self.i);
            return vec![];
        }

        // Leader in vehicle: squad order is operated by the vehicle crew
        if leader.is_embarked() {
            return self.distribute_in_vehicle(squad_i, squad);
        }

        let order = squad.orders.first();
        let mut updates = vec![];

        let idle = Order::Idle;
        let order = order.unwrap_or(&idle);

        // Squad leader own the squad order
        let orders = Update::SetOrders(vec![order.clone()]);
        let update = runner::update::Update::UpdateIndividual(squad.leader(), orders);
        if !squad.orders.is_empty() && self.world.individual(squad.leader()).status.is_target() {
            updates.push(update);
        }

        // Members receive orders according to this order when leader accept it.
        let distribution = match order {
            Order::Idle => self.idle_distribution(leader),
            Order::MoveTo(target) | Order::MoveFastTo(target) | Order::SneakTo(target) => {
                self.move_distribution(squad_i, squad, leader, order, *target)
            }
            Order::Smoke(target) => self.smoke_distribution(squad, leader, *target),
            Order::Defend(_)
            | Order::Hide(_)
            | Order::Engage(_)
            | Order::Suppress(_)
            | Order::Grenade(_) => self.hold_distribution(leader, order),
        };

        // Assistants join gunners serving their mortar, which keep their place when idle
        let assistants =
            self.mortar_assistants_distribution(&squad.members, |m| self.threatened(m));
        let assisting: Vec<IndividualIndex> = assistants.iter().map(|(a, _)| *a).collect();
        let distribution: Vec<_> = distribution
            .into_iter()
            .filter(|(member, _)| !assisting.contains(member))
            .filter(|(member, _)| {
                !(matches!(order, Order::Idle) && self.world.individual(*member).serves_mortar())
            })
            .chain(assistants)
            .collect();

        for (member_i, orders) in distribution {
            let member = self.world.individual(member_i);

            // Dead individuals must keep no order. Individuals in vehicle (with a leader outside it)
            // don't follow squad formation.
            if !member.status.is_target() || member.is_embarked() {
                continue;
            }

            if member.orders != orders {
                let orders = Update::SetOrders(orders);
                let update = runner::update::Update::UpdateIndividual(member_i, orders);
                updates.push(update);
            }
        }

        updates
    }

    /// Members not on their formation place move to it
    fn idle_distribution(&self, leader: &Individual) -> Vec<(IndividualIndex, Vec<Order>)> {
        let_some!(
            places = self.formation_places(leader.position),
            return vec![]
        );
        places
            .into_iter()
            .filter(|(member, position)| {
                let member_ = self.world.individual(*member);
                !position.almost_equal(member_.position, POSITION_TOLERANCE)
                    && !self.holds_trench(leader, *member)
            })
            .map(|(member, position)| (member, vec![Order::MoveTo(position)]))
            .collect()
    }

    /// Members move (like the leader `order`) to their formation place around `target`
    fn move_distribution(
        &self,
        squad_i: SquadIndex,
        squad: &Squad,
        leader: &Individual,
        order: &Order,
        target: WorldVec2,
    ) -> Vec<(IndividualIndex, Vec<Order>)> {
        let leader_position: Vec2 = leader.position.into();
        let direction = order.direction(leader_position, |_| leader_position);
        let_some!(direction = direction, return vec![]);
        let places = self.places(squad_i, squad, target.into(), direction, None);

        places
            .into_iter()
            .filter(|(member, position)| {
                let already = position
                    .almost_equal(self.world.individual(*member).position, POSITION_TOLERANCE);
                if already {
                    tracing::trace!(name="individual-step-distribute-already-on-position", i=?self.i, squad_i=?squad_i, member=?member, position=?position);
                }
                !already
            })
            .map(|(member, position)| (member, vec![order.clone().with_position(position)]))
            .collect()
    }

    /// Smoke screen: leader and first members throw smokes aside of the `target`, others defend
    /// facing it
    fn smoke_distribution(
        &self,
        squad: &Squad,
        leader: &Individual,
        target: WorldVec2,
    ) -> Vec<(IndividualIndex, Vec<Order>)> {
        let reference: Vec2 = leader.position.into();
        let to: Vec2 = target.into();
        let direction = Direction::from_points2d(reference, to);
        let aside = (to - reference).normalize_or_zero().perp()
            * SMOKE_SCREEN_SPACING.pixels(&self.world.w);
        let members = squad
            .members
            .iter()
            .filter(|m| **m != squad.leader())
            .filter(|m| self.world.individual(**m).status.is_target());

        let mut distribution = vec![];
        for (rank, member) in members.enumerate() {
            let thrower = rank < SMOKE_THROWERS;
            // Keep throwing order (it is removed once thrown)
            if thrower && self.world.individual(*member).orders.is_empty() {
                continue;
            }
            let orders = match thrower {
                true => {
                    let side = if rank % 2 == 0 { 1.0 } else { -1.0 };
                    let p = to + aside * side * (rank / 2 + 1) as f32;
                    vec![Order::Smoke(WorldVec2::new(p.x, p.y))]
                }
                false => vec![Order::Defend(direction)],
            };
            distribution.push((*member, orders));
        }
        distribution
    }

    // FIXME BS NOW: extend to other natures ('hold' nature property ?)
    /// True if `member` stands in a trench, like its squad `leader`: it keeps its trench place
    /// instead of moving to its formation place (a formation is not shaped like a trench)
    fn holds_trench(&self, leader: &Individual, member: IndividualIndex) -> bool {
        let leader_in_trench = self
            .world
            .tile_nature(leader.tile)
            .is_some_and(|n| self.world.mod_.nature(n).explosion_protection);
        leader_in_trench && self.world.in_trench(member)
    }

    /// Members hold the same `order` as leader, after moving to their place if needed
    fn hold_distribution(
        &self,
        leader: &Individual,
        order: &Order,
    ) -> Vec<(IndividualIndex, Vec<Order>)> {
        let_some!(
            places = self.formation_places(leader.position),
            return vec![]
        );
        let hold = FORMATION_HOLD_TOLERANCE.pixels(&self.world.w);

        places
            .into_iter()
            .map(|(member, position)| {
                let member_ = self.world.individual(member);
                let near = |p: Vec2| p.distance(Vec2::from(position)) <= hold;
                // Holding a position (whatever the hold order is: squad may switch from hide to defend, etc.)
                let holding = member_.orders.first().is_some_and(Order::holds);
                let moving_near = match member_.orders.as_slice() {
                    [moving @ (Order::SneakTo(p) | Order::MoveFastTo(p)), o]
                        if o.holds() && near((*p).into()) =>
                    {
                        Some(moving.clone())
                    }
                    _ => None,
                };

                let orders = if position.almost_equal(member_.position, POSITION_TOLERANCE)
                    // Already holding near its place: don't move for a small place change
                    || (holding && near(member_.position.into()))
                    // A trench is not left for a formation place
                    || self.holds_trench(leader, member)
                {
                    vec![order.clone()]
                } else if let Some(moving) = moving_near {
                    // Already moving to a place near this one
                    vec![moving, order.clone()]
                } else if self.threatened(member) {
                    // Under threat, soldiers crawl to their place instead of standing up
                    vec![Order::SneakTo(position), order.clone()]
                } else {
                    vec![Order::MoveFastTo(position), order.clone()]
                };
                (member, orders)
            })
            .collect()
    }

    /// Formation places of squad members (leader excluded) when leader stands at `reference`, for
    /// squad idle or holding order (as distributed to members). `None` for other orders (members places
    /// are not around leader) or when order has no direction.
    pub fn formation_places(
        &self,
        reference: WorldVec3,
    ) -> Option<Vec<(IndividualIndex, WorldVec2)>> {
        let squad = self.world.squad(self.index.individual_squad(self.i));
        let order = squad.orders.first().unwrap_or(&Order::Idle);
        self.order_formation_places(reference, order)
    }

    /// Like `formation_places`, but for given squad `order` instead of the current one
    pub fn order_formation_places(
        &self,
        reference: WorldVec3,
        order: &Order,
    ) -> Option<Vec<(IndividualIndex, WorldVec2)>> {
        let squad_i = self.index.individual_squad(self.i);
        let squad = self.world.squad(squad_i);
        let leader = self.world.individual(squad.leader());
        let xy: Vec2 = reference.into();
        let individual_position = |i| self.world.individual(i).position.into();

        match order {
            Order::Idle => {
                let direction = leader.gesture.direction();
                Some(self.places(squad_i, squad, xy, direction, None))
            }
            order if order.holds() => {
                let direction = order.direction(xy, individual_position)?;
                // Formation faces the order direction instead leader gesture (turns a lot when firing)
                Some(self.places(squad_i, squad, xy, direction, Some(reference.z)))
            }
            _ => None,
        }
    }

    /// True if `member` is suppressed (projectiles flew near it) or sees an enemy: it must not
    /// stand up to move to its formation place
    fn threatened(&self, member: IndividualIndex) -> bool {
        let individual = self.world.individual(member);
        individual.suppress.0 > 0.0
            || self
                .world
                .visibilities
                .for_(member)
                .iter()
                .enumerate()
                .filter(|(_, v)| v.visible)
                .any(|(i, _)| {
                    let target = self.world.individual(IndividualIndex(i as u64));
                    target.side != individual.side && target.status.is_target()
                })
    }

    /// Places of squad members (leader excluded) in formation around `reference`, facing
    /// `direction`. When `fire_z` (leader height) is given, places which can't fire in `direction`
    /// are moved to the nearest tile which can.
    fn places(
        &self,
        squad_i: SquadIndex,
        squad: &Squad,
        reference: Vec2,
        direction: Direction,
        fire_z: Option<f32>,
    ) -> Vec<(IndividualIndex, WorldVec2)> {
        let count = squad.actives as usize;
        let mut places = self.formation_slots(squad, reference, direction, count);
        if let Some(z) = fire_z {
            places =
                self.cached_fireable_positions(squad_i, reference, direction, count, z, places);
        }
        tracing::trace!(name="individual-step-distribute-formation", i=?self.i, squad_i=?squad_i, reference=?reference, direction=?direction, available_positions=?places);

        self.assign_nearest(formation_members(self.world, squad), places)
    }

    /// Formation slots around `reference` facing `direction`, leader's own slot excluded
    fn formation_slots(
        &self,
        squad: &Squad,
        reference: Vec2,
        direction: Direction,
        count: usize,
    ) -> Vec<WorldVec2> {
        let angle = direction.angle(V::Server);
        squad
            .formation
            // List one more position to prevent position in in opposite place
            .positions(&self.world.w, V::Server, reference, angle, count + 1)
            .into_iter()
            .skip(1) // leader's own slot
            .map(|p| WorldVec2::new(p.x, p.y))
            .collect()
    }

    /// `fireable_positions`, cached per squad by leader tile, fire direction and members count
    fn cached_fireable_positions(
        &self,
        squad_i: SquadIndex,
        reference: Vec2,
        direction: Direction,
        count: usize,
        z: f32,
        positions: Vec<WorldVec2>,
    ) -> Vec<WorldVec2> {
        let leader_tile = WorldTileIndex::try_from_pixels(
            WorldVec2::new(reference.x, reference.y),
            &self.world.w,
        );
        let_some!(
            leader_tile = leader_tile,
            return self.fireable_positions(z, positions, direction)
        );
        let key = FormationPlacesKey {
            leader_tile,
            direction: direction.angle(V::Server).0.to_degrees().round() as i32,
            count,
        };
        self.index
            .formation_places()
            .get_or_insert_with(squad_i, key, || {
                self.fireable_positions(z, positions, direction)
            })
    }

    /// Greedily assign `members` to `positions`: the nearest (member, position) pair first, until
    /// members or positions run out
    fn assign_nearest(
        &self,
        mut members: Vec<IndividualIndex>,
        mut positions: Vec<WorldVec2>,
    ) -> Vec<(IndividualIndex, WorldVec2)> {
        let mut assignments = Vec::with_capacity(members.len());

        while !members.is_empty() && !positions.is_empty() {
            let mut best: Option<(usize, usize, f32)> = None;
            for (mi, member) in members.iter().enumerate() {
                let member_xy: Vec2 = self.world.individual(*member).position.into();
                for (pi, position) in positions.iter().enumerate() {
                    let distance = member_xy.distance(Vec2::from(*position));
                    if best.is_none_or(|(_, _, best_distance)| distance < best_distance) {
                        best = Some((mi, pi, distance));
                    }
                }
            }

            let (mi, pi, _) = best.expect("members and positions non-empty");
            assignments.push((members.remove(mi), positions.remove(pi)));
        }

        assignments
    }

    /// Move `positions` which don't permit to fire (from `start_z` height) in `direction` to the
    /// nearest best covered tile which does. Positions are processed in order and never placed on
    /// a tile already taken by another one.
    fn fireable_positions(
        &self,
        start_z: f32,
        positions: Vec<WorldVec2>,
        direction: Direction,
    ) -> Vec<WorldVec2> {
        #[cfg(test)]
        FIREABLE_COMPUTATIONS.with(|c| c.set(c.get() + 1));
        let w = &self.world.w;
        let tile_px = w.geo_pixels_per_tile() as f32;
        let offsets = tile_offsets_by_distance(w.formation_tiles_radius_placement() as i64);
        let can_fire = self.can_fire_check(start_z, direction);

        // Starts with original positions; each one is replaced by its chosen position in turn
        let mut occupied: Vec<Vec2> = positions.iter().map(|p| Vec2::from(*p)).collect();

        for index in 0..occupied.len() {
            let original = occupied[index];
            let is_free = |candidate: Vec2| {
                candidate == original
                    || occupied
                        .iter()
                        .enumerate()
                        .all(|(i, o)| i == index || o.distance(candidate) >= tile_px)
            };

            // Best cover first, then nearest (offsets are sorted by distance, sort is stable)
            let mut candidates: Vec<(f32, Vec2)> = offsets
                .iter()
                .map(|(dx, dy)| original + Vec2::new(*dx as f32, *dy as f32) * tile_px)
                .filter(|c| is_free(*c))
                .map(|c| (self.tile_cover(c), c))
                .collect();
            candidates.sort_by(|a, b| b.0.total_cmp(&a.0));

            occupied[index] = candidates
                .into_iter()
                .map(|(_, c)| c)
                .find(|c| can_fire(*c))
                .unwrap_or(original);
        }

        occupied
            .into_iter()
            .map(|p| WorldVec2::new(p.x, p.y))
            .collect()
    }

    /// Check if a crawling soldier at a position (ground at `start_z` height) can fire
    /// `FORMATION_MIN_FIRE` far in `direction`
    fn can_fire_check(&self, start_z: f32, direction: Direction) -> impl Fn(Vec2) -> bool {
        let w = &self.world.w;
        let at = self.path_objects(&[]);
        let fire = Vec2::from(direction).normalize_or_zero() * FORMATION_MIN_FIRE.pixels(w);
        let weapon_z = BodyGesture::Crawling(Default::default())
            .weapon_z()
            .pixels(w);
        let height = start_z + weapon_z;

        move |position: Vec2| {
            let end = position + fire;
            let from = WorldVec3::new(position.x, position.y, height);
            let to = WorldVec3::new(end.x, end.y, height);
            visibility(w, &at, from, to, oc_lov::Modifier::LikeStanding).visible
        }
    }

    /// Cover (opacity, hiding opacity bonus and hiding save) of the tile under `position`
    fn tile_cover(&self, position: Vec2) -> f32 {
        let w = &self.world.w;
        let xy = oc_geo::tile::TileXy::from_([position.x, position.y], w);
        let index = WorldTileIndex::from_(xy, w);
        self.world
            .tile(index)
            .map(|t| self.world.mod_.nature(t.nature).hiding_cover())
            .unwrap_or(0.0)
    }
}

/// Tile offsets in a square of `radius` tiles, nearest first
fn tile_offsets_by_distance(radius: i64) -> Vec<(i64, i64)> {
    let mut offsets: Vec<(i64, i64)> = (-radius..=radius)
        .flat_map(|dx| (-radius..=radius).map(move |dy| (dx, dy)))
        .collect();
    offsets.sort_by_key(|(dx, dy)| dx * dx + dy * dy);
    offsets
}
