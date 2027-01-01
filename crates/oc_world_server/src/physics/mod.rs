use std::time::{Duration, Instant};

use crate::runner::update::Update as Update_;
use crate::runner::update::{ExplosionOrigin, Update as Update__};
use derive_more::Constructor;
use oc_geo::{
    Geo, UpdateGeo,
    region::{Region, RegionXy, WorldRegionIndex},
    tile::{TileXy, WorldTileIndex},
};
use oc_individual::IndividualIndex;
pub use oc_physics::effect::Effect;
use oc_physics::{Event, Force, Physic, TickProgress, UpdatePhysic, update::Update};
use oc_projectile::Projectile;
use oc_projectile::ProjectileId;
use oc_root::{Client, WcfgInto, WorldConfig, geo::WorldVec3};
use oc_world::World;
use rustc_hash::FxHashMap;

use crate::{
    index::{self, IntoIndexEffect},
    network::{IntoNetworkForgot, IntoNetworkInsert, IntoNetworkUpdate},
    routing::Listening,
    state::ObjectId,
    utils::{
        context::Context,
        subject::{IntoSubject, IntoSubjectMut},
    },
};

pub mod collision;

type StepForResult<I> = (Vec<(I, Vec<Update>)>, Vec<Event<ObjectId>>);

#[derive(Constructor)]
pub struct Processor<'x, E: Client> {
    ctx: &'x Context<E>,
}

impl<'x, E: Client> Processor<'x, E> {
    pub fn step(&self, i: usize) -> Vec<crate::runner::update::Update> {
        tracing::trace!(name = "physics-step", i = i);

        let (subject_upds, subject_events) = perf_measure!(
            PhysicsIndividuals,
            self.step_for(
                i,
                |w| w.individuals().len(),
                |w, range| {
                    w.individuals()[range.clone()]
                        .iter()
                        .zip(range)
                        .map(|(individual, k)| (IndividualIndex::from(k), individual))
                        .collect()
                },
            )
        );
        let subject_effects = perf_measure!(PhysicsWrite, self.write(subject_upds));

        #[cfg(feature = "tracker")]
        self.track_subject_effects(&subject_effects);

        let (projectile_upds, projectile_events) = perf_measure!(
            PhysicsProjectiles,
            self.step_for(
                i,
                |w| w.projectiles.len(),
                |w, range| {
                    w.projectiles
                        .iter()
                        .skip(range.start)
                        .take(range.len())
                        .map(|(id, projectile)| (*id, projectile))
                        .collect()
                },
            )
        );
        let stepped_projectiles: Vec<ProjectileId> =
            projectile_upds.iter().map(|(id, _)| *id).collect();
        let projectile_effects = perf_measure!(PhysicsWrite, self.write(projectile_upds));

        self.apply(subject_effects);
        self.apply(projectile_effects);

        let mut updates = vec![];
        updates.extend(self.shells_out_of_range(&stepped_projectiles, &projectile_events));
        updates.extend(self.react(subject_events));
        updates.extend(self.react(projectile_events));
        updates.extend(self.step_vehicles(i));

        updates
    }

    /// Shells among `projectiles` (just stepped) which flew more than their range explode on the
    /// ground (where they are). Shells which collided during this step are ignored (they explode
    /// by collision).
    fn shells_out_of_range(
        &self,
        projectiles: &[ProjectileId],
        events: &[Event<ObjectId>],
    ) -> Vec<crate::runner::update::Update> {
        let state = &self.ctx.state;
        let world = state.world();
        let collided = |id: &ProjectileId| {
            events.iter().any(|event| {
                matches!(event, Event::Collision(ObjectId::Projectile(id_), _, _) if id_ == id)
            })
        };

        projectiles
            .iter()
            .filter_map(|id| match world.projectile(id) {
                Some(Projectile::Shell(shell)) if shell.out_of_range(&state.w) && !collided(id) => {
                    Some((*id, shell))
                }
                _ => None,
            })
            .flat_map(|(id, shell)| {
                tracing::debug!(name="physics-shell-out-of-range", projectile=?id, position=?shell.position);
                let explosion = state._mod().shell(shell.shell).inner().clone().into();
                let position = oc_root::geo::WorldVec2::from(shell.position);
                [
                    Update__::SpawnExplosion(explosion, position, ExplosionOrigin::Shell(shell.shell)),
                    Update__::RemoveProjectile(id),
                ]
            })
            .collect()
    }

