use oc_utils::index::AtIndex;
use oc_utils::percent::Percent;
use oc_vehicle::VehicleIndex;
use std::time::{Duration, Instant};

use crate::projectile;
use crate::routing::Listening;
use crate::schedule::Schedule;
use crate::utils::context::Context;
use oc_geo::region::{Region, WorldRegionIndex};
use oc_geo::tile::WorldTileIndex;
use oc_individual::IndividualIndex;
use oc_individual::squad::SquadIndex;
use oc_mod::grenade::GrenadeIndex;
use oc_mod::shell::ShellIndex;
use oc_mod::sound::SoundIndex;
use oc_mod::{Mod, PickSound};
use oc_network::ToClient;
use oc_physics::fx;
use oc_projectile::NextProjectileId;
use oc_projectile::Projectile;
use oc_projectile::ProjectileId;
use oc_projectile::spawn::SpawnProjectile;
use oc_projectile::spawn::SpawnProjectiles;
use oc_root::battle::BattlePhase;
use oc_root::explosion::Explosion;
use oc_root::geo::WorldVec2;
use oc_root::geo::WorldVec3;
use oc_root::side::BySide;
use oc_root::side::Side;
use oc_root::{Client, WcfgFrom, WcfgInto, WorldConfig};
use oc_world::crater::Crater;
use oc_world::flag::Flags;
use oc_world::morale::Morale;
use oc_world::resume::SquadResume;
use oc_world::smoke::SmokeCloud;
use oc_world::support::PendingSupport;
use oc_world::tile::AlteredTile;
use oc_world::visibility::Visibility;
use rustc_hash::FxHashMap;

