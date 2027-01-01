use glam::Vec2;
use oc_geo::tile::WorldTileIndex;
use oc_individual::{
    Individual, IndividualIndex,
    behavior::{Intent, MortarTarget, MovePath, THROW_MAX_DISTANCE},
    order::Order,
};
use oc_mod::grenade::GrenadeNature;
use oc_root::geo::WorldVec2;
use oc_utils::d2::Direction;
use oc_world::{World, route::RouteProfile, trace::TargetIndividual};

use super::{Processor, situation::Situation};
use crate::route_pool::Routed;

// AI generated
// When individual has no path from its position (see `resolve_path`), look for path from points
// around it, until this radius (pixels).
const PATH_UNSTUCK_MAX_RADIUS: usize = 5;
const PATH_UNSTUCK_DIRECTIONS: [(f32, f32); 8] = [
    (1., 0.),
    (-1., 0.),
    (0., 1.),
    (0., -1.),
    (0.7, 0.7),
    (-0.7, 0.7),
    (0.7, -0.7),
    (-0.7, -0.7),
];

/// Factor to move to position hwere can thro grenade (to ensure near enough)
const THROW_REACH_FACTOR: f32 = 0.95;
/// Route cover weight factor when individual is suppressed
const ROUTE_SUPPRESSED_COVER_FACTOR: f32 = 2.0;
/// Route cover weight factor when individual sees enemies
const ROUTE_ENEMIES_COVER_FACTOR: f32 = 1.5;

type MoveIntent = fn(WorldVec2, MovePath) -> Intent;

