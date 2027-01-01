use oc_individual::{
    BodyGesture, Gesture, Individual, IndividualIndex, Status, Update, behavior::Behavior,
};
use oc_root::physics::Meters;
#[cfg(feature = "battle_instrument")]
use oc_utils::let_some;
use oc_world::World;

use crate::{
    index::Indexes,
    individual::situation::{Situation, Visible},
    route_pool::RoutePool,
    runner,
};

mod accomplish;
mod act;
pub mod death;
pub mod decide;
pub mod distribute;
mod embarked;
mod gesture;
pub mod melee;
pub mod mortar;
pub mod situation;
#[cfg(test)]
mod tests;
pub mod update;
mod vehicle_gun;
mod weapon;

/// Updates of the vehicle an individual is embarked in
pub type VehicleUpdates = Vec<oc_vehicle::Update>;
/// Other updates produced by an individual step (sounds, projectiles, individuals, etc)
pub type OtherUpdates = Vec<runner::update::Update>;

/// Carried weight updates of individuals whose carried weight changed
pub fn encumbrance(world: &World) -> Vec<runner::update::Update> {
    world
        .individuals()
        .iter()
        .enumerate()
        .filter(|(_, individual)| individual.status.can_step())
        .filter_map(|(i, individual)| {
            let carried = individual.compute_carried(&world.w, &world.mod_);
            (carried != individual.carried).then_some(runner::update::Update::UpdateIndividual(
                IndividualIndex(i as u64),
                Update::SetCarried(carried),
            ))
        })
        .collect()
}

/// Order targets closer than this (pixels) share their path: targets drift by float conversions
/// and recomputing the route each tick for the same target is costly
pub const ROUTE_TARGET_TOLERANCE: f32 = 1.0;
const POSITION_TOLERANCE: f32 = 3.0;

// Tolerance to consider a path step reached. Must stay under the navmesh agent radius (2.5px), or
// individuals cut corners and enter walls.
const PATH_STEP_TOLERANCE: f32 = 1.5;

pub struct Processor<'a> {
    world: &'a World,
    index: &'a Indexes,
    i: IndividualIndex,
    /// Routes are asked to this pool when set, computed in place otherwise
    routes: Option<&'a RoutePool>,
}

impl<'a> Processor<'a> {
    pub fn new(world: &'a World, index: &'a Indexes, i: IndividualIndex) -> Self {
        Self {
            world,
            index,
            i,
            routes: None,
        }
    }

    /// Ask routes to `routes` (see [`RoutePool`]): a step needing a route keeps the current
    /// intent until the pool computed it
    pub fn with_routes(mut self, routes: &'a RoutePool) -> Self {
        self.routes = Some(routes);
        self
    }