#[derive(Debug, PartialEq)]
#[allow(clippy::enum_variant_names)]
pub enum Update {
    Schedule(Instant, Box<Update>),
    SpawnProjectiles(SpawnProjectiles),
    SpawnProjectile(SpawnProjectile, bool), // bool = fx
    /// Insert an already built projectile (like a gun shell)
    InsertProjectile(Projectile),
    RemoveProjectile(ProjectileId),
    UpdateIndividual(IndividualIndex, oc_individual::Update),
    /// Step individual now (out of its tick), like when it is stopped by physics on a path step
    StepIndividual(IndividualIndex),
    /// Visibilities on opposite individuals and vehicles
    UpdateVisibilities(
        Vec<(IndividualIndex, IndividualIndex, Visibility)>,
        Vec<(IndividualIndex, VehicleIndex, Visibility)>,
    ),
    UpdateSquad(SquadIndex, oc_individual::squad::Update),
    UpdateVehicle(VehicleIndex, oc_vehicle::Update),
    SetBattlePhase(BattlePhase),
    UpdateFlags(Flags),
    UpdateMorale(Morale),
    UpdateSquadsPositions(Vec<SquadResume>),
    UpdateElapsed(Duration, Duration), // elapsed, total duration
    PlaySoundWithGeo(SoundIndex, WorldVec3, WorldRegionIndex, fx::SoundBus),
    AddPendingSupport(PendingSupport),
    StartPendingSupport(PendingSupport),
    RealizeSupport(PendingSupport),
    RemovePendingSupport(PendingSupport),
    SpawnExplosion(Explosion, WorldVec2, ExplosionOrigin),
    NotifySupportExplosion(WorldVec2),
    AlterTiles(Vec<AlteredTile>),
    AddCrater(Crater),
    AddSmokeCloud(SmokeCloud),
    UpdateSmoke,
    RemoveDecor(Vec<WorldTileIndex>),
    RequestFight(Side),
    RequestCeaseFire(Side),
    /// Side cease-fire request was refused (by AI)
    RefuseCeaseFire(Side),
    End,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum ExplosionOrigin {
    Shell(ShellIndex),
    Grenade(GrenadeIndex),
}

impl ExplosionOrigin {
    pub fn is_smoke(&self, mod_: &Mod) -> bool {
        matches!(
            self,
            ExplosionOrigin::Grenade(grenade) if mod_.grenade(*grenade).nature == oc_mod::grenade::GrenadeNature::Smoke
        )
    }
}

/// Apply updates in order. Consecutive individuals and squads updates only write world, so they
/// are applied under one world write lock instead of one lock by update (for perf).
pub fn update_all<E: Client>(ctx: &Context<E>, updates: Vec<Update>) {
    let writes_world =
        |u: &Update| matches!(u, Update::UpdateIndividual(..) | Update::UpdateSquad(..));
    let mut updates = updates.into_iter().peekable();

    while let Some(update_) = updates.next() {
        if !writes_world(&update_) {
            update(ctx, update_);
            continue;
        }

        // Gather the run of consecutive updates writing world, starting by `first`
        let mut run = vec![update_];
        while let Some(next) = updates.next_if(writes_world) {
            run.push(next);
        }
        write_world(ctx, run);
    }
}

/// Apply individuals and squads updates under one world write lock, then broadcast the results
fn write_world<E: Client>(ctx: &Context<E>, run: Vec<Update>) {
    perf_section!(UpdateWriteWorld);
    let mut effects = vec![];
    let outputs = {
        let mut world = ctx.state.world_mut();
        run.into_iter()
            .flat_map(|update| match update {
                Update::UpdateIndividual(i, update) => {
                    #[cfg(feature = "tracker")]
                    ctx.tracker.take().push_individual(i, &update);
                    let (outputs, effects_) =
                        crate::individual::update::write(&mut world, update, i);
                    effects.extend(effects_);
                    outputs
                }
                Update::UpdateSquad(i, update) => {
                    super::State::<E>::write_squad(&mut world, i, update)
                }
                _ => unreachable!("Only individuals and squads updates are gathered"),
            })
            .collect::<Vec<_>>()
    };
    ctx.state.react_indexes(effects);

    // World lock is released before broadcast
    for (filter, messages) in outputs {
        ctx.broadcast(filter, messages);
    }
}

pub fn update<E: Client>(ctx: &Context<E>, update: Update) {
    perf_section!(Update);
    let state = &ctx.state;
    tracing::trace!(name="runner-update", update=?update);

    for (filter, messages) in match update {
        Update::Schedule(instant, update) => state.schedule(instant, *update),
        Update::SpawnProjectiles(spawns) => state.spawn_projectiles(spawns),
        Update::SpawnProjectile(spawn, fx) => state.spawn_projectile(spawn, fx),
        Update::InsertProjectile(projectile) => state.insert_projectile(projectile, vec![]),
        Update::RemoveProjectile(i) => state.remove_projectile(i),
        Update::UpdateIndividual(i, update) => {
            #[cfg(feature = "tracker")]
            ctx.tracker.take().push_individual(i, &update);
            state.update_individual(i, update)
        }
        Update::StepIndividual(i) => {
            let updates = {
                let world = state.world();
                let indexes = state.indexes();
                crate::individual::Processor::new(&world, &indexes, i)
                    .with_routes(&state.routes)
                    .step()
            };
            update_all(ctx, updates);
            vec![]
        }
        Update::UpdateVisibilities(individuals, vehicles) => {
            state.update_visibilities(individuals, vehicles)
        }
        Update::UpdateSquad(i, update) => state.update_squad(i, update),
        Update::UpdateVehicle(i, update) => state.update_vehicle(i, update),
        Update::SetBattlePhase(phase) => state.set_battle_phase(phase),
        Update::UpdateFlags(flags) => state.update_flags(flags),
        Update::UpdateMorale(morale) => state.update_morale(morale),
        Update::UpdateSquadsPositions(positions) => {
            vec![(Listening::Any, vec![ToClient::SquadsPositions(positions)])]
        }
        Update::RequestFight(side) => state.request_fight(side),
        Update::RequestCeaseFire(side) => state.request_cease_fire(side),
        Update::RefuseCeaseFire(side) => {
            vec![(Listening::Side(side), vec![ToClient::CeaseFireRefused])]
        }
        Update::UpdateElapsed(elapsed, duration) => state.update_elapsed(elapsed, duration),
        Update::PlaySoundWithGeo(sound, position, region, bus) => {
            state.play_sound(sound, position, region, bus)
        }
        Update::AddPendingSupport(pending) => state.add_pending_support(pending),
        Update::StartPendingSupport(pending) => state.start_pending_support(pending),
        Update::RealizeSupport(pending) => state.realize_support(pending),
        Update::RemovePendingSupport(pending) => state.remove_pending_support(pending),
        Update::SpawnExplosion(explosion, position, origin) => {
            #[cfg(feature = "tracker")]
            ctx.tracker.take().push_explosion(position, origin);
            state.spawn_explosion(explosion, position, origin)
        }
        Update::NotifySupportExplosion(position) => {
            vec![(Listening::Any, vec![ToClient::SupportExplosion(position)])]
        }
        Update::AddCrater(crater) => {
            let (i, region) = {
                let mut world = state.world_mut();
                let position = crater.position;
                let tile = WorldTileIndex::from_(position, &world.w);
                let region: WorldRegionIndex = tile.into_(&world.w);
                world.craters.push(crater.clone());
                (world.craters.len() - 1, region)
            };
            state.indexes_mut().insert_crater(i, region);
            let message = ToClient::Craters(region, vec![crater]);
            vec![(Listening::Regions(vec![region]), vec![message])]
        }
        Update::AddSmokeCloud(cloud) => {
            let mut world = state.world_mut();
            let smoke: Vec<_> = cloud
                .tiles
                .iter()
                .map(|(i, opacity)| (*i, (*opacity).max(world.smoke_at(*i))))
                .collect();
            world.set_smoke(&smoke);
            world.smoke_clouds.push(cloud);
            smoke_messages(&world.w, smoke)
        }
        Update::UpdateSmoke => {
            let mut world = state.world_mut();
            let smoke = world.update_smoke(Instant::now());
            smoke_messages(&world.w, smoke)
        }
        Update::End => {
            ctx.signal(super::Signal::End);
            vec![]
        }
        Update::RemoveDecor(tiles) => {
            state.world_mut().remove_decor(&tiles);
            by_region(&state.w, tiles, |i| *i, ToClient::RemovedDecor)
        }
        Update::AlterTiles(altered) => {
            let messages = by_region(
                &state.w,
                altered.clone(),
                |altered| altered.i,
                ToClient::AlteredTiles,
            );
            let walls = state.world_mut().alter_tiles(altered);

            // Navmesh in separated thread
            if let Some(walls) = walls {
                let world = state.world.clone();
                let w = state.w.clone();
                std::thread::spawn(move || {
                    // Walls changed again since: the newer rebuild will do it
                    if world.read().expect("Assume lock").navmesh_generation != walls.generation {
                        return;
                    }
                    let started = Instant::now();
                    let navmesh = walls.navmesh(&w);
                    let applied = world
                        .write()
                        .expect("Assume lock")
                        .set_navmesh(walls.generation, navmesh);
                    tracing::debug!(name="navmesh-rebuilt", elapsed=?started.elapsed(), applied=applied);
                });
            }

            messages
        }
    } {
        tracing::trace!(name="runner-update-broadcast", filter=?filter, messages=?messages);
        ctx.broadcast(filter, messages);
    }
}

/// Tell listeners of regions of changed smoke opacities
fn smoke_messages(
    w: &WorldConfig,
    smoke: Vec<(WorldTileIndex, Percent)>,
) -> Vec<(Listening, Vec<ToClient>)> {
    by_region(w, smoke, |(i, _)| *i, ToClient::Smoke)
}

/// Group `items` by region of their tile (`tile_of`), one `msg` message by region for listeners
/// of this region
fn by_region<T>(
    w: &WorldConfig,
    items: impl IntoIterator<Item = T>,
    tile_of: impl Fn(&T) -> WorldTileIndex,
    msg: impl Fn(WorldRegionIndex, Vec<T>) -> ToClient,
) -> Vec<(Listening, Vec<ToClient>)> {
    let mut grouped: FxHashMap<WorldRegionIndex, Vec<T>> = FxHashMap::default();

    for item in items {
        let region: WorldRegionIndex = tile_of(&item).into_(w);
        grouped.entry(region).or_default().push(item);
    }

    grouped
        .into_iter()
        .map(|(region, items)| (Listening::Regions(vec![region]), vec![msg(region, items)]))
        .collect()
}

impl<E: Client> super::State<E> {
    pub fn schedule(&self, instant: Instant, update: Update) -> Vec<(Listening, Vec<ToClient>)> {
        self.scheduled().push((instant, update));
        vec![]
    }