    /// Vehicles physics (see [`crate::vehicle::step`]) of the chunk `i`
    fn step_vehicles(&self, i: usize) -> Vec<crate::runner::update::Update> {
        let state = &self.ctx.state;
        let world = state.world();
        let indexes = state.indexes();
        let Some(range) = chunk_range(world.vehicles().len(), self.ctx.cpus, i) else {
            return vec![];
        };
        let chunk: Vec<_> = world.vehicles()[range.clone()]
            .iter()
            .zip(range)
            .map(|(vehicle, k)| (oc_vehicle::VehicleIndex(k as u64), vehicle))
            .collect();
        let delta = (state.w.physics_tick().period() * state.w.speed()).0;

        crate::vehicle::step(&world, &indexes, &chunk, &state.w, &state._mod, delta)
    }

    #[cfg(feature = "tracker")]
    fn track_subject_effects(
        &self,
        subject_effects: &Vec<(IndividualIndex, (WorldRegionIndex, Option<Effect>), Update)>,
    ) {
        let mut tracker = self.ctx.tracker.take();
        for (i, _, update) in subject_effects {
            if let Update::SetPosition(position, _) = update {
                tracker.individual_positions.push((*i, *position));
            }
        }
    }

    /// Physics of the `i`th chunk of subjects (`count` subjects in world, `chunk` gives subjects
    /// of a range)
    ///
    /// `count` and `chunk` are closures because:
    /// - world read lock is taken here, so subjects can only be borrowed from inside this function
    ///   (returned refs live as long as the lock guard, see `for<'a>`),
    /// - only the subjects of this chunk are collected: collecting all of them (then slicing)
    ///   was done by each of the `cpus` parallel steps, for nothing,
    /// - each kind of subject is stored differently (individuals in a `Vec` indexed by
    ///   `IndividualIndex`, projectiles in a map keyed by `ProjectileId`), so the caller knows how
    ///   to pick a range of them and build their ids.
    fn step_for<C, F, I, T>(&self, i: usize, count: C, chunk: F) -> StepForResult<I>
    where
        C: Fn(&World) -> usize,
        for<'a> F: Fn(&'a World, std::ops::Range<usize>) -> Vec<(I, &'a T)>,
        I: Copy + Into<ObjectId> + std::fmt::Debug,
        T: Physic + Geo + Region,
    {
        let world = self.ctx.state.world();
        let indexes = self.ctx.state.indexes();
        let Some(range) = chunk_range(count(&world), self.ctx.cpus, i) else {
            return (vec![], vec![]);
        };
        let chunk = chunk(&world, range);

        // Move code (which must take world and indexes as ref because RwReadLockGuard lifetime)
        let collision_objects = |xy| {
            let tile = TileXy(xy);
            let i: WorldTileIndex = tile.into_(&self.ctx.state.w);
            let individuals = indexes.tile_individuals(i);
            // let tile = world.tile(tile);

            let mut objects = vec![];

            for i in individuals {
                let individual = world.individual(*i);
                // Individuals in vehicle are protected against projectiles
                if individual.is_embarked() {
                    continue;
                }
                let individual: &dyn Physic = individual;
                objects.push((ObjectId::Individual(*i), individual));
            }

            // Vehicles covering this tile (chassis size and orientation)
            for i in indexes.tile_vehicles(i) {
                let vehicle: &dyn Physic = world.vehicle(*i);
                objects.push((ObjectId::Vehicle(*i), vehicle));
            }

            // Wrecks covering this tile (chassis size and orientation)
            for i in indexes.tile_wrecks(i) {
                let wreck: &dyn Physic = world.wreck(*i);
                objects.push((ObjectId::Wreck(*i), wreck));
            }

            if let Some(tile_) = world.tile(tile.into_(&self.ctx.state.w)) {
                let tile: &dyn Physic = tile_;
                objects.push((ObjectId::Tile(tile_.i), tile));
            }

            objects
        };

        // Move code (which must take world and indexes as ref because RwReadLockGuard lifetime)
        let proximity_objects = |xy| {
            let tile = TileXy(xy);
            let i: WorldTileIndex = tile.into_(&self.ctx.state.w);
            let individuals = indexes.proximity_individuals(i);

            let mut objects = vec![];
            for i in individuals {
                let individual = world.individual(*i);
                // Individuals in vehicle are protected against suppress
                if individual.is_embarked() {
                    continue;
                }
                let individual: &dyn Physic = individual;
                objects.push((ObjectId::Individual(*i), individual));
            }

            objects
        };

        let mut events = vec![];
        let updates = chunk
            .iter()
            .map(|(i, subject)| {
                let _span = tracing::trace_span!("physics", origin = "server").entered();
                let (position, forces, events_) = oc_physics::step(
                    &self.ctx.state.w,
                    (self.ctx.state.w.physics_tick().period() * self.ctx.state.w.speed()).0,
                    &self.ctx.state._mod,
                    (*i, *subject),
                    collision_objects,
                    proximity_objects,
                );
                tracing::trace!(name="physics-subject", i=?i, position=?position, forces=?forces);
                let updates = changes(&self.ctx.state.w, i, *subject, position, &forces);

                tracing::trace!(name = "physics-step-for", i = ?i, updates=?updates, events=events_.len());

                events.extend(events_);
                (*i, updates)
            })
            .collect::<Vec<_>>();

        #[cfg(feature = "tracker")]
        {
            self.ctx.tracker.take().physics.extend(events.clone());
        }

        (updates, events)
    }

    fn write<I, T>(
        &self,
        subjects: Vec<(I, Vec<Update>)>,
    ) -> Vec<(I, (WorldRegionIndex, Option<Effect>), Update)>
    where
        I: IntoSubjectMut<T> + std::fmt::Debug + Copy,
        T: Clone + Physic + UpdatePhysic + Geo + UpdateGeo + Region,
    {
        // One write lock for the whole batch for perf purpose
        let mut world = self.ctx.state.world_mut();
        subjects
            .into_iter()
            .flat_map(|(i, updates)| updates.into_iter().map(move |update| (i, update)))
            .filter_map(|(i, update)| {
                let Some(subject) = i.subject_mut(&mut world) else {
                    return None; // TODO: its possible ? What to do ? Simply log ?
                };
                let effect = write(&update, subject);

                Some((i, effect, update))
            })
            .collect()
    }

    fn apply<'a, I, T>(&self, effects: Vec<(I, (WorldRegionIndex, Option<Effect>), Update)>)
    where
        I: Copy + IntoSubject<T> + IntoNetworkUpdate + IntoIndexEffect<Effect> + std::fmt::Debug,
        T: 'a + IntoNetworkInsert<I> + IntoNetworkForgot<I>,
    {
        let mut index_effects = vec![];
        let mut region_changes = vec![];
        let mut messages = Vec::with_capacity(effects.len());

        for (i, (region, effect), update) in effects {
            messages.push((region, i.to_network_update(update).into()));

            if let Some(effect) = effect {
                if let Effect::Region { before, after } = effect {
                    region_changes.push((i, before, after));
                }
                index_effects.push(i.to_index_effect(effect));
            }
        }

        // Broadcast updates, one batch by region
        for (filter, messages) in crate::routing::regions_messages(messages) {
            self.ctx.broadcast(filter, messages);
        }

        // Update indexes with one write lock for the whole batch (perf)
        if !index_effects.is_empty() {
            let mut indexes = self.ctx.state.indexes_mut();
            for effect in index_effects {
                indexes.react(effect, &self.ctx.state.w);
            }
        }

        // Broadcast to new listeners if required, with one read lock for the whole batch (perf)
        if !region_changes.is_empty() {
            let world = self.ctx.state.world();
            for (i, before, after) in region_changes {
                let Some(subject) = i.to_subject(&world) else {
                    continue; // TODO: its possible ? What to do ? Simply log ?
                };

                tracing::trace!(name="subject-update-write-broadcast-insert", i=?i);
                let filter = Listening::EnterBorder(before, after);
                let messages = vec![subject.to_network_insert(i)];
                self.ctx.broadcast(filter, messages);

                tracing::trace!(name="subject-update-write-broadcast-forgot", i=?i);
                let filter = Listening::ExitBorder(before, after);
                let messages = vec![subject.to_network_forgot(i)];
                self.ctx.broadcast(filter, messages);
            }
        }
    }

    /// React to physics `events`.
    fn react(&self, events: Vec<Event<ObjectId>>) -> Vec<crate::runner::update::Update> {
        let w = &self.ctx.state.w;
        let mut updates = vec![];
        // Consider only on proximity event par physics tick
        let mut proximity = FxHashMap::default();

        for event in events {
            tracing::trace!(name="physics-event", event=?event);

            if let Event::Collision(ObjectId::Projectile(projectile_id), _, progress) = event
                && let Some(projectile) = self.ctx.state.world().projectile(&projectile_id)
            {
                use oc_network::ToClient;

                let position = projectile.position();
                let messages = vec![ToClient::Collision(position, self.lag(progress))];
                self.ctx.broadcast(Listening::Any, messages);
            }

            if let Event::Collision(ObjectId::Projectile(id), other, progress) = event {
                match self.ricochet(id, other, self.lag(progress)) {
                    Some(bounce) => {
                        use oc_network::ToClient;

                        tracing::debug!(name="physics-collision-ricochet", projectile=?id, other=?other, bounce=?bounce);
                        let shell = bounce.kind == oc_projectile::ricochet::BounceKind::Shell;
                        #[cfg(feature = "tracker")]
                        self.ctx.tracker.take().ricochets.push(bounce.clone());
                        self.ctx
                            .broadcast(Listening::Any, vec![ToClient::Ricochet(bounce)]);

                        // Ricocheting shell doesn't explode
                        if shell {
                            updates.push(crate::runner::update::Update::RemoveProjectile(id));
                            continue;
                        }
                    }
                    None => {
                        if let Some(updates_) = self.shell_impact(id) {
                            updates.extend(updates_);
                            continue;
                        }
                    }
                }
            }

            match event {
                Event::NoTile(id) => match id {
                    ObjectId::Individual(_)
                    | ObjectId::Tile(_)
                    | ObjectId::Vehicle(_)
                    | ObjectId::Wreck(_) => {}
                    ObjectId::Projectile(id) => {
                        updates.push(crate::runner::update::Update::RemoveProjectile(id));
                    }
                },
                Event::Collision(a, b, progress) => match (a, b) {
                    (ObjectId::Individual(_), ObjectId::Individual(_))
                    | (ObjectId::Individual(_), ObjectId::Projectile(_))
                    | (ObjectId::Projectile(_), ObjectId::Projectile(_))
                    | (ObjectId::Individual(_), ObjectId::Tile(_))
                    | (ObjectId::Tile(_), ObjectId::Individual(_))
                    | (ObjectId::Tile(_), ObjectId::Projectile(_))
                    | (ObjectId::Tile(_), ObjectId::Tile(_))
                    | (ObjectId::Vehicle(_), _)
                    | (ObjectId::Wreck(_), _)
                    | (ObjectId::Individual(_), ObjectId::Vehicle(_))
                    | (ObjectId::Individual(_), ObjectId::Wreck(_))
                    | (ObjectId::Tile(_), ObjectId::Vehicle(_))
                    | (ObjectId::Tile(_), ObjectId::Wreck(_)) => {}
                    // TODO: projectile damages on vehicle (penetration, weak parts, crew)
                    (ObjectId::Projectile(id), ObjectId::Vehicle(_) | ObjectId::Wreck(_)) => {
                        updates.push(crate::runner::update::Update::RemoveProjectile(id));
                    }
                    (ObjectId::Projectile(projectile_id), ObjectId::Individual(individual_i)) => {
                        let lag = self.lag(progress);
                        updates.extend(
                            self.gunshot(projectile_id, individual_i)
                                .into_iter()
                                .map(|update| delay_sound(update, lag)),
                        );
                    }
                    (ObjectId::Projectile(id), ObjectId::Tile(tile)) => {
                        let lag = self.lag(progress);
                        updates.extend(
                            self.impact_sound(id, tile)
                                .map(|update| delay_sound(update, lag)),
                        );
                        updates.push(crate::runner::update::Update::RemoveProjectile(id));
                    }
                },
                Event::Proximity(kind, a, b, p) => {
                    // We care only about proximity when projectile move near individual
                    if let (ObjectId::Projectile(_), ObjectId::Individual(i)) = (a, b) {
                        proximity.insert(i, (kind, p.into()));
                    }
                    //
                }
                Event::WantStop(id, _) => {
                    if let ObjectId::Individual(i) = id {
                        updates.push(crate::runner::update::Update::StepIndividual(i));
                    }
                }
            }
        }

        // Proximity to updates
        let world = self.ctx.state.world();
        let proximity = proximity
            .iter()
            .map(|(i, (kind, position))| {
                let individual = world.individual(*i);
                let suppress = self.increase_suppress(
                    w,
                    individual.suppress,
                    *kind,
                    individual.position,
                    *position,
                );
                crate::runner::update::Update::UpdateIndividual(
                    *i,
                    oc_individual::Update::SetSuppress(suppress),
                )
            })
            .collect::<Vec<_>>();
        updates.extend(proximity);

        updates
    }

    fn lag(&self, progress: TickProgress) -> Duration {
        self.ctx
            .state
            .w
            .physics_tick()
            .interval()
            .mul_f32(progress.0)
    }

    fn impact_sound(
        &self,
        id: ProjectileId,
        tile: WorldTileIndex,
    ) -> Option<crate::runner::update::Update> {
        if fastrand::f32() >= self.ctx.state.w.impact_sound_chance() {
            return None;
        }
        let world = self.ctx.state.world();
        let projectile = world.projectile(&id)?;
        let tile = world.tile(tile)?;
        let mod_ = self.ctx.state._mod();
        let sound = mod_.pick_impact_sound(mod_.nature(tile.nature).impact)?;

        Some(crate::runner::update::Update::PlaySoundWithGeo(
            sound,
            projectile.position(),
            projectile.region(),
            oc_physics::fx::SoundBus::Effects,
        ))
    }

    fn increase_suppress(
        &self,
        w: &WorldConfig,
        suppress: oc_root::behavior::Suppress,
        kind: oc_physics::ProximityKind,
        position_reference: WorldVec3,
        position: WorldVec3,
    ) -> oc_root::behavior::Suppress {
        let (maximum_distance, increment) = match kind {
            oc_physics::ProximityKind::Fly => w.proximity_projectile_fly_tick_increase_value(),
            oc_physics::ProximityKind::Impact => {
                w.proximity_projectile_impact_tick_increase_value()
            }
        };
        let maximum_distance = maximum_distance.pixels(w);

        if maximum_distance <= 0.0 {
            return suppress;
        }

        let event_distance = position_reference.distance(position);

        // When further than maximum distance, suppress value not modified
        if event_distance > maximum_distance {
            return suppress;
        }

        let proximity = maximum_distance - event_distance;
        let factor = proximity / maximum_distance;
        suppress.increase(oc_root::behavior::Suppress(increment.0 * factor))
    }
}

