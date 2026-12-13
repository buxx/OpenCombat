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
                let member = self.world.individual(*member);
                !position.almost_equal(member.position, POSITION_TOLERANCE)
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
        let angle = direction.angle(V::Server);
        let count = squad.actives as usize;
        let places = self.places(squad_i, squad, target.into(), count, direction, angle, None);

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
        let count = squad.actives as usize;
        let xy: Vec2 = reference.into();
        let individual_position = |i| self.world.individual(i).position.into();

        match order {
            Order::Idle => {
                let direction = leader.gesture.direction();
                let angle = direction.angle(V::Server);
                Some(self.places(squad_i, squad, xy, count, direction, angle, None))
            }
            order if order.holds() => {
                let direction = order.direction(xy, individual_position)?;
                // Formation faces the order direction instead leader gesture (turns a lot when firing)
                let angle = direction.angle(V::Server);
                let fire = Some((direction, reference.z));
                Some(self.places(squad_i, squad, xy, count, direction, angle, fire))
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

    // FIXME BS NOW: refactor / split to better readability
    /// Find places according to formation and position. When `fire` (direction, height) is given,
    /// places individual which can't fire in this direction to the nearest tile which can.
    #[allow(clippy::too_many_arguments)]
    fn places(
        &self,
        squad_i: oc_individual::squad::SquadIndex,
        squad: &oc_individual::squad::Squad,
        reference: Vec2,
        count: usize,
        direction: Direction,
        angle: oc_utils::d2::Angle,
        fire: Option<(Direction, f32)>,
    ) -> Vec<(IndividualIndex, WorldVec2)> {
        let mut available: Vec<WorldVec2> = squad
            .formation
            // List one more position to prevent position in in opposite place
            .positions(&self.world.w, V::Server, reference, angle, count + 1)
            .into_iter()
            .skip(1) // drop leader's own slot
            .map(|p| WorldVec2::new(p.x, p.y))
            .collect();
        if let Some((fire, z)) = fire {
            let leader_tile = WorldTileIndex::try_from_pixels(
                WorldVec2::new(reference.x, reference.y),
                &self.world.w,
            );
            available = match leader_tile {
                Some(leader_tile) => {
                    let key = FormationPlacesKey {
                        leader_tile,
                        direction: fire.angle(V::Server).0.to_degrees().round() as i32,
                        count,
                    };
                    self.index
                        .formation_places()
                        .get_or_insert_with(squad_i, key, || {
                            self.fireable_positions(z, available, fire)
                        })
                }
                None => self.fireable_positions(z, available, fire),
            };
        }
        tracing::trace!(name="individual-step-distribute-formation", i=?self.i, squad_i=?squad_i, reference=?reference, direction=?direction, angle=?angle, available_positions=?available);

        let mut remaining_members: Vec<IndividualIndex> = squad
            .members
            .iter()
            .skip(1)
            .take(count.saturating_sub(1))
            .copied()
            .collect();

        let mut assignments: Vec<(IndividualIndex, WorldVec2)> =
            Vec::with_capacity(remaining_members.len());

        while !remaining_members.is_empty() && !available.is_empty() {
            let mut best: Option<(usize, usize, f32)> = None;

            for (mi, member_i) in remaining_members.iter().enumerate() {
                let member_position = self.world.individual(*member_i).position;
                let member_xy = Vec2::new(member_position.x, member_position.y);
                for (pi, position) in available.iter().enumerate() {
                    let distance = member_xy.distance(Vec2::from(*position));
                    if best.is_none_or(|(_, _, best_distance)| distance < best_distance) {
                        best = Some((mi, pi, distance));
                    }
                }
            }

            let (mi, pi, _) = best.expect("remaining_members and available_positions non-empty");
            let member = remaining_members.remove(mi);
            let position = available.remove(pi);

            assignments.push((member, position));
        }
        assignments
    }

    // Warning: AI generated
    /// Positions which don't permit to fire in direction to the nearest ones which do.
    fn fireable_positions(
        &self,
        start_z: f32,
        positions: Vec<WorldVec2>,
        direction: Direction,
    ) -> Vec<WorldVec2> {
        #[cfg(test)]
        FIREABLE_COMPUTATIONS.with(|c| c.set(c.get() + 1));
        let w = &self.world.w;
        let mod_ = &self.world.mod_;
        let distance = FORMATION_MIN_FIRE;
        let at = self.path_objects(&[]);
        let tile_px = w.geo_pixels_per_tile() as f32;
        let radius = w.formation_tiles_radius_placement() as i64;
        let fire = Vec2::from(direction).normalize_or_zero() * distance.pixels(w);
        let weapon_z = BodyGesture::Crawling(Default::default())
            .weapon_z()
            .pixels(w);

        let height = start_z + weapon_z;
        let can_fire = |position: Vec2| -> bool {
            let end = position + fire;
            let from = WorldVec3::new(position.x, position.y, height);
            let to = WorldVec3::new(end.x, end.y, height);
            let modifier = oc_lov::Modifier::LikeStanding;
            visibility(w, &at, from, to, modifier).visible
        };

        // Cover (opacity, hiding opacity bonus and hiding save) of the tile under a position
        let cover_at = |position: Vec2| -> f32 {
            let xy = oc_geo::tile::TileXy::from_([position.x, position.y], w);
            let index = oc_geo::tile::WorldTileIndex::from_(xy, w);
            self.world
                .tile(index)
                .map(|t| mod_.nature(t.nature).hiding_cover())
                .unwrap_or(0.0)
        };

        // offsets to list tiles where test fire
        let mut offsets: Vec<(i64, i64)> = (-radius..=radius)
            .flat_map(|dx| (-radius..=radius).map(move |dy| (dx, dy)))
            .collect();
        offsets.sort_by_key(|(dx, dy)| dx * dx + dy * dy);

        // Starts with original positions; each one is replaced by its chosen position in turn.
        let mut occupied: Vec<Vec2> = positions.iter().map(|p| Vec2::from(*p)).collect();

        for index in 0..occupied.len() {
            let original = occupied[index];
            // Best cover first, then nearest (offsets are sorted by distance)
            let mut candidates: Vec<(f32, Vec2)> = offsets
                .iter()
                .map(|(dx, dy)| original + Vec2::new(*dx as f32, *dy as f32) * tile_px)
                .filter(|c| {
                    *c == original
                        || occupied
                            .iter()
                            .enumerate()
                            .all(|(i, o)| i == index || o.distance(*c) >= tile_px)
                })
                .map(|c| (cover_at(c), c))
                .collect();
            candidates.sort_by(|a, b| b.0.total_cmp(&a.0));
            occupied[index] = candidates
                .into_iter()
                .find(|(_, c)| can_fire(*c))
                .map(|(_, c)| c)
                .unwrap_or(original);
        }

        occupied
            .into_iter()
            .map(|p| WorldVec2::new(p.x, p.y))
            .collect()
    }
}