    fn update_individual(
        &self,
        i: IndividualIndex,
        update: oc_individual::Update,
    ) -> Vec<(Listening, Vec<ToClient>)> {
        let (outputs, effects) = {
            let mut world = self.world_mut();
            crate::individual::update::write(&mut world, update, i)
        };
        self.react_indexes(effects);
        outputs
    }

    fn update_vehicle(
        &self,
        i: VehicleIndex,
        update: oc_vehicle::Update,
    ) -> Vec<(Listening, Vec<ToClient>)> {
        let (outputs, effects) = {
            let mut world = self.world_mut();
            crate::vehicle::write(&mut world, update, i)
        };
        self.react_indexes(effects);
        outputs
    }

    /// Apply effects on indexes (world lock must not be held)
    pub fn react_indexes(&self, effects: Vec<crate::index::Effect>) {
        if effects.is_empty() {
            return;
        }
        let mut indexes = self.indexes_mut();
        for effect in effects {
            indexes.react(effect, &self.w);
        }
    }

    fn update_visibilities(
        &self,
        individuals: Vec<(IndividualIndex, IndividualIndex, Visibility)>,
        vehicles: Vec<(IndividualIndex, VehicleIndex, Visibility)>,
    ) -> Vec<(Listening, Vec<ToClient>)> {
        // Be sure to release world write lock
        let visibilities = {
            let mut world = self.world_mut();
            let count = world.individuals().len();
            world.visibilities.reset(count);

            for (i1, i2, visibility) in &individuals {
                *world.visibilities.at_mut(*i1).at_mut(*i2) = visibility.clone();
            }
            update_traces(&mut world, &individuals);
            individuals
        };

        self.emit_visibilities(visibilities, vehicles)
    }