/// Range of the `i`th of `cpus` chunks of `len` items (`None` if this chunk is empty)
fn chunk_range(len: usize, cpus: usize, i: usize) -> Option<std::ops::Range<usize>> {
    let size = len.div_ceil(cpus);
    let start = i.checked_mul(size)?;
    (size > 0 && start < len).then(|| start..len.min(start + size))
}

pub fn changes<I, T>(
    w: &WorldConfig,
    i: I,
    subject: &T,
    position: WorldVec3,
    forces: &Vec<Force>,
) -> Vec<Update>
where
    I: std::fmt::Debug,
    T: Physic + Geo + Region,
{
    tracing::trace!(name="physics-changes", i=?i, position=?position, forces=?forces);
    let mut updates = vec![];

    // TODO: to improve perfs, maybe these updates sould be known at physics::step ?
    if subject.position(w) != position {
        updates.push(Update::SetPosition(position, subject.position(w)));

        let tile: TileXy = position.into_(w);
        let region: RegionXy = tile.into_(w);
        let tile: WorldTileIndex = tile.into_(w);
        let region: WorldRegionIndex = region.into_(w);

        if subject.tile() != tile {
            updates.push(Update::SetTile(tile));
        }

        if subject.region() != region {
            updates.push(Update::SetRegion(region));
        }
    }

    for force in subject.forces(w) {
        if !forces.contains(force) {
            updates.push(Update::RemoveForce(force.clone()));
        }
    }

    for force in forces {
        if !subject.forces(w).contains(force) {
            updates.push(Update::PushForce(force.clone()));
        }
    }

    tracing::trace!(name="physics-individual-updates", i=?i, updates=?updates);

    updates
}