#[cfg(test)]
thread_local! {
    static ROUTE_SEARCHES: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// Count of route searches (see [`oc_world::World::route`]) made by processors on this thread
#[cfg(test)]
pub fn route_searches() -> usize {
    ROUTE_SEARCHES.with(|c| c.get())
}

impl Processor<'_> {
    /// Decide the individual's intent for this tick. Will be influenced by situation.
    pub fn decide(&self, situation: &Situation) -> Intent {
        self.decide_for(self.world.individual(self.i), situation)
    }

    pub fn decide_for(&self, individual: &Individual, situation: &Situation) -> Intent {
        let order = individual.orders.first();

        // TODO: panic or too much suppress prohibe follow order (must visible in hud)
        let intent = match individual.can_follow_orders() {
            true => match order {
                None | Some(Order::Idle) => self.resolve_idle_order(individual, situation),
                Some(Order::Defend(direction)) => {
                    self.resolve_defend_order(individual, situation, *direction)
                }
                Some(Order::Hide(direction)) => {
                    self.resolve_hide_order(individual, situation, *direction)
                }
                Some(Order::MoveTo(position)) => {
                    let (make, profile) = match situation.visibles.is_empty() {
                        true => (Intent::MoveTo as MoveIntent, RouteProfile::WALK),
                        false => (Intent::MoveFastTo as MoveIntent, RouteProfile::RUN),
                    };
                    let profile = self.route_profile(individual, situation, profile);
                    self.resolve_move_order(individual, *position, make, &profile)
                }
                Some(Order::MoveFastTo(position)) => {
                    let profile = self.route_profile(individual, situation, RouteProfile::RUN);
                    self.resolve_move_order(individual, *position, Intent::MoveFastTo, &profile)
                }
                Some(Order::SneakTo(position)) => {
                    let profile = self.route_profile(individual, situation, RouteProfile::CRAWL);
                    self.resolve_move_order(individual, *position, Intent::SneakTo, &profile)
                }
                Some(Order::Engage(target)) => {
                    self.resolve_engage_order(individual, situation, *target)
                }
                Some(Order::Suppress(target)) => self.resolve_suppress_order(individual, *target),
                Some(Order::Grenade(target)) => {
                    self.resolve_throw_order(individual, situation, *target, Intent::Grenade)
                }
                Some(Order::Smoke(target)) => {
                    self.resolve_throw_order(individual, situation, *target, Intent::Smoke)
                }
            },
            // Dead (or unable) individuals do nothing: no movement intent is kept
            false => Intent::Idle(individual.gesture.direction()),
        };

        tracing::trace!(name="individual-step-decide", i=?self.i, order=?order, intent=?intent);
        intent
    }

    /// When suppressed enough, individual hides whatever its order is.
    fn suppressed_hide(&self, individual: &Individual) -> Option<Intent> {
        match individual.suppress >= self.world.w.individual_suppress_limit_hide() {
            true => {
                tracing::trace!(name="individual-processor-resolve-order-suppressed", i=?self.i);
                Some(Intent::Hide(individual.gesture.direction()))
            }
            false => None,
        }
    }

    pub fn resolve_idle_order(&self, individual: &Individual, situation: &Situation) -> Intent {
        tracing::trace!(name="individual-processor-resolve-idle-order", i=?self.i);
        let direction = individual.gesture.direction();

        if let Some(intent) = self.suppressed_hide(individual) {
            return intent;
        }

        if let Some(intent) = self.grenade_on_near_enemy(individual, situation) {
            return intent;
        }

        if let Some(intent) = self.auto_mortar_intent(individual) {
            return intent;
        }

        // FIXME: introduce suppressed, etc (refactored way!)
        match &individual.intent {
            // If already engaging, continue try to engage this target
            Intent::Engage(target) => self.engage_intent(situation, *target, direction),
            // TODO: something somewhere to prevent all squad members fire same individual (because nearest) ?
            _ => match situation.visibles.first() {
                Some(visible) => self.engage_intent(situation, visible.individual, direction),
                None => Intent::Idle(direction),
            },
        }
    }

    /// Individual owning a frag grenade throws it on the nearest visible enemy when it is near
    /// enough (see `individual_grenade_enemy_distance`).
    fn grenade_on_near_enemy(
        &self,
        individual: &Individual,
        situation: &Situation,
    ) -> Option<Intent> {
        self.grenade_of(individual, GrenadeNature::Frag)?;

        let near = self.world.w.individual_grenade_enemy_distance();
        let visible = situation.visibles.first().filter(|v| v.distance <= near)?;
        let enemy = self.world.individual(visible.individual);
        tracing::trace!(name="individual-processor-grenade-on-near-enemy", i=?self.i, enemy=?visible.individual);

        Some(Intent::Grenade(WorldVec2::from(enemy.position)))
    }

    fn engage_intent(
        &self,
        situation: &Situation,
        target: IndividualIndex,
        direction: Direction,
    ) -> Intent {
        match situation.visible(target).is_some()
            && self.world.individual(target).status.is_target()
        {
            true => Intent::Engage(target),
            false => Intent::Idle(direction),
        }
    }

    pub fn resolve_defend_order(
        &self,
        individual: &Individual,
        situation: &Situation,
        direction: Direction,
    ) -> Intent {
        tracing::trace!(name="individual-processor-resolve-defend-order", i=?self.i);

        if let Some(intent) = self.suppressed_hide(individual) {
            return intent;
        }

        if let Some(intent) = self.grenade_on_near_enemy(individual, situation) {
            return intent;
        }

        if let Some(intent) = self.auto_mortar_intent(individual) {
            return intent;
        }

        // FIXME: introduce suppressed, etc (refactored way!)
        match &individual.intent {
            // If already engaging, continue only if target is visible and not dead
            Intent::Engage(target)
                if situation.visible(*target).is_some()
                    && self.world.individual(*target).status.is_target() =>
            {
                Intent::Engage(*target)
            }
            _ => match situation.visibles.first() {
                Some(visible) => Intent::Engage(visible.individual),
                None => Intent::Defend(direction),
            },
        }
    }

    fn resolve_hide_order(
        &self,
        individual: &Individual,
        situation: &Situation,
        direction: Direction,
    ) -> Intent {
        tracing::trace!(name="individual-processor-resolve-hide-order", i=?self.i);
        let w = &self.world.w;

        if let Some(intent) = self.suppressed_hide(individual) {
            return intent;
        }

        if let Some(intent) = self.grenade_on_near_enemy(individual, situation) {
            return intent;
        }

        if let Some(intent) = self.auto_mortar_intent(individual) {
            return intent;
        }

        // If currently engaging, continue it only if individual is in near area
        if let Intent::Engage(target) = &individual.intent
            && situation
                .visible(*target)
                .is_some_and(|v| v.distance <= w.individual_hide_engage_distance())
            && self.world.individual(*target).status.is_target()
        {
            return Intent::Engage(*target);
        }

        // FIXME: this will engage first soldier entering in area. So other ennemi=y soldiers will hide and
        // not enter in zone. Add a second area which permit to continue to engage (but how to do that ...?)
        match situation
            .visibles
            .iter()
            .find(|v| v.distance <= w.individual_hide_engage_distance())
        {
            Some(visible) => Intent::Engage(visible.individual),
            None => Intent::Hide(direction),
        }
    }

    /// Route profile modified by individual situation: cover matters more when suppressed or
    /// when enemies are visible.
    fn route_profile(
        &self,
        individual: &Individual,
        situation: &Situation,
        profile: RouteProfile,
    ) -> RouteProfile {
        let mut factor = 1.0;
        if individual.suppress.0 > 0.0 {
            factor *= ROUTE_SUPPRESSED_COVER_FACTOR;
        }
        if !situation.visibles.is_empty() {
            factor *= ROUTE_ENEMIES_COVER_FACTOR;
        }
        profile.with_cover_factor(factor)
    }

    /// Move (or sneak) order: `make` builds the intent from the position and the path to follow,
    /// computed according to `profile`.
    fn resolve_move_order(
        &self,
        individual: &Individual,
        position: WorldVec2,
        make: MoveIntent,
        profile: &RouteProfile,
    ) -> Intent {
        tracing::trace!(name="individual-processor-resolve-move-order", i=?self.i);

        if let Some(intent) = self.suppressed_hide(individual) {
            return intent;
        }

        match self.resolve_path(individual, position, profile) {
            // Keep doing the current intent until the route pool computed the path
            Err(Pending) => individual.intent.clone(),
            Ok(Some(path)) => make(position, path),
            Ok(None) => {
                tracing::trace!(name="individual-processor-resolve-move-order-no-path", i=?self.i);
                let reference = individual.position.into();
                let target: Vec2 = position.into();
                let direction = Direction::from_points3d(reference, target.extend(0.));
                Intent::Hide(direction)
            }
        }
    }

    fn resolve_engage_order(
        &self,
        individual: &Individual,
        situation: &Situation,
        target: IndividualIndex,
    ) -> Intent {
        tracing::trace!(name="individual-processor-resolve-engage-order", i=?self.i, target=?target);

        if let Some(intent) = self.suppressed_hide(individual) {
            return intent;
        }

        if let Some(intent) =
            self.ordered_mortar_intent(individual, MortarTarget::Individual(target))
        {
            return intent;
        }

        // Target is visible, engage it
        if situation.visible(target).is_some() && self.world.individual(target).status.is_target() {
            return Intent::Engage(target);
        }

        // Target is not visible anymore but its trace is known: fire on its last known position
        if let Some(trace) = self.world.traces[individual.side]
            .get(target)
            .filter(|_| suppressible(self.world.individual(target)))
        {
            tracing::trace!(name="individual-processor-resolve-engage-order-trace", i=?self.i, target=?target, trace=?trace);
            return Intent::Suppress(trace.position);
        }

        // Target is no more engageable: try to find another one
        match self.squad_target(individual) {
            Some(TargetIndividual::Visible(other)) => Intent::Engage(other),
            Some(TargetIndividual::Trace(_, trace)) => Intent::Suppress(trace.position),
            None => {
                // Use original target as direction
                let target = self.world.individual(target);
                let reference = individual.position.into();
                let direction = Direction::from_points3d(reference, target.position.into());
                Intent::Hide(direction)
            }
        }
    }

    /// Nearest (from individual) target which is visible by at least one squad member and
    /// engageable. When there is none, the nearest trace (of lost opposite individual) known by
    /// individual side.
    fn squad_target(&self, individual: &Individual) -> Option<TargetIndividual> {
        self.squad_visible_target(individual)
            .map(TargetIndividual::Visible)
            .or_else(|| self.side_trace_target(individual))
    }

    fn squad_visible_target(&self, individual: &Individual) -> Option<IndividualIndex> {
        self.squad_visibles(individual)
            .into_iter()
            .map(|(target, _)| target)
            .find(|target| self.can_target(individual, self.world.individual(*target)))
    }

    /// Targets (alive enemies) visible by at least one squad member, with their distance
    /// (pixels) from `individual`, nearest first
    pub fn squad_visibles(&self, individual: &Individual) -> Vec<(IndividualIndex, f32)> {
        let squad = self.own_squad();
        let mut targets: Vec<IndividualIndex> = squad
            .members
            .iter()
            .flat_map(|member| {
                self.world
                    .visibilities
                    .for_(*member)
                    .iter()
                    .enumerate()
                    .filter(|&(_, v)| v.visible)
                    .map(|(i, _)| IndividualIndex::from(i))
            })
            .filter(|target| self.world.individual(*target).status.is_target())
            .collect();
        targets.sort_unstable_by_key(|t| t.0);
        targets.dedup();

        let mut targets: Vec<_> = targets
            .into_iter()
            .map(|target| {
                let target_ = self.world.individual(target);
                (target, individual.position.distance(target_.position))
            })
            .collect();
        targets.sort_by(|a, b| a.1.total_cmp(&b.1));
        targets
    }

    /// Nearest (from individual) trace of lost opposite individual which can be targeted (by
    /// suppress fire)
    fn side_trace_target(&self, individual: &Individual) -> Option<TargetIndividual> {
        let reference: Vec2 = individual.position.into();
        self.world.traces[individual.side]
            .iter()
            .filter(|(target, _)| {
                let target = self.world.individual(*target);
                target.status.is_target()
                    && self.can_target(individual, target)
                    && suppressible(target)
            })
            .map(|(target, trace)| {
                let distance = reference.distance(trace.position.into());
                (TargetIndividual::Trace(target, *trace), distance)
            })
            .min_by(|a, b| a.1.total_cmp(&b.1))
            .map(|(target, _)| target)
    }

    fn resolve_suppress_order(&self, individual: &Individual, target: WorldVec2) -> Intent {
        tracing::trace!(name="individual-processor-resolve-suppress-order", i=?self.i);

        if let Some(intent) = self.suppressed_hide(individual) {
            return intent;
        }

        if let Some(intent) = self.ordered_mortar_intent(individual, MortarTarget::Position(target))
        {
            return intent;
        }

        Intent::Suppress(target)
    }

    fn resolve_throw_order(
        &self,
        individual: &Individual,
        situation: &Situation,
        target: WorldVec2,
        intent: fn(WorldVec2) -> Intent,
    ) -> Intent {
        tracing::trace!(name="individual-processor-resolve-throw-order", i=?self.i);

        if let Some(intent) = self.suppressed_hide(individual) {
            return intent;
        }

        // Too far: move to the nearest position from which target is in range
        let w = &self.world.w;
        let max = THROW_MAX_DISTANCE.pixels(w);
        let from: Vec2 = individual.position.into();
        let to: Vec2 = target.into();
        if from.distance(to) > max {
            let reach = to + (from - to).normalize() * max * THROW_REACH_FACTOR;
            let reach = WorldVec2::new(reach.x, reach.y);
            tracing::trace!(name="individual-processor-resolve-throw-order-too-far", i=?self.i, reach=?reach);
            let profile = self.route_profile(individual, situation, RouteProfile::RUN);
            return self.resolve_move_order(individual, reach, Intent::MoveFastTo, &profile);
        }

        intent(target)
    }

    /// Compute path to target (see [`oc_world::route`]), or reuse current if already known path
    fn resolve_path(
        &self,
        individual: &Individual,
        target: WorldVec2,
        profile: &RouteProfile,
    ) -> Result<Option<MovePath>, Pending> {
        if let Some((current_target, current_path)) = individual.intent.path()
            && oc_utils::d2::AlmostEqual::almost_equal(
                &current_target,
                target,
                crate::individual::ROUTE_TARGET_TOLERANCE,
            )
            && current_path.iter().next().is_some()
        {
            return Ok(Some(current_path.clone()));
        }

        // Target recently found unreachable: don't search again yet
        let target_tile = WorldTileIndex::try_from_pixels(target, &self.world.w);
        let unreachable = self.index.unreachable_targets();
        if let Some(tile) = target_tile
            && unreachable.get(&self.i, &tile).is_some()
        {
            return Ok(None);
        }

        let from = individual.position.into();
        let path = match self.routes {
            Some(routes) => match routes.infantry(self.i, from, target, *profile, route_or_unstuck)
            {
                Routed::Ready(path) => path,
                Routed::Pending => return Err(Pending),
            },
            None => route_or_unstuck(self.world, from, target, profile),
        };
        if let (None, Some(tile)) = (&path, target_tile) {
            unreachable.insert(self.i, tile, ());
        }
        Ok(path)
    }
}