    /// Distribute visibilities according to side
    fn emit_visibilities(
        &self,
        individuals: Vec<(IndividualIndex, IndividualIndex, Visibility)>,
        vehicles: Vec<(IndividualIndex, VehicleIndex, Visibility)>,
    ) -> Vec<(Listening, Vec<ToClient>)> {
        let world = self.world();
        let count = world.individuals().len(); // Prepare memory for more than side individuals in favor of cpu performance
        let mut sides = BySide::from_fn(|_| Vec::with_capacity(count));
        let mut sides_vehicles = BySide::from_fn(|_| Vec::with_capacity(vehicles.len()));

        for (i1, i2, visibility) in individuals {
            let watcher = world.individual(i1);
            sides[watcher.side].push((i1, i2, visibility));
        }
        for (i1, i2, visibility) in vehicles {
            let watcher = world.individual(i1);
            sides_vehicles[watcher.side].push((i1, i2, visibility));
        }

        sides
            .into_iter()
            .zip(sides_vehicles)
            .map(|((side, visibilities), (_, vehicles))| {
                (
                    Listening::Side(side),
                    vec![ToClient::UpdateVisibilities(visibilities, vehicles)],
                )
            })
            .collect()
    }

    fn update_squad(
        &self,
        i: SquadIndex,
        update: oc_individual::squad::Update,
    ) -> Vec<(Listening, Vec<ToClient>)> {
        Self::write_squad(&mut self.world_mut(), i, update)
    }

    pub fn write_squad(
        world: &mut oc_world::World,
        i: SquadIndex,
        update: oc_individual::squad::Update,
    ) -> Vec<(Listening, Vec<ToClient>)> {
        let squad = world.squad_mut(i);

        squad.apply(&update);
        let update = match update {
            oc_individual::squad::Update::SetOrderPosition(_, _) => {
                oc_individual::squad::Update::SetOrders(squad.orders.clone())
            }
            update => update,
        };

        let update = oc_individual::network::Squad::Update(i, update);
        let update = ToClient::Squad(update);
        vec![(Listening::Side(squad.side), vec![update])]
    }

    fn spawn_projectiles(&self, spawns: SpawnProjectiles) -> Vec<(Listening, Vec<ToClient>)> {
        // Individual shots have a direction per consumed round (less than shot rounds when the
        // magazine is emptied).
        let rounds = match spawns.shooter {
            Some(_) => spawns.directions.len(),
            // With no shooter, do not limit the scheduler iteration
            None => usize::MAX,
        };
        let schedule = spawns.schedule((&self.w, &self._mod));
        for (i, (instant, fx)) in schedule.iter().take(rounds).enumerate() {
            let direction = match spawns.directions.get(i) {
                Some(direction) => *direction,
                None => match spawns.directions.first() {
                    Some(direction) => *direction,
                    None => {
                        tracing::error!("No direction available in SpawnProjectiles");
                        return vec![];
                    }
                },
            };
            let spawn = SpawnProjectiles::from_spawns(&spawns, direction);
            self.schedule(*instant, Update::SpawnProjectile(spawn, *fx));
        }

        vec![]
    }