pub fn write<T>(update: &Update, subject: &mut T) -> (WorldRegionIndex, Option<Effect>)
where
    T: Clone + Physic + UpdatePhysic + Geo + UpdateGeo + Region,
{
    let region = subject.region();

    let effect = match update {
        Update::SetPosition(position, position_) => {
            subject.set_position(*position);
            Some(Effect::Position {
                before: *position_,
                after: *position,
            })
        }
        Update::SetTile(tile_) => {
            subject.set_tile(*tile_);
            None
        }
        Update::SetRegion(region_) => {
            subject.set_region(*region_);
            Some(Effect::Region {
                before: region,
                after: *region_,
            })
        }
        Update::PushForce(force) => {
            subject.push_force(force.clone());
            None
        }
        Update::RemoveForce(force) => {
            subject.remove_force(force);
            None
        }
    };

    (region, effect)
}

impl IntoIndexEffect<Effect> for IndividualIndex {
    fn to_index_effect(&self, effect: Effect) -> index::Effect {
        index::Effect::Individual(*self, effect)
    }
}

impl IntoIndexEffect<Effect> for ProjectileId {
    fn to_index_effect(&self, effect: Effect) -> index::Effect {
        index::Effect::Projectile(*self, effect)
    }
}

impl From<IndividualIndex> for ObjectId {
    fn from(value: IndividualIndex) -> Self {
        ObjectId::Individual(value)
    }
}

impl From<ProjectileId> for ObjectId {
    fn from(value: ProjectileId) -> Self {
        ObjectId::Projectile(value)
    }
}

/// Sounds must be played at the real instant of the event, not at the end of the physics tick
fn delay_sound(update: Update_, lag: Duration) -> Update_ {
    match update {
        Update_::PlaySoundWithGeo(..) if !lag.is_zero() => {
            Update_::Schedule(Instant::now() + lag, Box::new(update))
        }
        update => update,
    }
}

#[cfg(test)]
mod chunk_tests {
    use super::*;

    #[test]
    fn test_chunk_range_matches_slice_chunks() {
        for len in 0..20 {
            let all: Vec<usize> = (0..len).collect();
            for cpus in 1..6 {
                for i in 0..7 {
                    let size = len.div_ceil(cpus);
                    let expected = match size {
                        0 => None,
                        _ => all.chunks(size).nth(i).map(|c| c[0]..c[0] + c.len()),
                    };
                    assert_eq!(chunk_range(len, cpus, i), expected, "{len} {cpus} {i}");
                }
            }
        }
    }
}