/// Route is being computed by the route pool (see [`crate::route_pool`])
struct Pending;

/// [`World::route`] (counted in tests)
fn route(
    world: &World,
    from: WorldVec2,
    to: WorldVec2,
    profile: &RouteProfile,
) -> Option<MovePath> {
    #[cfg(test)]
    ROUTE_SEARCHES.with(|c| c.set(c.get() + 1));
    perf_measure!(InfantryRoute, world.route(from, to, profile))
}

/// Path to target from `from`, or from a nearby point when individual is stuck
fn route_or_unstuck(
    world: &World,
    from: WorldVec2,
    target: WorldVec2,
    profile: &RouteProfile,
) -> Option<MovePath> {
    if let Some(path) = route(world, from, target, profile) {
        return Some(path);
    }

    // Target out of navmesh: no path from anywhere
    if !world.navmesh.point_in_mesh((target.x, target.y)) {
        return None;
    }

    // AI generated (maybe found another solution)
    // Individual can be stuck against a wall (physics stops it on the wall edge, which is out
    // of the navmesh because of the agent radius): look for a path from a nearby free point
    // to let it go out.
    for radius in 1..=PATH_UNSTUCK_MAX_RADIUS {
        for (dx, dy) in PATH_UNSTUCK_DIRECTIONS {
            let from = WorldVec2::new(from.x + dx * radius as f32, from.y + dy * radius as f32);
            if let Some(path) = route(world, from, target, profile) {
                tracing::trace!(name="individual-resolve-path-unstuck", from=?from);
                return Some(path);
            }
        }
    }

    None
}

/// True if suppress fire (on the last known position of `target`) can be used against it.
/// Suppress fire uses the primary weapon, useless against individuals protected by a vehicle.
fn suppressible(target: &Individual) -> bool {
    !target.is_embarked()
}