    fn spawn_projectile(
        &self,
        spawn: SpawnProjectile,
        fx: bool,
    ) -> Vec<(Listening, Vec<ToClient>)> {
        let projectile = {
            let world = self.world();
            let mod_ = world.mod_();
            projectile::Builder::new(&self.w, mod_, spawn.clone()).build()
        };

        // Shooter is easier to see during `shoot_visibility_duration`
        if let Some(shooter) = spawn.shooter {
            self.world_mut().individual_mut(shooter).shoot = Some(std::time::Instant::now());
        }

        let sound = fx.then(|| self._mod().pick_sound((spawn.weapon, spawn.shot)));
        let fx = sound.flatten().map(|sound| {
            let position = projectile.position();
            ToClient::Fx(fx::Fx::Audio(fx::Audio::PlayWithGeo(
                sound,
                position,
                fx::SoundBus::Fire,
            )))
        });

        self.insert_projectile(projectile, fx.into_iter().collect())
    }

    /// Insert `projectile` in world and broadcast it (with `messages`) to its region listeners
    fn insert_projectile(
        &self,
        projectile: Projectile,
        messages: Vec<ToClient>,
    ) -> Vec<(Listening, Vec<ToClient>)> {
        let i = self._ids.next_projectile_id();

        // Make both insert and update index at same clock to lock at the same time
        {
            let mut world = self.world_mut();
            let mut indexes = self.indexes_mut();
            let projectiles = world.projectiles_mut();

            projectiles.insert(i, projectile.clone());
            indexes.insert_projectile(i, &projectile);
        }

        // Broadcast the new projectile (TODO: normalize/refactor to not call loop manually ?)
        let region: WorldRegionIndex = projectile.region();
        let insert = oc_projectile::network::Projectile::Insert(i, projectile);
        let mut messages_ = vec![ToClient::Projectile(insert)];
        messages_.extend(messages);

        vec![(Listening::Regions(vec![region]), messages_)]
    }

    fn remove_projectile(&self, id: ProjectileId) -> Vec<(Listening, Vec<ToClient>)> {
        let projectile = {
            let mut world = self.world_mut();
            let mut indexes = self.indexes_mut();

            if let Some(projectile) = world.projectiles_mut().remove(&id) {
                indexes.remove_projectile(&id, &projectile);
                Some(projectile)
            } else {
                None
            }
        };

        if let Some(projectile) = projectile {
            let region: WorldRegionIndex = projectile.region();
            let insert = oc_projectile::network::Projectile::Forgot(id);
            let message = ToClient::Projectile(insert);
            vec![(Listening::Regions(vec![region]), vec![message])]
        } else {
            vec![]
        }
    }

    fn set_battle_phase(&self, phase: BattlePhase) -> Vec<(Listening, Vec<ToClient>)> {
        self.world_mut().set_phase(phase);
        vec![(Listening::Any, vec![ToClient::SetBattlePhase(phase)])]
    }

    fn request_fight(&self, side: Side) -> Vec<(Listening, Vec<ToClient>)> {
        *self.world_mut().fight.get_mut(side) = true;
        vec![(Listening::Any, vec![ToClient::FightRequested(side)])]
    }

    fn request_cease_fire(&self, side: Side) -> Vec<(Listening, Vec<ToClient>)> {
        *self.world_mut().cease_fire.get_mut(side) = true;
        vec![(Listening::Any, vec![ToClient::CeaseFireRequested(side)])]
    }

    fn update_flags(&self, flags: Flags) -> Vec<(Listening, Vec<ToClient>)> {
        self.world_mut().flags = flags.clone();
        vec![(Listening::Any, vec![ToClient::Flags(flags)])]
    }

    fn update_morale(&self, morale: Morale) -> Vec<(Listening, Vec<ToClient>)> {
        vec![(Listening::Any, vec![ToClient::Morale(morale)])]
    }

    fn update_elapsed(
        &self,
        elapsed: Duration,
        duration: Duration,
    ) -> Vec<(Listening, Vec<ToClient>)> {
        vec![(Listening::Any, vec![ToClient::Elapsed(elapsed, duration)])]
    }