    /// Squad of the processed individual
    pub fn own_squad(&self) -> &'a oc_individual::squad::Squad {
        self.world.squad(self.index.individual_squad(self.i))
    }

    /// Lov steps closure on processed world, where `ignore` vehicles don't block (see
    /// [`crate::visibility::path_objects_at`])
    pub fn path_objects<'b>(
        &'b self,
        ignore: &'b [Option<oc_vehicle::VehicleIndex>],
    ) -> impl Fn(oc_utils::d2::Xy, f32, &mut Vec<oc_lov::Step>) + 'b {
        crate::visibility::path_objects(self.world, self.index, ignore)
    }

    /// Compute individual changes.
    ///
    /// Individual behavior is splitted in several steps:
    ///   - resolve order into intent (`decide` function): Order can be follow or not. For example,
    ///     if order is to engage an enemy but individual is suppressed, intent will be hide.
    ///   - resolve an intent into behavior (`act` function): Here the intent can be specialized in
    ///     behavior to reach the intent goal. For example, a move intent will be splitted in move
    ///     behavior which target the next move step instead move target.
    ///   - resolve behavior in gesture: body and hands gesture are computed from the behavior and
    ///     individual state. For example, engage behavior can result a reloading hands, or aiming
    ///     hands.
    ///   - resolve forces from behavior: Here, behavior forces are computed. For example, a move
    ///     behavior result a translation force.
    ///
    pub fn step(self) -> Vec<runner::update::Update> {
        tracing::trace!(name="individual-step", i=?self.i);
        let mut updates = vec![];
        let individual = self.world.individual(self.i);

        if !individual.status.can_step() {
            tracing::trace!(name="individual-step-cant-step", i=?self.i);
            return vec![];
        }

        self.stunned(&mut updates, individual);
        self.suppress(&mut updates, individual);
        self.fatigue(&mut updates, individual);

        if !individual.can_act() {
            tracing::trace!(name="individual-step-cant-act", i=?self.i);
            return updates;
        }

        let situation = &perf_measure!(IndividualSituation, self.situation(individual));

        // When only a path step is reached, individual continues to the next one in the same step
        // (instead of waiting next tick): following computations use it with the reached step
        // removed, as it will be in world once updates applied.
        let stepped;
        let individual = match perf_measure!(IndividualAccomplished, self.accomplished(situation)) {
            Some(accomplished) => {
                tracing::trace!(name = "individual-step-accomplished-updates", i=?self.i, updates=?accomplished);
                let [
                    runner::update::Update::UpdateIndividual(_, Update::MoveStepAccomplished(step)),
                ] = accomplished.as_slice()
                else {
                    return accomplished;
                };
                let mut individual = individual.clone();
                individual.intent.move_step_accomplished(*step);
                updates.extend(accomplished);
                stepped = individual;
                &stepped
            }
            None => individual,
        };

        let distribute = self.distribute();

        // Individual in vehicle operates it instead of acting by itself
        if let Some((vehicle, role)) = individual.embarked {
            updates.extend(distribute);
            updates.extend(perf_measure!(
                IndividualEmbarked,
                self.embarked(individual, vehicle, role)
            ));
            tracing::trace!(name = "individual-step-embarked-updates", i=?self.i, updates=?updates);
            return updates;
        }

        updates.extend(perf_measure!(
            IndividualMelee,
            self.melee(individual, situation)
        ));

        let intent = perf_measure!(IndividualDecide, self.decide_for(individual, situation));
        let behavior = perf_measure!(IndividualAct, self.act(individual, situation, &intent));
        let (gesture, updates_) = perf_measure!(
            IndividualGesture,
            self.gesture(individual, situation, &behavior)
        );
        let forces = perf_measure!(
            IndividualForces,
            self.forces(individual, &behavior, &intent)
        );
        #[cfg(feature = "battle_instrument")]
        self.instrument_reverse(individual, &intent, &behavior);

        tracing::trace!(
            name = "individual-step-with",
            i = ?self.i,
            individual = ?individual,
            distribute = ?distribute,
            intent = ?intent,
            behavior = ?behavior,
            gesture = ?gesture,
            forces = ?forces,
        );

        updates.extend(distribute);
        updates.extend(updates_);

        macro_rules! push_update {
            ($self:expr, $updates:expr, $individual:expr, $( $field:ident => $variant:ident ),+ $(,)?) => {
                $(
                    if $field != $individual.$field {
                        $updates.push(runner::update::Update::UpdateIndividual(
                            $self.i,
                            Update::$variant($field),
                        ));
                    }
                )+
            };
        }

        push_update!(self, updates, individual,
            intent => SetIntent,
            behavior => SetBehavior,
            gesture => SetGesture,
            forces => SetForces,
        );

        tracing::trace!(name = "individual-step-updates", i=?self.i, updates=?updates);
        updates
    }

    // Warning: AI generated
    /// Log (`battle_instrument`) individuals with a move intent which don't move (behavior is
    /// not a move) or which move away from their move intent target
    #[cfg(feature = "battle_instrument")]
    fn instrument_reverse(
        &self,
        individual: &Individual,
        intent: &oc_individual::behavior::Intent,
        behavior: &Behavior,
    ) {
        use glam::Vec2;

        // Individuals don't move during deployment
        if !self.world.phase.fight() {
            return;
        }
        let_some!((target, _) = intent.path(), return);
        let position: Vec2 = individual.position.into();
        let to_target = Vec2::from(target) - position;
        let moving = match behavior {
            Behavior::Walk(d, _) | Behavior::Run(d, _) | Behavior::Crawl(d, _) => Some(*d),
            _ => None,
        };
        let reason = match moving {
            None => "not-moving",
            Some(direction) if Vec2::from(direction).dot(to_target) < 0.0 => "reverse",
            Some(_) => return,
        };
        tracing::info!(
            name = "battle-move-anomaly",
            reason,
            i = self.i.0,
            x = position.x.round() as i32,
            y = position.y.round() as i32,
            tx = target.x.round() as i32,
            ty = target.y.round() as i32,
            behavior = ?behavior,
        );
    }

    fn stunned(&self, updates: &mut Vec<runner::update::Update>, individual: &Individual) {
        let Status::Stunned(stun) = individual.status else {
            return;
        };
        let w = &self.world.w;
        let decrease = w.stun_recovery().over(w.individual_tick_elapsed());
        let stun = stun.decrease(decrease);
        let status = if stun.is_zero() {
            Status::Operational
        } else {
            Status::Stunned(stun)
        };

        updates.push(runner::update::Update::UpdateIndividual(
            self.i,
            Update::SetStatus(status),
        ));

        // Stunned infantry lies on the ground without moving (crew stays in its vehicle)
        if !individual.is_embarked() {
            let direction = individual.gesture.direction();
            let behavior = Behavior::Idle(direction);
            let gesture = Gesture::body(BodyGesture::Prone(direction));
            if individual.behavior != behavior {
                updates.push(runner::update::Update::UpdateIndividual(
                    self.i,
                    Update::SetBehavior(behavior),
                ));
            }
            if individual.gesture != gesture {
                updates.push(runner::update::Update::UpdateIndividual(
                    self.i,
                    Update::SetGesture(gesture),
                ));
            }
            if !individual.forces.is_empty() {
                updates.push(runner::update::Update::UpdateIndividual(
                    self.i,
                    Update::SetForces(vec![]),
                ));
            }
        }
    }

    fn suppress(&self, updates: &mut Vec<runner::update::Update>, individual: &Individual) {
        let w = &self.world.w;
        let decrease = w.suppress_recovery().over(w.individual_tick_elapsed());
        let suppress_ = individual.suppress;
        let suppress = individual.suppress.decrease(decrease);
        if suppress_ != suppress {
            updates.push(runner::update::Update::UpdateIndividual(
                self.i,
                oc_individual::Update::SetSuppress(suppress),
            ));
        }
    }

    fn fatigue(&self, updates: &mut Vec<runner::update::Update>, individual: &Individual) {
        let fatigue = individual.next_fatigue(&self.world.w);
        if fatigue != individual.fatigue {
            updates.push(runner::update::Update::UpdateIndividual(
                self.i,
                oc_individual::Update::SetFatigue(fatigue),
            ));
        }
    }

    /// Build object which reflect individual situation against environment
    fn situation(&self, individual: &Individual) -> Situation<'_> {
        let reference = individual.position;

        let mut visibles: Vec<Visible> = self
            .world
            .visibilities
            .for_(self.i)
            .iter()
            .enumerate()
            .filter(|&(_i, v)| v.visible)
            .filter(|&(i, _v)| {
                let target = self.world.individual(IndividualIndex::from(i));
                target.status.is_target() && self.can_target(individual, target)
            })
            .map(|(i, v)| {
                let target = IndividualIndex::from(i);
                let target_ = self.world.individual(target);
                let distance = reference.distance(target_.position);
                let distance = Meters::from_pixels(distance, &self.world.w);
                Visible::new(target, v, distance)
            })
            .collect();
        visibles.sort_unstable_by(|a, b| a.distance.0.total_cmp(&b.distance.0));

        Situation { visibles }
    }
}