    fn play_sound(
        &self,
        sound: SoundIndex,
        position: WorldVec3,
        region: WorldRegionIndex,
        bus: fx::SoundBus,
    ) -> Vec<(Listening, Vec<ToClient>)> {
        let fx = ToClient::Fx(fx::Fx::Audio(fx::Audio::PlayWithGeo(sound, position, bus)));
        vec![(Listening::Regions(vec![region]), vec![fx])]
    }
}

/// Update sides traces of opposite individuals according to (new) visibilities: seen (and
/// targetable) individuals lose their trace, lost ones become traces.
fn update_traces(
    world: &mut oc_world::World,
    individuals: &[(IndividualIndex, IndividualIndex, Visibility)],
) {
    let now = Instant::now();
    let mut seen: BySide<FxHashMap<IndividualIndex, WorldVec2>> = BySide::default();

    for (i1, i2, visibility) in individuals {
        if !visibility.visible {
            continue;
        }
        let target = world.individual(*i2);
        if !target.status.is_target() {
            continue;
        }
        let side = world.individual(*i1).side;
        seen[side].insert(*i2, target.position.into());
    }

    // Traces of individuals which can't be targeted anymore (like dead ones) are useless
    let individuals = &world.individuals;
    let is_target = |i| Some(individuals.at(i).status.is_target());
    for (side, seen) in seen.into_iter() {
        world.traces.get_mut(side).refresh(seen, is_target, now);
    }
}

#[cfg(test)]
mod tests {
    use ::tests::{individual::TestIndividual, world::TestWorld};
    use glam::Vec3;
    use oc_root::geo::Direction3;
    use oc_root::ids::Ids;
    use oc_root::side::Side;

    use super::*;
    use crate::state::State;

    const SHOOTER: IndividualIndex = IndividualIndex(0);

    #[test]
    fn test_by_region_groups() {
        // Given: 2 tiles in first region, 1 in last region
        let w = WorldConfig::new(100, 100)
            .with_region_width(10)
            .with_region_height(10);
        let last = WorldTileIndex(w.tiles_count() - 1);
        let tiles = vec![WorldTileIndex(0), last, WorldTileIndex(1)];
        let (first_region, last_region): (WorldRegionIndex, WorldRegionIndex) =
            (WorldTileIndex(0).into_(&w), last.into_(&w));
        assert_ne!(first_region, last_region);

        // When
        let mut grouped: Vec<(WorldRegionIndex, Vec<WorldTileIndex>)> =
            by_region(&w, tiles, |i| *i, ToClient::RemovedDecor)
                .into_iter()
                .map(|(filter, mut messages)| {
                    assert_eq!(messages.len(), 1);
                    let Some(ToClient::RemovedDecor(region, tiles)) = messages.pop() else {
                        panic!("RemovedDecor message expected")
                    };
                    assert!(matches!(filter, Listening::Regions(r) if r == vec![region]));
                    (region, tiles)
                })
                .collect();
        grouped.sort_by_key(|(region, _)| region.0);

        // Then
        assert_eq!(
            grouped,
            vec![
                (first_region, vec![WorldTileIndex(0), WorldTileIndex(1)]),
                (last_region, vec![last]),
            ]
        );
    }

    fn state() -> State<u64> {
        let w = WorldConfig::new(100, 100);
        let individual = TestIndividual::builder()
            .side(Side::A)
            .position(WorldVec3::new(50., 50., 0.))
            .build()
            .make(&w);
        let world = TestWorld::builder()
            .individuals(vec![individual])
            .build()
            .make(&w);
        let mod_ = world.mod_().clone();
        State::new(w, Ids::default(), mod_, world)
    }

    #[test]
    fn test_fire_set_shoot() {
        // Given
        let state = state();
        let mod_ = state._mod.clone();
        let weapon = mod_.weapon(oc_mod::weapons::WeaponIndex(0));
        let spawn = SpawnProjectile {
            weapon: weapon.index(),
            ammunition: weapon.ammunitions()[0].index(),
            shot: weapon.shots()[0].index(),
            from: WorldVec3::new(50., 50., 1.),
            direction: Direction3::new(Vec3::X),
            side: Side::A,
            shooter: Some(SHOOTER),
        };
        assert!(state.world().individual(SHOOTER).shoot.is_none());

        // When
        state.spawn_projectile(spawn, false);

        // Then
        let w = state.w.clone();
        assert!(state.world().individual(SHOOTER).shot_recently(&w));
    }

    #[test]
    fn test_shot_recently_expires() {
        // Given
        let state = state();
        let w = state.w.clone();
        let old = std::time::Instant::now() - w.shoot_visibility_duration().div_f32(w.speed()) * 2;
        state.world_mut().individual_mut(SHOOTER).shoot = Some(old);

        // Then
        assert!(!state.world().individual(SHOOTER).shot_recently(&w));
    }
}
