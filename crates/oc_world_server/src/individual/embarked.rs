use oc_projectile::fire::fire_directions;
use oc_root::inaccuracy::Inaccuracy;
use std::time::Duration;

use glam::Vec2;
use oc_individual::{
    Individual, IndividualIndex, Update,
    behavior::{Behavior, Intent, MovePath},
    order::Order,
    squad::{Squad, SquadIndex},
};
use oc_mod::{
    shell::ShellIndex,
    vehicle::{CrewRole, VehicleWeaponIndex},
};
use oc_physics::Force;
use oc_projectile::Projectile;
use oc_root::{
    geo::{WorldVec2, WorldVec3},
    opacity::FireOpacity,
    physics::Seconds,
    utils::Progress,
};
use oc_utils::d2::{AlmostEqual, Direction};
use oc_vehicle::{DESTINATION_TOLERANCE, Vehicle, VehicleIndex};

use super::{OtherUpdates, Processor, VehicleUpdates, vehicle_gun::FireTarget};
use crate::{runner, visibility::fire_opacity};

/// Driver translates the vehicle only when chassis is oriented to its destination with this
/// tolerance (radians). Otherwise, it rotates the chassis first.
const CHASSIS_ALIGNED_TOLERANCE: f32 = 0.05;
/// Vehicle speed factor (of its maximum speed) when move
const MOVE_SPEED_FACTOR: f32 = 0.7;
/// Vehicle speed factor (of its maximum speed) when sneaking
const SNEAK_SPEED_FACTOR: f32 = 0.5;
/// Gunner fires only when turret is oriented to its target with this tolerance (radians)
const TURRET_ALIGNED_TOLERANCE: f32 = 0.01;

/// Crew role which must execute `order` when squad leader is in a vehicle. None when order concerns
/// nobody in particular (idle).
pub fn crew_role(order: &Order) -> Option<CrewRole> {
    match order {
        Order::Idle => None,
        Order::MoveTo(_) | Order::MoveFastTo(_) | Order::SneakTo(_) => Some(CrewRole::Driver),
        Order::Engage(_)
        | Order::Suppress(_)
        | Order::Grenade(_)
        | Order::Smoke(_)
        | Order::Defend(_)
        | Order::Hide(_) => Some(CrewRole::Gunner),
    }
}

/// Who must execute the squad order when the squad leader is embarked in a vehicle
enum Holder {
    /// Squad member
    Member(IndividualIndex),
    /// Nobody in the vehicle can execute it
    Nobody,
}

impl Processor<'_> {
    /// Squad member which must execute (and accomplish) the current squad order. It is the squad
    /// leader, except when it is embarked in a vehicle: then it depends on the order (see
    /// [`crew_role`]). None if nobody can.
    pub fn squad_order_holder(&self, squad: &Squad) -> Option<IndividualIndex> {
        match self.holder(squad) {
            Holder::Member(i) => Some(i),
            Holder::Nobody => None,
        }
    }

    fn holder(&self, squad: &Squad) -> Holder {
        let leader = squad.leader();
        let Some((vehicle, _)) = self.world.individual(leader).embarked else {
            return Holder::Member(leader);
        };
        let Some(role) = squad.orders.first().and_then(crew_role) else {
            return Holder::Member(leader);
        };

        match self.crew_member(squad, vehicle, role) {
            Some(member) => Holder::Member(member),
            None => Holder::Nobody,
        }
    }

    /// Operational squad member embarked in `vehicle` with `role`
    fn crew_member(
        &self,
        squad: &Squad,
        vehicle: VehicleIndex,
        role: CrewRole,
    ) -> Option<IndividualIndex> {
        squad.members.iter().copied().find(|member| {
            let member = self.world.individual(*member);
            member.embarked == Some((vehicle, role)) && member.status.is_target()
        })
    }

    /// Squad leader is embarked in a vehicle: squad order is given to the crew member owning the
    /// matching role. If there is no such member, squad order is dropped.
    pub fn distribute_in_vehicle(
        &self,
        squad_i: SquadIndex,
        squad: &Squad,
    ) -> Vec<runner::update::Update> {
        let mut updates = vec![];

        let holder = match self.holder(squad) {
            Holder::Member(member) => Some(member),
            Holder::Nobody => {
                tracing::trace!(name="individual-step-distribute-vehicle-drop-order", i=?self.i, order=?squad.orders.first());
                let orders = squad.orders.iter().skip(1).cloned().collect();
                updates.extend([
                    runner::update::Update::UpdateSquad(
                        squad_i,
                        oc_individual::squad::Update::Accomplished,
                    ),
                    runner::update::Update::UpdateSquad(
                        squad_i,
                        oc_individual::squad::Update::SetOrders(orders),
                    ),
                ]);
                None
            }
        };

        for member_i in &squad.members {
            let member = self.world.individual(*member_i);

            // Dead individuals must keep no order
            if !member.status.is_target() {
                continue;
            }

            let orders = match (holder, squad.orders.first()) {
                (Some(holder), Some(order)) if holder == *member_i => vec![order.clone()],
                _ => vec![],
            };

            if member.orders != orders {
                updates.push(runner::update::Update::UpdateIndividual(
                    *member_i,
                    Update::SetOrders(orders),
                ));
            }
        }

        updates
    }

    /// Embarked individual doesn't move or fire by itself: it operates the vehicle according to
    /// its crew role and orders.
    pub fn embarked(
        &self,
        individual: &Individual,
        vehicle_i: VehicleIndex,
        role: CrewRole,
    ) -> Vec<runner::update::Update> {
        let mut updates = vec![];
        let direction = individual.gesture.direction();
        let vehicle = self.world.vehicle(vehicle_i);

        // Individual body stays idle in the vehicle. Driver intent holds the vehicle path.
        let intent = match (role, vehicle.destroyed) {
            (CrewRole::Driver, false) => self.driver_intent(individual, vehicle),
            _ => Intent::Idle(direction),
        };
        self.clear_individual(individual, &mut updates, intent.clone(), direction);

        // Crew of a destroyed vehicle can't operate it
        if vehicle.destroyed {
            return updates;
        }
        let (vehicle_updates, others) = match role {
            CrewRole::Driver => (self.drive(individual, vehicle, &intent), vec![]),
            CrewRole::Gunner => {
                let (mut vehicle_updates, others) = self.gun(individual, vehicle);
                // Without operational loader, the gunner loads the gun himself
                if !self.has_loader(vehicle_i) {
                    vehicle_updates.extend(self.load(vehicle));
                }
                (vehicle_updates, others)
            }
            CrewRole::Loader => (self.load(vehicle), vec![]),
            CrewRole::Commander | CrewRole::Operator => self.crew_gun(individual, vehicle, role),
            CrewRole::Passenger => (vec![], vec![]),
        };
        tracing::trace!(name="individual-step-embarked", i=?self.i, vehicle=?vehicle_i, role=?role, updates=?vehicle_updates, others=?others);

        updates.extend(
            vehicle_updates
                .into_iter()
                .map(|update| runner::update::Update::UpdateVehicle(vehicle_i, update)),
        );
        updates.extend(others);
        updates
    }

    /// True if an operational individual of the squad is the loader of `vehicle`
    fn has_loader(&self, vehicle: VehicleIndex) -> bool {
        let squad = self.world.squad(self.index.individual_squad(self.i));
        self.crew_member(squad, vehicle, CrewRole::Loader).is_some()
    }

    fn clear_individual(
        &self,
        individual: &Individual,
        updates: &mut Vec<runner::update::Update>,
        intent: Intent,
        direction: Direction,
    ) {
        if individual.intent != intent {
            updates.push(self.individual_update(Update::SetIntent(intent)));
        }
        let behavior = Behavior::Idle(direction);
        if individual.behavior != behavior {
            updates.push(self.individual_update(Update::SetBehavior(behavior)));
        }
        if !individual.forces.is_empty() {
            updates.push(self.individual_update(Update::SetForces(vec![])));
        }
    }

    fn individual_update(&self, update: Update) -> runner::update::Update {
        runner::update::Update::UpdateIndividual(self.i, update)
    }

    fn driver_intent(&self, individual: &Individual, vehicle: &Vehicle) -> Intent {
        let (target, intent): (WorldVec2, fn(WorldVec2, MovePath) -> Intent) =
            match individual.orders.first() {
                Some(Order::MoveTo(target)) => (*target, Intent::MoveTo),
                Some(Order::MoveFastTo(target)) => (*target, Intent::MoveFastTo),
                Some(Order::SneakTo(target)) => (*target, Intent::SneakTo),
                _ => return Intent::Idle(individual.gesture.direction()),
            };

        let position = WorldVec2::from(vehicle.position);
        let mut path = match individual.intent.path() {
            Some((current, path)) if current == target && !path.is_empty() => path.clone(),
            _ => self.vehicle_path(vehicle, position, target),
        };

        // Vehicle stops on each step before going to the next one
        while path.len() > 1 && path[0].almost_equal(position, DESTINATION_TOLERANCE) {
            path.remove(0);
        }

        intent(target, path)
    }

    /// Vehicle path from `from` to `target` bypassing obstacles. Straight line if there is no
    /// such path (vehicle will be stopped by obstacles).
    fn vehicle_path(&self, vehicle: &Vehicle, from: WorldVec2, target: WorldVec2) -> MovePath {
        let w = &self.world.w;
        let (width, length) = self.world.mod_.vehicle(vehicle.type_).size;
        let size = (width.pixels(w), length.pixels(w));
        self.world
            .vehicle_route(from, target, size)
            .unwrap_or_else(|| {
                tracing::debug!(name="individual-driver-no-vehicle-route", i=?self.i, from=?from, target=?target);
                MovePath(vec![target])
            })
    }

    fn drive(&self, individual: &Individual, vehicle: &Vehicle, intent: &Intent) -> VehicleUpdates {
        let type_ = self.world.mod_.vehicle(vehicle.type_);
        let step = intent.path().and_then(|(_, path)| path.first().copied());
        let (destination, factor) = match (individual.orders.first(), step) {
            (Some(Order::MoveTo(_)), Some(step)) => (Some(step), 1.0),
            (Some(Order::MoveFastTo(_)), Some(step)) => (Some(step), MOVE_SPEED_FACTOR),
            (Some(Order::SneakTo(_)), Some(step)) => (Some(step), SNEAK_SPEED_FACTOR),
            _ => (None, 0.0),
        };

        let (chassis_target, forces, destination) = match destination {
            None => (self.facing(), vec![], None),
            Some(destination) => {
                let from: Vec2 = WorldVec2::from(vehicle.position).into();
                let direction = Direction::from_points2d(from, destination.into());
                let chassis = vehicle.chassis_direction;
                let aligned = chassis.angle_to(&direction).abs() <= CHASSIS_ALIGNED_TOLERANCE;

                match aligned {
                    true => {
                        let direction3 = WorldVec3::new(direction.x, direction.y, 0.);
                        let force = Force::Translation(direction3, type_.speed * factor);
                        (Some(direction), vec![force], Some(destination))
                    }
                    false => (Some(direction), vec![], None),
                }
            }
        };

        let mut updates = vec![];

        if vehicle.chassis_target != chassis_target {
            updates.push(oc_vehicle::Update::SetChassisTarget(chassis_target));
        }
        if vehicle.destination != destination {
            updates.push(oc_vehicle::Update::SetDestination(destination));
        }
        if vehicle.forces != forces {
            updates.push(oc_vehicle::Update::SetForces(forces));
        }

        updates
    }

    /// Direction the vehicle chassis must face according to the squad current order (defend or
    /// hide orders are held by the gunner, but the driver orients the chassis to them).
    fn facing(&self) -> Option<Direction> {
        let squad = self.world.squad(self.index.individual_squad(self.i));
        match squad.orders.first() {
            Some(Order::Defend(direction) | Order::Hide(direction)) => Some(*direction),
            _ => None,
        }
    }

    /// Fire orders: rotate the turret to the target, aim when turret is on it, then fire.
    /// Aiming restarts when firing is no longer possible (turret moved away from target,
    /// gun not loaded, etc).
    /// Gun (coaxial machine gun) is used against infantry while it has rounds, cannon otherwise.
    fn gun(&self, individual: &Individual, vehicle: &Vehicle) -> (VehicleUpdates, OtherUpdates) {
        let mut updates = self.orient_turret(individual, vehicle);
        let mut others = vec![];

        let gun_engaged = match self.gunner_loaded_gun(vehicle) {
            Some(gun) => {
                let target = self.gunner_gun_target(individual, vehicle);
                // Reload/aim/fire...
                let (gun_updates, fired) = self.operate_gun(individual, vehicle, gun, target);
                updates.extend(gun_updates);
                others.extend(fired);
                target.is_some()
            }
            None => false,
        };

        if gun_engaged {
            // Gunner is busy with the gun: cannon aiming is lost
            updates.extend(self.reset_cannon_aim(vehicle));
        } else {
            // Else operate canon
            let (cannon_updates, fired) = self.operate_cannon(individual, vehicle);
            updates.extend(cannon_updates);
            others.extend(fired);
        }

        (updates, others)
    }

    /// Gunner gun (coaxial machine gun) index, if any and if it has rounds
    fn gunner_loaded_gun(&self, vehicle: &Vehicle) -> Option<VehicleWeaponIndex> {
        self.world
            .mod_
            .vehicle(vehicle.type_)
            .gun_of(CrewRole::Gunner)
            .map(|(i, _)| i)
            .filter(|i| vehicle.weapon(*i).is_some_and(|w| w.ammo.count() > 0))
    }

    /// Reset cannon aim progress (if any cannon and aiming started)
    fn reset_cannon_aim(&self, vehicle: &Vehicle) -> Option<oc_vehicle::Update> {
        vehicle
            .cannon()
            .filter(|(_, state)| !state.aim_progress.is_zero())
            .map(|(i, _)| oc_vehicle::Update::SetAimProgress(i, Progress::ZERO))
    }

    /// Cannon: aim at fire solution target (if any) and fire when aiming is done
    fn operate_cannon(
        &self,
        individual: &Individual,
        vehicle: &Vehicle,
    ) -> (VehicleUpdates, OtherUpdates) {
        let type_ = self.world.mod_.vehicle(vehicle.type_);
        let (Some((i, state)), Some((_, cannon))) = (vehicle.cannon(), type_.cannon()) else {
            return (vec![], vec![]);
        };

        let Some((target, shell)) = self.fire_solution(individual, vehicle) else {
            return (self.reset_cannon_aim(vehicle).into_iter().collect(), vec![]);
        };

        match self.aim(state.aim_progress, cannon.aim_duration) {
            Ok(()) => {
                let (mut updates, fired) = self.fire(individual, vehicle, target, shell);
                updates.push(oc_vehicle::Update::SetAimProgress(i, Progress::ZERO));
                (updates, fired)
            }
            Err(progress) => (
                vec![oc_vehicle::Update::SetAimProgress(i, progress)],
                vec![],
            ),
        }
    }

    /// Commander or operator (`role`) operates its gun (if any): fire on the squad suppress order
    /// position or, otherwise, on the nearest visible enemy infantry
    fn crew_gun(
        &self,
        individual: &Individual,
        vehicle: &Vehicle,
        role: CrewRole,
    ) -> (VehicleUpdates, OtherUpdates) {
        let type_ = self.world.mod_.vehicle(vehicle.type_);
        let Some((gun, _)) = type_.gun_of(role) else {
            return (vec![], vec![]);
        };
        let squad = self.world.squad(self.index.individual_squad(self.i));
        let target = match squad.orders.first() {
            Some(Order::Suppress(position)) => Some(FireTarget {
                position: *position,
                individual: None,
            }),
            _ => self.natural_target(vehicle, true).map(|i| FireTarget {
                position: match self.traced(individual, i) {
                    Some(trace) => trace.position,
                    None => WorldVec2::from(self.world.individual(i).position),
                },
                individual: Some(i),
            }),
        };

        self.operate_gun(individual, vehicle, gun, target)
    }

    /// Target of the gunner gun: the fire target (see [`Self::fire_target`]) when it is not an
    /// armored target (individual embarked in a vehicle) and the order allows to fire
    fn gunner_gun_target(&self, individual: &Individual, vehicle: &Vehicle) -> Option<FireTarget> {
        if let Some(order) = individual.orders.first() {
            if !order.vehicle_crew_gunner_gun_can_target() {
                return None;
            }
        }
        let target_individual = self.fire_target_individual(individual, vehicle);
        // Do not fire with gun on vehicle
        if target_individual.is_some_and(|i| self.world.is_embarked(i)) {
            return None;
        }

        Some(FireTarget {
            position: self.fire_target(individual, vehicle)?,
            individual: target_individual,
        })
    }

    /// Progress aiming (from `progress`, aiming during `duration`) during one tick. Ok when
    /// aiming is finished, Err with the new progress otherwise.
    pub(super) fn aim(&self, progress: Progress, duration: Seconds) -> Result<(), Progress> {
        let w = &self.world.w;
        let elapsed = w.individual_tick().period() * w.speed();
        let needed = progress.remaining(duration);

        match elapsed >= needed {
            true => Ok(()),
            false => Err(progress.advance(elapsed, duration)),
        }
    }

    /// Turret direction to reach the current target. When the vehicle moves, the direction is
    /// computed from the position the vehicle will reach at the next tick: so turret is still on
    /// the target when gunner checks it again. Without fire target (ex. no visible enemy), turret
    /// returns to the chassis axis (the chassis target when the chassis is rotating).
    fn turret_target(&self, individual: &Individual, vehicle: &Vehicle) -> Option<Direction> {
        let from: Vec2 = self.next_tick_position(vehicle).into();
        let toward = |to: WorldVec2| Direction::from_points2d(from, to.into());
        let chassis_axis = vehicle.chassis_target.unwrap_or(vehicle.chassis_direction);
        Some(
            self.fire_target(individual, vehicle)
                .map_or(chassis_axis, toward),
        )
    }

    /// Vehicle position at the next individual tick, according to its translation forces
    fn next_tick_position(&self, vehicle: &Vehicle) -> WorldVec2 {
        let w = &self.world.w;
        let elapsed = w.individual_tick().period() * w.speed();
        let position: Vec2 = WorldVec2::from(vehicle.position).into();
        let position = vehicle
            .forces
            .iter()
            .fold(position, |position, force| match force {
                Force::Translation(direction, speed) => {
                    let pixels = (*speed * elapsed).pixels(w);
                    position + Vec2::new(direction.x, direction.y) * pixels
                }
            });
        WorldVec2::new(position.x, position.y)
    }

    /// Position where the gun must fire: the current order target or, when the order doesn't
    /// concern fire (move, defend, hide, idle), the natural target (see `natural_target`)
    fn fire_target(&self, individual: &Individual, vehicle: &Vehicle) -> Option<WorldVec2> {
        match individual.orders.first() {
            Some(Order::Suppress(position) | Order::Grenade(position) | Order::Smoke(position)) => {
                Some(*position)
            }
            _ => self.fire_target_individual(individual, vehicle).map(|i| {
                match self.traced(individual, i) {
                    // Target lost: fire on its last known position
                    Some(trace) => trace.position,
                    None => WorldVec2::from(self.world.individual(i).position),
                }
            }),
        }
    }

    /// Trace of `target` (lost by individual side), if it is not seen anymore
    pub(super) fn traced(
        &self,
        individual: &Individual,
        target: IndividualIndex,
    ) -> Option<oc_world::trace::IndividualTrace> {
        self.world.traces[individual.side].get(target).copied()
    }

    /// Individual targeted by the gun: the engage order target or, when the order doesn't concern
    /// fire (move, defend, hide, idle), the natural target (see `natural_target`). Unlike
    /// infantry, a hiding vehicle engages visible enemies without distance limit.
    fn fire_target_individual(
        &self,
        individual: &Individual,
        vehicle: &Vehicle,
    ) -> Option<IndividualIndex> {
        match individual.orders.first() {
            Some(Order::Engage(target)) => Some(*target),
            Some(Order::Suppress(_) | Order::Grenade(_) | Order::Smoke(_)) => None,
            Some(
                Order::Defend(_)
                | Order::Hide(_)
                | Order::Idle
                | Order::MoveTo(_)
                | Order::MoveFastTo(_)
                | Order::SneakTo(_),
            )
            | None => self.natural_target(vehicle, false),
        }
    }

    /// Nearest operational enemy visible by at least one crew member of the vehicle. Only enemies
    /// not embarked in a vehicle when `infantry_only`. Otherwise, when the cannon has shells,
    /// enemy vehicles (their crew) come first: they are the main threat and only the cannon can
    /// harm them (infantry is engaged once no enemy vehicle is visible).
    fn natural_target(&self, vehicle: &Vehicle, infantry_only: bool) -> Option<IndividualIndex> {
        let vehicles_first = !infantry_only && vehicle.shells_count() > 0;
        // Lower is preferred: (infantry when vehicles come first, distance)
        let priority = |target: IndividualIndex| {
            let target_ = self.world.individual(target);
            let deferred = vehicles_first && !target_.is_embarked();
            (deferred, vehicle.position.distance(target_.position))
        };

        self.visible_enemies(vehicle)
            .filter(|target| !(infantry_only && self.world.is_embarked(*target)))
            .map(|target| (target, priority(target)))
            .min_by(|(_, a), (_, b)| a.0.cmp(&b.0).then(a.1.total_cmp(&b.1)))
            .map(|(target, _)| target)
    }

    /// Operational enemies visible by at least one operational crew member of `vehicle` (crew of
    /// the processed individual vehicle). An enemy may be yielded once per crew member seeing it.
    fn visible_enemies<'a>(
        &'a self,
        vehicle: &'a Vehicle,
    ) -> impl Iterator<Item = IndividualIndex> + 'a {
        let vehicle_i = self.world.individual(self.i).embarked.map(|(i, _)| i);
        let squad = self.world.squad(self.index.individual_squad(self.i));
        let is_crew = move |member: &Individual| {
            vehicle_i.is_some() && member.embarked.map(|(i, _)| i) == vehicle_i
        };
        let seen_by = |member: IndividualIndex| {
            self.world
                .visibilities
                .for_(member)
                .iter()
                .enumerate()
                .filter(|(_, visibility)| visibility.visible)
                .map(|(i, _)| IndividualIndex::from(i))
        };

        squad
            .members
            .iter()
            .copied()
            .filter(move |member| {
                let member = self.world.individual(*member);
                is_crew(member) && member.status.is_target()
            })
            .flat_map(seen_by)
            .filter(move |target| {
                let target = self.world.individual(*target);
                target.side != vehicle.side && target.status.is_target()
            })
    }

    /// Rotate the turret to the target
    fn orient_turret(&self, individual: &Individual, vehicle: &Vehicle) -> VehicleUpdates {
        if vehicle.turret_direction.is_none() {
            return vec![];
        }

        let target = self.turret_target(individual, vehicle);
        match vehicle.turret_target != target {
            true => vec![oc_vehicle::Update::SetTurretTarget(target)],
            false => vec![],
        }
    }

    /// Target position and shell to fire when the gun can fire (once aimed): fire target (suppress
    /// or engage order, or natural target), turret oriented to the target, gun loaded and
    /// compatible shell available.
    fn fire_solution(
        &self,
        individual: &Individual,
        vehicle: &Vehicle,
    ) -> Option<(WorldVec2, ShellIndex)> {
        if matches!(
            individual.orders.first(),
            Some(Order::Grenade(_) | Order::Smoke(_))
        ) {
            return None;
        }
        let target = self.fire_target(individual, vehicle)?;
        let turret = vehicle.turret_direction?;
        if !vehicle.loaded() {
            return None;
        }

        let from: Vec2 = WorldVec2::from(vehicle.position).into();
        let direction = Direction::from_points2d(from, target.into());
        if turret.angle_to(&direction).abs() > TURRET_ALIGNED_TOLERANCE {
            return None;
        }

        let armored = self
            .fire_target_individual(individual, vehicle)
            .is_some_and(|i| self.world.is_embarked(i));
        let shell = self.pick_shell(vehicle, armored)?;

        Some((target, shell))
    }

    /// Available compatible shell the most suitable for the target: the most penetrating one
    /// against an `armored` target, the most killing one otherwise
    fn pick_shell(&self, vehicle: &Vehicle, armored: bool) -> Option<ShellIndex> {
        let type_ = self.world.mod_.vehicle(vehicle.type_);
        let score = |shell: ShellIndex| {
            let shell = self.world.mod_.shell(shell);
            match armored {
                true => shell.penetration_force,
                false => shell.kill_rayon.0,
            }
        };

        let (_, cannon) = type_.cannon()?;
        vehicle
            .shells()
            .iter()
            .filter(|(shell, count)| *count > 0 && cannon.compatible_shell.contains(shell))
            .map(|(shell, _)| *shell)
            .max_by(|a, b| score(*a).total_cmp(&score(*b)))
    }

    /// Fire `shell` to `target`: consume the shell, empty the gun, spawn the shell projectile and
    /// play the vehicle gun shot sound. Shell direction deviates from the target according to
    /// [`Self::shell_inaccuracy`].
    fn fire(
        &self,
        individual: &Individual,
        vehicle: &Vehicle,
        target: WorldVec2,
        shell: ShellIndex,
    ) -> (VehicleUpdates, OtherUpdates) {
        let w = &self.world.w;
        let shells = vehicle
            .shells()
            .iter()
            .map(|(shell_, count)| match *shell_ == shell {
                true => (*shell_, count.saturating_sub(1)),
                false => (*shell_, *count),
            })
            .collect();

        let type_ = self.world.mod_.vehicle(vehicle.type_);
        let from = vehicle.gun_point(&self.world.w, &self.world.mod_);
        let target = target.extend(self.ground_z(target));
        let velocity = self.world.mod_.shell(shell).inner().velocity;
        // Lost target (only its trace is known) movement can't be anticipated
        let target_individual = self
            .fire_target_individual(individual, vehicle)
            .filter(|i| self.traced(individual, *i).is_none())
            .map(|i| self.world.individual(i));
        let target = match target_individual {
            Some(target_) => {
                // Anticipate movement if any
                self.anticipate(individual, target_, from, target, velocity, Duration::ZERO)
            }
            None => target,
        };
        let target_vehicle = target_individual.and_then(|i| i.embarked.map(|(v, _)| v));
        let opacity = self.fire_opacity(from, target, target_vehicle);
        // Opacity makes the gunner aim at a perceived target, it doesn't change the fire spread
        let directions = fire_directions(
            w,
            from,
            target,
            opacity,
            self.shell_inaccuracy(individual, vehicle),
            Inaccuracy::ZERO,
            1,
            |xy| self.ground_z(xy),
        );
        let direction = WorldVec3::from(directions[0]);
        let forces = vec![Force::Translation(direction, velocity)];
        let projectile = Projectile::Shell(oc_projectile::shell::Shell::new(
            shell,
            from,
            vehicle.side,
            forces,
            Some(self.i),
            None,
            w,
        ));
        tracing::debug!(name="individual-step-embarked-fire", i=?self.i, from=?from, target=?target, shell=?shell);

        let mut others = vec![runner::update::Update::InsertProjectile(projectile)];
        if let Some(sound) = type_.cannon().and_then(|(_, c)| c.pick_fire_sound()) {
            others.push(runner::update::Update::PlaySoundWithGeo(
                sound,
                from,
                individual.region(),
                oc_physics::fx::SoundBus::Fire,
            ));
        }

        let i = vehicle.cannon().map(|(i, _)| i).unwrap_or_default();
        (
            vec![
                oc_vehicle::Update::SetReloadProgress(i, Progress::ZERO),
                oc_vehicle::Update::SetAmmo(i, oc_vehicle::Ammo::Shells(shells)),
            ],
            others,
        )
    }

    /// Opacity between the gun (`from`) and the fire `target` (see [`fire_opacity`]), ignoring the
    /// vehicle itself and the `target_vehicle` (if any). When there is a `target_vehicle`, obstacles near the
    /// target are ignored too (see [`fire_opacity`]).
    pub(super) fn fire_opacity(
        &self,
        from: WorldVec3,
        target: WorldVec3,
        target_vehicle: Option<VehicleIndex>,
    ) -> FireOpacity {
        let w = &self.world.w;
        let ignore = [
            self.world.individual(self.i).embarked.map(|(v, _)| v),
            target_vehicle,
        ];
        let at = self.path_objects(&ignore);
        let modifier = oc_lov::Modifier::Point;
        fire_opacity(w, at, from, target, modifier, target_vehicle.is_some())
    }

    /// Shell fire inaccuracy (degrees), like individual fire: base inaccuracy plus gunner
    /// experience, vehicle gun and vehicle movement. Gunner suppression is not part of it: vehicle
    /// protects its crew against suppression. Target opacity is not part of it: it makes an aim
    /// error instead (see [`oc_projectile::fire::perceived_target`]).
    pub fn shell_inaccuracy(&self, gunner: &Individual, vehicle: &Vehicle) -> Inaccuracy {
        let w = &self.world.w;
        let type_ = self.world.mod_.vehicle(vehicle.type_);
        let gun_inaccuracy = type_
            .cannon()
            .map(|(_, c)| c.inaccuracy)
            .unwrap_or(Inaccuracy::ZERO);
        let factors = vehicle.inaccuracy_factors(w, gunner.xp_inaccuracy(w), gun_inaccuracy);
        tracing::trace!(name="individual-processor-shell-inaccuracy", i=?self.i, factors=?factors);
        oc_root::inaccuracy::spread(&factors)
    }

    /// Loader always loads the cannon when it is not loaded
    fn load(&self, vehicle: &Vehicle) -> VehicleUpdates {
        let type_ = self.world.mod_.vehicle(vehicle.type_);
        let (Some((i, state)), Some((_, cannon))) = (vehicle.cannon(), type_.cannon()) else {
            return vec![];
        };
        if state.loaded() {
            return vec![];
        }

        let w = &self.world.w;
        let elapsed = w.individual_tick().period() * w.speed();
        let progress = state
            .reload_progress
            .advance(elapsed, cannon.reload_duration);

        vec![oc_vehicle::Update::SetReloadProgress(i, progress)]
    }
}

#[cfg(test)]
mod tests {
    use ::tests::{individual::TestIndividual, squad::TestSquad, world::TestWorld};
    use oc_individual::{Individual, squad::Squad};
    use oc_mod::illustration::IllustrationIndex;
    use oc_projectile::spawn::SpawnProjectiles;
    use oc_root::{
        WorldConfig,
        opacity::CumulatedOpacity,
        physics::{Meters, MetersSeconds},
        side::Side,
    };
    use oc_world::{World, visibility::Visibility};

    use super::*;
    use crate::index::Indexes;

    const VEHICLE: VehicleIndex = VehicleIndex(0);
    /// Speed of mods/tests1 "Tank1"
    const TANK_SPEED: MetersSeconds = MetersSeconds(5.0);

    /// Config without shell fire inaccuracy (Tank1 gun inaccuracy is zero too): shells go straight
    /// to their target
    fn w() -> WorldConfig {
        inaccurate_w()
            .with_base_inaccuracy(Inaccuracy::ZERO)
            .with_vehicle_moving_inaccuracy(Inaccuracy::ZERO)
            .with_opacity_aim_error(0.)
    }

    /// Config with default inaccuracy values
    fn inaccurate_w() -> WorldConfig {
        WorldConfig::new(100, 100)
    }

    fn tank(w: &WorldConfig, chassis: Direction) -> Vehicle {
        vehicle_named(w, "Tank1", chassis)
    }

    /// mods/tests1 "MgTank1": Tank1 with a "VehicleMg" (magazine of 5 rounds, 10 rounds of
    /// stock, burst of 3, aim and reload 1 second) for gunner (weapon 1), operator (2) and
    /// commander (3)
    fn mg_tank(w: &WorldConfig, chassis: Direction) -> Vehicle {
        vehicle_named(w, "MgTank1", chassis)
    }

    fn vehicle_named(w: &WorldConfig, name: &str, chassis: Direction) -> Vehicle {
        let mod_ = TestWorld::builder().build().make(w).mod_;
        Vehicle::new(
            &mod_,
            Side::A,
            mod_.vehicle_from_name(name).unwrap().index(),
            IllustrationIndex(0),
            WorldVec3::new(250., 250., 0.),
            vec![],
            chassis,
            Some(chassis),
        )
    }

    /// World with a squad embarked in `vehicle` (with `crew` roles, first is the leader) plus
    /// `others` individuals (each in its own squad)
    fn tank_world(
        w: &WorldConfig,
        vehicle: Vehicle,
        crew: &[(CrewRole, Vec<Order>)],
        squad_orders: Vec<Order>,
        others: Vec<Individual>,
    ) -> World {
        let mut individuals: Vec<Individual> = crew
            .iter()
            .map(|(role, orders)| {
                let mut individual = TestIndividual::builder()
                    .position(vehicle.position)
                    .build()
                    .make(w)
                    .with_embarked(Some((VEHICLE, *role)));
                individual.orders = orders.clone();
                individual
            })
            .collect();
        let crew_squad = TestSquad::builder()
            .members((0..crew.len()).map(|i| IndividualIndex(i as u64)).collect())
            .orders(squad_orders)
            .build()
            .make();
        let mut squads: Vec<Squad> = vec![crew_squad];
        for other in others {
            let i = IndividualIndex(individuals.len() as u64);
            squads.push(TestSquad::builder().members(vec![i]).build().make());
            individuals.push(other);
        }

        TestWorld::builder()
            .individuals(individuals)
            .squads(squads)
            .vehicles(vec![vehicle])
            .build()
            .make(w)
    }

    fn step(world: &World, i: u64) -> Vec<runner::update::Update> {
        let indexes = Indexes::new(world, &world.w);
        Processor::new(world, &indexes, IndividualIndex(i)).step()
    }

    fn set_orders(i: u64, orders: Vec<Order>) -> runner::update::Update {
        runner::update::Update::UpdateIndividual(IndividualIndex(i), Update::SetOrders(orders))
    }

    fn vehicle_update(update: oc_vehicle::Update) -> runner::update::Update {
        runner::update::Update::UpdateVehicle(VEHICLE, update)
    }

    fn has_orders_update(updates: &[runner::update::Update], i: u64) -> bool {
        updates.iter().any(|u| {
            matches!(u, runner::update::Update::UpdateIndividual(i_, Update::SetOrders(_)) if i_.0 == i)
        })
    }

    #[test]
    fn leader_in_vehicle_gives_move_order_to_driver() {
        // Given
        let w = w();
        let order = Order::MoveTo(WorldVec2::new(250., 400.));
        let crew = [
            (CrewRole::Commander, vec![]),
            (CrewRole::Driver, vec![]),
            (CrewRole::Gunner, vec![]),
        ];
        let world = tank_world(
            &w,
            tank(&w, Direction::SOUTH),
            &crew,
            vec![order.clone()],
            vec![],
        );

        // When
        let updates = step(&world, 0);

        // Then: only driver receive the order
        assert!(updates.contains(&set_orders(1, vec![order])));
        assert!(!has_orders_update(&updates, 0));
        assert!(!has_orders_update(&updates, 2));
    }

    #[test]
    fn leader_in_vehicle_gives_fire_orders_to_gunner() {
        let w = w();
        let crew = [
            (CrewRole::Commander, vec![]),
            (CrewRole::Driver, vec![]),
            (CrewRole::Gunner, vec![]),
        ];

        for order in [
            Order::Defend(Direction::EST),
            Order::Hide(Direction::EST),
            Order::Suppress(WorldVec2::new(400., 250.)),
            Order::Grenade(WorldVec2::new(400., 250.)),
            Order::Smoke(WorldVec2::new(400., 250.)),
        ] {
            // Given
            let world = tank_world(
                &w,
                tank(&w, Direction::SOUTH),
                &crew,
                vec![order.clone()],
                vec![],
            );

            // When
            let updates = step(&world, 0);

            // Then
            assert!(updates.contains(&set_orders(2, vec![order])));
            assert!(!has_orders_update(&updates, 0));
            assert!(!has_orders_update(&updates, 1));
        }
    }

    #[test]
    fn leader_in_vehicle_drops_order_without_crew_for_it() {
        // Given: no driver
        let w = w();
        let crew = [(CrewRole::Commander, vec![]), (CrewRole::Gunner, vec![])];
        let orders = vec![
            Order::MoveTo(WorldVec2::new(250., 400.)),
            Order::Defend(Direction::EST),
        ];
        let world = tank_world(&w, tank(&w, Direction::SOUTH), &crew, orders, vec![]);

        // When
        let updates = step(&world, 0);

        // Then: move order dropped
        assert!(updates.contains(&runner::update::Update::UpdateSquad(
            SquadIndex(0),
            oc_individual::squad::Update::SetOrders(vec![Order::Defend(Direction::EST)]),
        )));
        assert!(!has_orders_update(&updates, 1));
    }

    #[test]
    fn driver_rotates_chassis_before_moving() {
        // Given: tank facing est, driver ordered to move south
        let w = w();
        let crew = [
            (CrewRole::Commander, vec![]),
            (
                CrewRole::Driver,
                vec![Order::MoveTo(WorldVec2::new(250., 400.))],
            ),
        ];
        let world = tank_world(&w, tank(&w, Direction::EST), &crew, vec![], vec![]);

        // When
        let updates = step(&world, 1);

        // Then: chassis rotate to south, without translation
        assert!(
            updates.contains(&vehicle_update(oc_vehicle::Update::SetChassisTarget(Some(
                Direction::SOUTH
            ))))
        );
        assert!(!updates.iter().any(|u| matches!(
            u,
            runner::update::Update::UpdateVehicle(_, oc_vehicle::Update::SetForces(_))
        )));
        // Driver individual itself doesn't move
        assert!(!updates.iter().any(|u| matches!(
            u,
            runner::update::Update::UpdateIndividual(_, Update::SetForces(f)) if !f.is_empty()
        )));
    }

    #[test]
    fn driver_rotates_chassis_to_squad_defend_or_hide_direction() {
        // Given: tank facing est, squad ordered to defend/hide to south (held by the gunner)
        let w = w();
        for order in [
            Order::Defend(Direction::SOUTH),
            Order::Hide(Direction::SOUTH),
        ] {
            let crew = [
                (CrewRole::Commander, vec![]),
                (CrewRole::Driver, vec![]),
                (CrewRole::Gunner, vec![order.clone()]),
            ];
            let world = tank_world(&w, tank(&w, Direction::EST), &crew, vec![order], vec![]);

            // When
            let updates = step(&world, 1);

            // Then: chassis rotate to south, without translation
            assert!(
                updates.contains(&vehicle_update(oc_vehicle::Update::SetChassisTarget(Some(
                    Direction::SOUTH
                ))))
            );
            assert!(!updates.iter().any(|u| matches!(
                u,
                runner::update::Update::UpdateVehicle(_, oc_vehicle::Update::SetForces(f)) if !f.is_empty()
            )));
        }
    }

    #[test]
    fn driver_moves_when_chassis_oriented() {
        // Given: tank facing south, driver ordered to move south
        let w = w();
        let destination = WorldVec2::new(250., 400.);
        let crew = [
            (CrewRole::Commander, vec![]),
            (CrewRole::Driver, vec![Order::MoveTo(destination)]),
        ];
        let world = tank_world(&w, tank(&w, Direction::SOUTH), &crew, vec![], vec![]);

        // When
        let updates = step(&world, 1);

        // Then
        let force = Force::Translation(WorldVec3::new(0., 1., 0.), TANK_SPEED);
        assert!(updates.contains(&vehicle_update(oc_vehicle::Update::SetForces(vec![force]))));
        assert!(
            updates.contains(&vehicle_update(oc_vehicle::Update::SetDestination(Some(
                destination
            ))))
        );
    }

    #[test]
    fn driver_bypasses_tiles_denying_vehicles() {
        // Given: tank (tile 50,50) facing south, driver ordered to move south (tile 50,80), a
        // "BigRock" (denies vehicles) wall across on tiles row 65, from column 35 to 65
        let w = w();
        let destination = WorldVec2::new(252.5, 402.5);
        let crew = [
            (CrewRole::Commander, vec![]),
            (CrewRole::Driver, vec![Order::MoveTo(destination)]),
        ];
        let mut vehicle = tank(&w, Direction::SOUTH);
        vehicle.position = WorldVec3::new(252.5, 252.5, 0.);
        let mut world = tank_world(&w, vehicle, &crew, vec![], vec![]);
        let rock = world.mod_.nature_index("BigRock").unwrap();
        let allow = world.mod_.nature(rock).traversability.clone();
        for x in 35..=65 {
            let i = oc_geo::tile::WorldTileIndex(65 * w.world_width() + x);
            world.tiles[i.0 as usize] = oc_world::tile::Tile::new(i, rock, 0, allow.clone());
        }

        // When
        let updates = step(&world, 1);

        // Then: driver intent holds a path going around the wall, vehicle goes to its first step
        let path = updates.iter().find_map(|u| match u {
            runner::update::Update::UpdateIndividual(
                i,
                Update::SetIntent(Intent::MoveTo(t, p)),
            ) if i.0 == 1 && *t == destination => Some(p.clone()),
            _ => None,
        });
        let path = path.expect("driver move intent");
        assert!(path.len() > 1, "{path:?}");
        assert_eq!(path.last(), Some(&destination));
        let first = path[0];
        assert!(first.x < 175. || first.x > 330., "{path:?}");
        assert!(
            updates.contains(&vehicle_update(oc_vehicle::Update::SetChassisTarget(Some(
                Direction::from_points2d(Vec2::new(252.5, 252.5), first.into())
            ))))
        );
    }

    #[test]
    fn driver_stops_vehicle_without_move_order() {
        // Given: moving tank, driver without order
        let w = w();
        let mut vehicle = tank(&w, Direction::SOUTH);
        vehicle.forces = vec![Force::Translation(WorldVec3::new(0., 1., 0.), TANK_SPEED)];
        let crew = [(CrewRole::Commander, vec![]), (CrewRole::Driver, vec![])];
        let world = tank_world(&w, vehicle, &crew, vec![], vec![]);

        // When
        let updates = step(&world, 1);

        // Then
        assert!(updates.contains(&vehicle_update(oc_vehicle::Update::SetForces(vec![]))));
    }

    #[test]
    fn driver_accomplishes_squad_move_order() {
        // Given: vehicle reached the squad move order position
        let w = w();
        let order = Order::MoveTo(WorldVec2::new(250., 250.));
        let crew = [
            (CrewRole::Commander, vec![]),
            (CrewRole::Driver, vec![order.clone()]),
        ];
        let world = tank_world(&w, tank(&w, Direction::SOUTH), &crew, vec![order], vec![]);

        // When
        let updates = step(&world, 1);

        // Then: squad order is finished
        assert!(updates.contains(&runner::update::Update::UpdateSquad(
            SquadIndex(0),
            oc_individual::squad::Update::SetOrders(vec![]),
        )));
    }

    #[test]
    fn driver_accomplishes_squad_move_order_when_vehicle_stopped_near_destination() {
        // Given: vehicle stopped near (within its destination tolerance, but farther than the
        // individual position tolerance) the squad move order position
        let w = w();
        let order = Order::MoveTo(WorldVec2::new(
            250.,
            250. + oc_vehicle::DESTINATION_TOLERANCE - 0.5,
        ));
        let crew = [
            (CrewRole::Commander, vec![]),
            (CrewRole::Driver, vec![order.clone()]),
        ];
        let world = tank_world(&w, tank(&w, Direction::SOUTH), &crew, vec![order], vec![]);

        // When
        let updates = step(&world, 1);

        // Then: individual and squad orders are finished
        assert!(updates.contains(&runner::update::Update::UpdateIndividual(
            IndividualIndex(1),
            Update::Accomplished,
        )));
        assert!(updates.contains(&runner::update::Update::UpdateSquad(
            SquadIndex(0),
            oc_individual::squad::Update::SetOrders(vec![]),
        )));
    }

    #[test]
    fn gunner_rotates_turret_to_engaged_target() {
        // Given: turret facing est, enemy at south
        let w = w();
        let enemy = TestIndividual::builder()
            .side(Side::B)
            .position(WorldVec3::new(250., 400., 0.))
            .build()
            .make(&w);
        let crew = [
            (CrewRole::Commander, vec![]),
            (CrewRole::Gunner, vec![Order::Engage(IndividualIndex(2))]),
        ];
        let world = tank_world(&w, tank(&w, Direction::EST), &crew, vec![], vec![enemy]);

        // When
        let updates = step(&world, 1);

        // Then
        assert!(
            updates.contains(&vehicle_update(oc_vehicle::Update::SetTurretTarget(Some(
                Direction::SOUTH
            ))))
        );
    }

    /// Tank facing south, loaded, half aimed, with 2 shells of mods/tests1 "5/38 shell"
    /// (compatible with "Tank1"), gunner ordered to suppress `target`. mods/tests1 "Tank1" aim
    /// duration is 2 seconds (so, a tick of one second finishes aiming).
    fn firing_world(w: &WorldConfig, vehicle: impl FnOnce(Vehicle) -> Vehicle) -> World {
        let mod_ = TestWorld::builder().build().make(w).mod_;
        let shell = mod_.shell_from_name("5/38 shell").unwrap().index();
        let mut tank = tank(w, Direction::SOUTH).with_shells(vec![(shell, 2)]);
        tank.weapons[0].aim_progress = Progress(0.5);
        let vehicle = vehicle(tank);
        let crew = [
            (CrewRole::Commander, vec![]),
            (
                CrewRole::Gunner,
                vec![Order::Suppress(WorldVec2::new(250., 400.))],
            ),
        ];
        tank_world(w, vehicle, &crew, vec![], vec![])
    }

    /// Shell projectile spawned by `updates`
    fn shell_fired(updates: &[runner::update::Update]) -> Option<oc_projectile::shell::Shell> {
        updates.iter().find_map(|u| match u {
            runner::update::Update::InsertProjectile(Projectile::Shell(shell)) => {
                Some(shell.clone())
            }
            _ => None,
        })
    }

    fn aim_progress(updates: &[runner::update::Update]) -> Option<Progress> {
        updates.iter().find_map(|u| match u {
            runner::update::Update::UpdateVehicle(_, oc_vehicle::Update::SetAimProgress(_, p)) => {
                Some(*p)
            }
            _ => None,
        })
    }

    #[test]
    fn gunner_aims_before_firing() {
        // Given: turret on target, aiming not started
        let w = w();
        let world = firing_world(&w, |mut vehicle| {
            vehicle.weapons[0].aim_progress = Progress::ZERO;
            vehicle
        });

        // When: one second
        let updates = step(&world, 1);

        // Then: half aimed (2 seconds aim duration), not fired
        assert_eq!(shell_fired(&updates), None);
        assert!((aim_progress(&updates).unwrap().0 - 0.5).abs() < 1e-4);
    }

    #[test]
    fn gunner_aiming_restarts_when_turret_leaves_target() {
        // Given: half aimed, but turret no more on target
        let w = w();
        let world = firing_world(&w, |mut vehicle| {
            vehicle.turret_direction = Some(Direction::EST);
            vehicle
        });

        // When
        let updates = step(&world, 1);

        // Then
        assert_eq!(aim_progress(&updates), Some(Progress::ZERO));
    }

    #[test]
    fn gunner_fires_when_turret_on_target() {
        // Given
        let w = w();
        let world = firing_world(&w, |vehicle| vehicle);
        let shell = world.vehicle(VEHICLE).shells()[0].0;

        // When
        let updates = step(&world, 1);

        // Then: shell fired from the tank toward the target, gun emptied, aiming restarts, shell
        // consumed
        assert_eq!(aim_progress(&updates), Some(Progress::ZERO));
        let fired = shell_fired(&updates).unwrap();
        let from = world.vehicle(VEHICLE).position;
        assert_eq!(fired.shell, shell);
        assert_eq!((fired.position.x, fired.position.y), (from.x, from.y));
        let [Force::Translation(direction, _)] = fired.forces.as_slice() else {
            panic!("Shell must have one translation force");
        };
        let expected = (Vec2::new(250., 400.) - Vec2::new(from.x, from.y)).normalize();
        let direction = Vec2::new(direction.x, direction.y).normalize();
        assert!(direction.distance(expected) < 1e-4);
        assert!(
            updates.contains(&vehicle_update(oc_vehicle::Update::SetReloadProgress(
                VehicleWeaponIndex(0),
                Progress::ZERO
            )))
        );
        assert!(
            updates.contains(&vehicle_update(oc_vehicle::Update::SetAmmo(
                VehicleWeaponIndex(0),
                oc_vehicle::Ammo::Shells(vec![(shell, 1)])
            )))
        );
    }

    #[test]
    fn gunner_does_not_fire_when_turret_not_on_target() {
        let w = w();
        let world = firing_world(&w, |mut vehicle| {
            vehicle.turret_direction = Some(Direction::EST);
            vehicle
        });

        let updates = step(&world, 1);

        assert_eq!(shell_fired(&updates), None);
    }

    #[test]
    fn gunner_does_not_fire_when_gun_not_loaded() {
        let w = w();
        let world = firing_world(&w, |vehicle| vehicle.with_reload_progress(Progress(0.5)));

        let updates = step(&world, 1);

        assert_eq!(shell_fired(&updates), None);
    }

    #[test]
    fn gunner_does_not_fire_without_shells() {
        let w = w();
        let world = firing_world(&w, |mut vehicle| {
            vehicle.weapons[0].ammo = oc_vehicle::Ammo::Shells(vec![(vehicle.shells()[0].0, 0)]);
            vehicle
        });

        let updates = step(&world, 1);

        assert_eq!(shell_fired(&updates), None);
    }

    #[test]
    fn loader_loads_gun() {
        // Given: gun not loaded (mods/tests1 "Tank1" reload duration is 6 seconds)
        let w = w();
        let vehicle = tank(&w, Direction::SOUTH).with_reload_progress(Progress::ZERO);
        let crew = [(CrewRole::Commander, vec![]), (CrewRole::Loader, vec![])];
        let world = tank_world(&w, vehicle, &crew, vec![], vec![]);

        // When
        let updates = step(&world, 1);

        // Then: one second of loading
        let progress = updates.iter().find_map(|u| match u {
            runner::update::Update::UpdateVehicle(
                _,
                oc_vehicle::Update::SetReloadProgress(_, p),
            ) => Some(*p),
            _ => None,
        });
        assert!((progress.unwrap().0 - 1. / 6.).abs() < 1e-4);
    }

    fn reload_progress(updates: &[runner::update::Update]) -> Option<Progress> {
        updates.iter().find_map(|u| match u {
            runner::update::Update::UpdateVehicle(
                _,
                oc_vehicle::Update::SetReloadProgress(_, p),
            ) => Some(*p),
            _ => None,
        })
    }

    #[test]
    fn gunner_loads_gun_without_loader() {
        // Given: gun not loaded, no loader in the crew
        let w = w();
        let vehicle = tank(&w, Direction::SOUTH).with_reload_progress(Progress::ZERO);
        let crew = [(CrewRole::Commander, vec![]), (CrewRole::Gunner, vec![])];
        let world = tank_world(&w, vehicle, &crew, vec![], vec![]);

        // When
        let updates = step(&world, 1);

        // Then: one second of loading
        assert!((reload_progress(&updates).unwrap().0 - 1. / 6.).abs() < 1e-4);
    }

    #[test]
    fn gunner_does_not_load_gun_with_loader() {
        // Given: gun not loaded, loader in the crew
        let w = w();
        let vehicle = tank(&w, Direction::SOUTH).with_reload_progress(Progress::ZERO);
        let crew = [
            (CrewRole::Commander, vec![]),
            (CrewRole::Gunner, vec![]),
            (CrewRole::Loader, vec![]),
        ];
        let world = tank_world(&w, vehicle, &crew, vec![], vec![]);

        // When
        let updates = step(&world, 1);

        // Then
        assert_eq!(reload_progress(&updates), None);
    }

    #[test]
    fn loader_does_nothing_when_loaded() {
        let w = w();
        let crew = [(CrewRole::Commander, vec![]), (CrewRole::Loader, vec![])];
        let world = tank_world(&w, tank(&w, Direction::SOUTH), &crew, vec![], vec![]);

        let updates = step(&world, 1);

        assert!(
            !updates
                .iter()
                .any(|u| matches!(u, runner::update::Update::UpdateVehicle(..)))
        );
    }

    /// Crew (commander, driver, gunner) of `vehicle` with given gunner orders, and a side B enemy
    /// (`ENEMY`) at `enemy` position, visible by the commander when `visible`.
    fn natural_target_world(
        w: &WorldConfig,
        vehicle: Vehicle,
        gunner_orders: Vec<Order>,
        enemy: WorldVec3,
        visible: bool,
    ) -> World {
        let enemy = TestIndividual::builder()
            .side(Side::B)
            .position(enemy)
            .build()
            .make(w);
        let crew = [
            (CrewRole::Commander, vec![]),
            (CrewRole::Driver, vec![]),
            (CrewRole::Gunner, gunner_orders),
        ];
        let mut world = tank_world(w, vehicle, &crew, vec![], vec![enemy]);
        let count = world.individuals().len();
        let mut visibilities = vec![vec![Visibility::default(); count]; count];
        if visible {
            visibilities[0][ENEMY.0 as usize] = visible_visibility();
        }
        *world.visibilities.values_mut() = visibilities;
        world
    }

    const GUNNER: u64 = 2;
    const ENEMY: IndividualIndex = IndividualIndex(3);

    #[cfg(not(feature = "debug"))]
    fn visible_visibility() -> Visibility {
        Visibility::new(true, CumulatedOpacity(0.))
    }

    #[cfg(feature = "debug")]
    fn visible_visibility() -> Visibility {
        Visibility::new(true, CumulatedOpacity(0.), vec![])
    }

    fn turret_target(updates: &[runner::update::Update]) -> Option<Option<Direction>> {
        updates.iter().find_map(|u| match u {
            runner::update::Update::UpdateVehicle(_, oc_vehicle::Update::SetTurretTarget(d)) => {
                Some(*d)
            }
            _ => None,
        })
    }

    #[test]
    fn gunner_rotates_turret_to_visible_enemy_without_fire_order() {
        // Given: turret facing est, enemy at south visible by the commander, gunner without order
        let w = w();
        let world = natural_target_world(
            &w,
            tank(&w, Direction::EST),
            vec![],
            WorldVec3::new(250., 400., 0.),
            true,
        );

        // When
        let updates = step(&world, GUNNER);

        // Then
        assert_eq!(turret_target(&updates), Some(Some(Direction::SOUTH)));
    }

    /// [`natural_target_world`] with `ENEMY` infantry at south (near) and, visible by the
    /// commander too, an enemy tank (crew member `ENEMY_TANK_CREW`) at est (far)
    fn infantry_and_tank_world(w: &WorldConfig, vehicle: Vehicle) -> World {
        let mut world =
            natural_target_world(w, vehicle, vec![], WorldVec3::new(250., 300., 0.), true);
        let position = WorldVec3::new(450., 250., 0.);
        let mut enemy_tank = tank(w, Direction::WEST);
        enemy_tank.side = Side::B;
        enemy_tank.position = position;
        world.vehicles.push(enemy_tank);
        let crew = TestIndividual::builder()
            .side(Side::B)
            .position(position)
            .build()
            .make(w)
            .with_embarked(Some((VehicleIndex(1), CrewRole::Commander)));
        world.individuals.push(crew);
        world.squads.push(
            TestSquad::builder()
                .members(vec![ENEMY_TANK_CREW])
                .build()
                .make(),
        );
        let count = world.individuals().len();
        let mut visibilities = vec![vec![Visibility::default(); count]; count];
        visibilities[0][ENEMY.0 as usize] = visible_visibility();
        visibilities[0][ENEMY_TANK_CREW.0 as usize] = visible_visibility();
        *world.visibilities.values_mut() = visibilities;
        world
    }

    const ENEMY_TANK_CREW: IndividualIndex = IndividualIndex(4);

    #[test]
    fn gunner_targets_enemy_tank_before_nearer_infantry() {
        // Given: tank with shells, enemy infantry at south (50px), enemy tank at est (200px)
        let w = w();
        let mod_ = TestWorld::builder().build().make(&w).mod_;
        let shell = mod_.shell_from_name("5/38 shell").unwrap().index();
        let vehicle = tank(&w, Direction::NORTH).with_shells(vec![(shell, 2)]);
        let world = infantry_and_tank_world(&w, vehicle);

        // When
        let updates = step(&world, GUNNER);

        // Then: turret goes to the enemy tank
        assert_eq!(turret_target(&updates), Some(Some(Direction::EST)));
    }

    #[test]
    fn gunner_without_shell_targets_nearest_enemy() {
        // Given: same as above, but no shell (cannon can't harm the enemy tank)
        let w = w();
        let world = infantry_and_tank_world(&w, tank(&w, Direction::NORTH));

        // When
        let updates = step(&world, GUNNER);

        // Then: turret goes to the (nearest) infantry
        assert_eq!(turret_target(&updates), Some(Some(Direction::SOUTH)));
    }

    #[test]
    fn gunner_ignores_not_visible_or_dead_enemy() {
        let w = w();
        let enemy = WorldVec3::new(250., 400., 0.);
        let not_visible = natural_target_world(&w, tank(&w, Direction::EST), vec![], enemy, false);
        let mut dead = natural_target_world(&w, tank(&w, Direction::EST), vec![], enemy, true);
        dead.individual_mut(ENEMY).status = oc_individual::Status::Dead;

        for world in [not_visible, dead] {
            // When
            let updates = step(&world, GUNNER);

            // Then: turret stays on the chassis axis (est)
            assert_eq!(turret_target(&updates), Some(Some(Direction::EST)));
            assert_eq!(shell_fired(&updates), None);
        }
    }

    #[test]
    fn gunner_anticipates_vehicle_move_to_orient_turret() {
        // Given: tank moving south, enemy at est
        let w = w();
        let mut vehicle = tank(&w, Direction::SOUTH);
        vehicle.forces = vec![Force::Translation(WorldVec3::new(0., 1., 0.), TANK_SPEED)];
        let enemy = WorldVec3::new(400., 250., 0.);
        let world = natural_target_world(&w, vehicle, vec![], enemy, true);

        // When
        let updates = step(&world, GUNNER);

        // Then: turret target computed from the vehicle position at the next tick
        let elapsed = w.individual_tick().period() * w.speed();
        let next = Vec2::new(250., 250. + (TANK_SPEED * elapsed).pixels(&w));
        let expected = Direction::from_points2d(next, Vec2::new(enemy.x, enemy.y));
        let target = turret_target(&updates).flatten().unwrap();
        assert!(target.angle_to(&expected).abs() < 1e-4);
        assert!(target.angle_to(&Direction::EST).abs() > 0.1);
    }

    #[test]
    fn gunner_fires_on_visible_enemy_while_moving() {
        // Given: tank moving south, loaded and half aimed, turret on the enemy (at south)
        let w = w();
        let mod_ = TestWorld::builder().build().make(&w).mod_;
        let shell = mod_.shell_from_name("5/38 shell").unwrap().index();
        let mut vehicle = tank(&w, Direction::SOUTH).with_shells(vec![(shell, 2)]);
        vehicle.weapons[0].aim_progress = Progress(0.5);
        vehicle.forces = vec![Force::Translation(WorldVec3::new(0., 1., 0.), TANK_SPEED)];
        let enemy = WorldVec3::new(250., 400., 0.);
        let world = natural_target_world(&w, vehicle, vec![], enemy, true);

        // When
        let updates = step(&world, GUNNER);

        // Then
        let fired = shell_fired(&updates).unwrap();
        let [Force::Translation(direction, _)] = fired.forces.as_slice() else {
            panic!("Shell must have one translation force");
        };
        let direction = Vec2::new(direction.x, direction.y).normalize();
        assert!(direction.distance(Vec2::new(0., 1.)) < 1e-4);
    }

    /// Shell fired by the gunner on the visible enemy (at south), embarked in a vehicle or not,
    /// with a tank carrying a penetrating shell ("5/38 shell") and a killing one ("Kill & Stun
    /// only ...")
    fn shell_fired_on(embarked: bool) -> (ShellIndex, ShellIndex, ShellIndex) {
        let w = w();
        let mod_ = TestWorld::builder().build().make(&w).mod_;
        let penetrating = mod_.shell_from_name("5/38 shell").unwrap().index();
        let killing = mod_
            .shell_from_name("Kill & Stun only (no shrapnel & 0.1 destruction force)")
            .unwrap()
            .index();
        let mut vehicle =
            tank(&w, Direction::SOUTH).with_shells(vec![(penetrating, 2), (killing, 2)]);
        vehicle.weapons[0].aim_progress = Progress(0.5);
        let enemy = WorldVec3::new(250., 400., 0.);
        let mut world = natural_target_world(&w, vehicle, vec![], enemy, true);
        if embarked {
            world.vehicles.push(tank(&w, Direction::NORTH));
            world.individual_mut(ENEMY).embarked = Some((VehicleIndex(1), CrewRole::Driver));
        }

        let fired = shell_fired(&step(&world, GUNNER)).unwrap();
        (fired.shell, penetrating, killing)
    }

    #[test]
    fn gunner_fires_killing_shell_on_infantry() {
        let (fired, _, killing) = shell_fired_on(false);
        assert_eq!(fired, killing);
    }

    #[test]
    fn gunner_fires_penetrating_shell_on_vehicle() {
        let (fired, penetrating, _) = shell_fired_on(true);
        assert_eq!(fired, penetrating);
    }

    /// Bullets spawned by `updates`
    fn bullets_fired(updates: &[runner::update::Update]) -> Option<SpawnProjectiles> {
        updates.iter().find_map(|u| match u {
            runner::update::Update::SpawnProjectiles(spawn) => Some(spawn.clone()),
            _ => None,
        })
    }

    /// MgTank1 facing south with 2 shells of each type, `vehicle` customized, crew (commander,
    /// driver, gunner) and an enemy at south (250, 400), visible by the commander
    fn mg_world(w: &WorldConfig, vehicle: impl FnOnce(Vehicle) -> Vehicle) -> World {
        let mod_ = TestWorld::builder().build().make(w).mod_;
        let penetrating = mod_.shell_from_name("5/38 shell").unwrap().index();
        let killing = mod_
            .shell_from_name("Kill & Stun only (no shrapnel & 0.1 destruction force)")
            .unwrap()
            .index();
        let mut tank =
            mg_tank(w, Direction::SOUTH).with_shells(vec![(penetrating, 2), (killing, 2)]);
        tank.weapons[0].aim_progress = Progress(0.5);
        let enemy = WorldVec3::new(250., 400., 0.);
        natural_target_world(w, vehicle(tank), vec![], enemy, true)
    }

    fn rounds(filled: u16, stock: u32) -> oc_vehicle::Ammo {
        oc_vehicle::Ammo::Rounds { filled, stock }
    }

    #[test]
    fn gunner_fires_coaxial_on_infantry() {
        // Given
        let w = w();
        let world = mg_world(&w, |vehicle| vehicle);

        // When: one second (gun aim duration)
        let updates = step(&world, GUNNER);

        // Then: a burst of 3 bullets toward the enemy, from the tank, no shell
        let bullets = bullets_fired(&updates).unwrap();
        assert_eq!(bullets.directions.len(), 3);
        assert_eq!(bullets.side, Side::A);
        assert_eq!(bullets.shooter, Some(IndividualIndex(GUNNER)));
        let from = world.vehicle(VEHICLE).position;
        assert_eq!((bullets.from.x, bullets.from.y), (from.x, from.y));
        for direction in &bullets.directions {
            let direction = direction.vec3().truncate().normalize();
            assert!(direction.distance(Vec2::new(0., 1.)) < 1e-3);
        }
        assert!(
            updates.contains(&vehicle_update(oc_vehicle::Update::SetAmmo(
                VehicleWeaponIndex(1),
                rounds(2, 10)
            )))
        );
        assert_eq!(shell_fired(&updates), None);
    }

    #[test]
    fn gunner_fires_cannon_on_vehicle() {
        // Given: enemy embarked in a vehicle
        let w = w();
        let mut world = mg_world(&w, |vehicle| vehicle);
        world.vehicles.push(tank(&w, Direction::NORTH));
        world.individual_mut(ENEMY).embarked = Some((VehicleIndex(1), CrewRole::Driver));

        // When
        let updates = step(&world, GUNNER);

        // Then
        assert!(shell_fired(&updates).is_some());
        assert_eq!(bullets_fired(&updates), None);
    }

    #[test]
    fn gunner_falls_back_to_cannon_without_rounds() {
        // Given: gun without rounds
        let w = w();
        let world = mg_world(&w, |mut vehicle| {
            vehicle.weapons[1].ammo = rounds(0, 0);
            vehicle
        });

        // When
        let updates = step(&world, GUNNER);

        // Then
        assert!(shell_fired(&updates).is_some());
        assert_eq!(bullets_fired(&updates), None);
    }

    #[test]
    fn gun_reloads_from_stock() {
        // Given: empty magazine, 7 rounds in stock
        let w = w();
        let world = mg_world(&w, |mut vehicle| {
            vehicle.weapons[1].ammo = rounds(0, 7);
            vehicle.weapons[1].reload_progress = Progress::ZERO;
            vehicle
        });

        // When: one second (gun reload duration)
        let updates = step(&world, GUNNER);

        // Then: magazine filled (5) from stock
        assert!(
            updates.contains(&vehicle_update(oc_vehicle::Update::SetAmmo(
                VehicleWeaponIndex(1),
                rounds(5, 2)
            )))
        );
        assert!(
            updates.contains(&vehicle_update(oc_vehicle::Update::SetReloadProgress(
                VehicleWeaponIndex(1),
                oc_root::utils::Progress::DONE
            )))
        );
        assert_eq!(bullets_fired(&updates), None);
    }

    #[test]
    fn gun_without_rounds_does_not_fire() {
        // Given: gun and cannon without ammunition
        let w = w();
        let world = mg_world(&w, |vehicle| {
            let mut vehicle = vehicle.with_shells(vec![]);
            vehicle.weapons[1].ammo = rounds(0, 0);
            vehicle.weapons[1].reload_progress = Progress::ZERO;
            vehicle
        });

        // When
        let updates = step(&world, GUNNER);

        // Then: no fire, no gun reload
        assert_eq!(bullets_fired(&updates), None);
        assert_eq!(shell_fired(&updates), None);
        assert!(!updates.iter().any(|u| matches!(
            u,
            runner::update::Update::UpdateVehicle(
                _,
                oc_vehicle::Update::SetReloadProgress(VehicleWeaponIndex(1), _)
            )
        )));
    }

    #[test]
    fn gunner_without_gun_state_does_not_panic() {
        // Given: runtime weapons out of sync with the mod vehicle (gun states missing)
        let w = w();
        let world = mg_world(&w, |mut vehicle| {
            vehicle.weapons.truncate(1);
            vehicle
        });

        // When: gunner fires the cannon
        let updates = step(&world, GUNNER);

        // Then
        assert!(shell_fired(&updates).is_some());
    }

    #[test]
    fn gun_fire_empties_magazine_then_reload_starts() {
        // Given: 2 rounds left (burst of 3)
        let w = w();
        let world = mg_world(&w, |mut vehicle| {
            vehicle.weapons[1].ammo = rounds(2, 10);
            vehicle
        });

        // When
        let updates = step(&world, GUNNER);

        // Then: 2 bullets, magazine empty, reload starts
        assert_eq!(bullets_fired(&updates).unwrap().directions.len(), 2);
        assert!(
            updates.contains(&vehicle_update(oc_vehicle::Update::SetAmmo(
                VehicleWeaponIndex(1),
                rounds(0, 10)
            )))
        );
        assert!(
            updates.contains(&vehicle_update(oc_vehicle::Update::SetReloadProgress(
                VehicleWeaponIndex(1),
                Progress::ZERO
            )))
        );
    }

    const COMMANDER: u64 = 0;
    const OPERATOR: u64 = 3;

    /// Crew (commander, driver, gunner, operator) of `vehicle` with `squad_orders`, and side B
    /// `enemies` (from index 4) visible by the commander
    fn crew_world(
        w: &WorldConfig,
        vehicle: Vehicle,
        squad_orders: Vec<Order>,
        enemies: &[WorldVec3],
    ) -> World {
        let enemies = enemies
            .iter()
            .map(|position| {
                TestIndividual::builder()
                    .side(Side::B)
                    .position(*position)
                    .build()
                    .make(w)
            })
            .collect();
        let crew = [
            (CrewRole::Commander, vec![]),
            (CrewRole::Driver, vec![]),
            (CrewRole::Gunner, vec![]),
            (CrewRole::Operator, vec![]),
        ];
        let mut world = tank_world(w, vehicle, &crew, squad_orders, enemies);
        let count = world.individuals().len();
        let mut visibilities = vec![vec![Visibility::default(); count]; count];
        for visibility in visibilities[0].iter_mut().skip(4) {
            *visibility = visible_visibility();
        }
        *world.visibilities.values_mut() = visibilities;
        world
    }

    /// Normalized 2D direction of the bullets fired by `updates`
    fn bullets_direction(updates: &[runner::update::Update]) -> Vec2 {
        let bullets = bullets_fired(updates).unwrap();
        bullets.directions[0].vec3().truncate().normalize()
    }

    #[test]
    fn commander_fires_gun_on_nearest_infantry() {
        // Given: enemies at west (60 m) and south (30 m)
        let w = w();
        let ppm = w.geo_pixels_per_meters();
        let enemies = [
            WorldVec3::new(250. - 60. * ppm, 250., 0.),
            WorldVec3::new(250., 250. + 30. * ppm, 0.),
        ];
        let world = crew_world(&w, mg_tank(&w, Direction::SOUTH), vec![], &enemies);

        // When
        let updates = step(&world, COMMANDER);

        // Then: commander gun fires toward the nearest (south)
        assert!(bullets_direction(&updates).distance(Vec2::new(0., 1.)) < 1e-3);
        assert_eq!(
            bullets_fired(&updates).unwrap().shooter,
            Some(IndividualIndex(COMMANDER))
        );
        assert!(
            updates.contains(&vehicle_update(oc_vehicle::Update::SetAmmo(
                VehicleWeaponIndex(3),
                rounds(2, 10)
            )))
        );
    }

    #[test]
    fn operator_fires_on_suppress_position() {
        // Given: squad ordered to suppress at est, no visible enemy
        let w = w();
        let order = Order::Suppress(WorldVec2::new(400., 250.));
        let world = crew_world(&w, mg_tank(&w, Direction::SOUTH), vec![order], &[]);

        // When
        let updates = step(&world, OPERATOR);

        // Then
        assert!(bullets_direction(&updates).distance(Vec2::new(1., 0.)) < 1e-3);
        assert!(
            updates.contains(&vehicle_update(oc_vehicle::Update::SetAmmo(
                VehicleWeaponIndex(2),
                rounds(2, 10)
            )))
        );
    }

    #[test]
    fn commander_without_gun_does_nothing() {
        // Given: Tank1 has no gun
        let w = w();
        let enemies = [WorldVec3::new(250., 400., 0.)];
        let world = crew_world(&w, tank(&w, Direction::SOUTH), vec![], &enemies);

        // When
        let updates = step(&world, COMMANDER);

        // Then
        assert!(
            !updates
                .iter()
                .any(|u| matches!(u, runner::update::Update::UpdateVehicle(..)))
        );
        assert_eq!(bullets_fired(&updates), None);
    }

    #[test]
    fn crew_gun_ignores_vehicle_targets() {
        // Given: the only visible enemy is embarked in a vehicle
        let w = w();
        let enemies = [WorldVec3::new(250., 400., 0.)];
        let mut world = crew_world(&w, mg_tank(&w, Direction::SOUTH), vec![], &enemies);
        world.vehicles.push(tank(&w, Direction::NORTH));
        world.individual_mut(IndividualIndex(4)).embarked =
            Some((VehicleIndex(1), CrewRole::Driver));

        // When
        let updates = step(&world, COMMANDER);

        // Then
        assert_eq!(bullets_fired(&updates), None);
    }

    #[test]
    fn destroyed_vehicle_crew_does_not_fire() {
        // Given: destroyed tank, loaded and aimed, visible infantry
        let w = w();
        let enemies = [WorldVec3::new(250., 400., 0.)];
        let mut vehicle = mg_tank(&w, Direction::SOUTH);
        vehicle.destroyed = true;
        let world = crew_world(&w, vehicle, vec![], &enemies);

        // When / Then: nobody fires
        for i in [COMMANDER, GUNNER, OPERATOR] {
            let updates = step(&world, i);
            assert_eq!(bullets_fired(&updates), None);
            assert_eq!(shell_fired(&updates), None);
        }
    }

    #[test]
    fn gunner_engages_far_visible_enemy_when_hiding() {
        // Given: loaded and aimed tank facing south, enemy visible at south far beyond the
        // infantry hide engage distance, gunner ordered to hide toward est
        let w = w().with_individual_hide_engage_distance(Meters(10.));
        let mod_ = TestWorld::builder().build().make(&w).mod_;
        let shell = mod_.shell_from_name("5/38 shell").unwrap().index();
        let mut vehicle = tank(&w, Direction::SOUTH).with_shells(vec![(shell, 2)]);
        vehicle.weapons[0].aim_progress = Progress(0.5);
        let enemy = WorldVec3::new(250., 400., 0.);
        let distance = Meters::from_pixels(150., &w);
        assert!(distance.0 > w.individual_hide_engage_distance().0 * 2.);
        let world =
            natural_target_world(&w, vehicle, vec![Order::Hide(Direction::EST)], enemy, true);

        // When
        let updates = step(&world, GUNNER);

        // Then: turret on the enemy, shell fired
        assert_eq!(turret_target(&updates), Some(Some(Direction::SOUTH)));
        assert!(shell_fired(&updates).is_some());
    }

    #[test]
    fn gunner_keeps_turret_on_chassis_axis_without_visible_enemy() {
        // Given: turret facing west, chassis north, enemy not visible, initial hide or defend
        // order toward est
        let w = w();
        let enemy = WorldVec3::new(400., 250., 0.);
        for order in [Order::Hide(Direction::EST), Order::Defend(Direction::EST)] {
            let mut vehicle = tank(&w, Direction::NORTH);
            vehicle.turret_direction = Some(Direction::WEST);
            let world = natural_target_world(&w, vehicle, vec![order], enemy, false);

            // When
            let updates = step(&world, GUNNER);

            // Then: turret returns to chassis axis
            assert_eq!(turret_target(&updates), Some(Some(Direction::NORTH)));
        }
    }

    #[test]
    fn gunner_follows_chassis_target_without_visible_enemy() {
        // Given: chassis rotating from north to est, enemy not visible
        let w = w();
        let mut vehicle = tank(&w, Direction::NORTH);
        vehicle.chassis_target = Some(Direction::EST);
        let enemy = WorldVec3::new(250., 400., 0.);
        let world = natural_target_world(&w, vehicle, vec![], enemy, false);

        // When
        let updates = step(&world, GUNNER);

        // Then
        assert_eq!(turret_target(&updates), Some(Some(Direction::EST)));
    }

    fn shell_inaccuracy(world: &World) -> Inaccuracy {
        let indexes = Indexes::new(world, &world.w);
        let processor = Processor::new(world, &indexes, IndividualIndex(1));
        let gunner = world.individual(IndividualIndex(1));
        processor.shell_inaccuracy(gunner, world.vehicle(VEHICLE))
    }

    #[test]
    fn shell_inaccuracy_base() {
        let w = inaccurate_w();
        let world = firing_world(&w, |vehicle| vehicle);

        let inaccuracy = shell_inaccuracy(&world);

        assert!((inaccuracy.0 - w.base_inaccuracy().0).abs() < 1e-6);
    }

    #[test]
    fn shell_inaccuracy_increased_by_vehicle_moving() {
        let w = inaccurate_w();
        let world = firing_world(&w, |mut vehicle| {
            vehicle.forces = vec![Force::Translation(WorldVec3::new(0., 1., 0.), TANK_SPEED)];
            vehicle
        });

        let inaccuracy = shell_inaccuracy(&world);

        let expected = w.base_inaccuracy() + w.vehicle_moving_inaccuracy();
        assert!((inaccuracy.0 - expected.0).abs() < 1e-6);
    }

    #[test]
    fn shell_inaccuracy_not_increased_by_gunner_suppress() {
        let w = inaccurate_w();
        let mut world = firing_world(&w, |vehicle| vehicle);
        world.individual_mut(IndividualIndex(1)).suppress = oc_root::behavior::Suppress(255.0);

        let inaccuracy = shell_inaccuracy(&world);

        assert!((inaccuracy.0 - w.base_inaccuracy().0).abs() < 1e-6);
    }

    /// Gun of `tank` (at 250,250, Tank1 height 2.5m)
    const OPACITY_FROM: [f32; 3] = [250., 250., 12.5];
    /// Fire target, on the ground 30m north of the gun
    const OPACITY_TARGET: [f32; 3] = [250., 100., 0.];

    /// Tank1 facing est (chassis width along y axis: 13.5 pixels) at `position`, side B
    fn other_tank(w: &WorldConfig, position: [f32; 2]) -> Vehicle {
        let mut vehicle = tank(w, Direction::EST);
        vehicle.side = Side::B;
        vehicle.position = WorldVec3::new(position[0], position[1], 0.);
        vehicle
    }

    /// Fire opacity from `OPACITY_FROM` to `OPACITY_TARGET` computed by the gunner of the (first)
    /// tank, `others` vehicles being indexed from 1
    fn fire_opacity(
        w: &WorldConfig,
        others: Vec<Vehicle>,
        target_vehicle: Option<VehicleIndex>,
    ) -> FireOpacity {
        let crew = [(CrewRole::Gunner, vec![])];
        let mut world = tank_world(w, tank(w, Direction::NORTH), &crew, vec![], vec![]);
        world.vehicles.extend(others);
        let indexes = Indexes::new(&world, &world.w);
        let processor = Processor::new(&world, &indexes, IndividualIndex(0));
        processor.fire_opacity(OPACITY_FROM.into(), OPACITY_TARGET.into(), target_vehicle)
    }

    #[test]
    fn fire_opacity_target_vehicle_chassis_is_opaque_when_not_ignored() {
        // Given: target in the chassis of a vehicle which is not given as target vehicle
        let w = w().with_ignore_lasts_fire_opacity(Meters(0.));
        let others = vec![other_tank(&w, [250., 100.])];

        // When
        let opacity = fire_opacity(&w, others, None);

        // Then
        assert!(opacity.opacity.0 >= 1.0);
    }

    #[test]
    fn fire_opacity_ignores_target_vehicle() {
        // Given: target in the chassis of the target vehicle
        let w = w().with_ignore_lasts_fire_opacity(Meters(0.));
        let others = vec![other_tank(&w, [250., 100.])];

        // When
        let opacity = fire_opacity(&w, others, Some(VehicleIndex(1)));

        // Then: like without any vehicle
        assert_eq!(opacity, fire_opacity(&w, vec![], None));
    }

    /// A target vehicle (index 2) out of the fire line, so only its presence matters
    fn far_target_tank(w: &WorldConfig) -> Vehicle {
        other_tank(w, [450., 450.])
    }

    #[test]
    fn fire_opacity_ignores_obstacle_just_before_target_vehicle() {
        // Given: a chassis (y 108.25..121.75) in the last 40 pixels before the target vehicle
        let w = w().with_ignore_lasts_fire_opacity(Meters(8.));
        let others = vec![other_tank(&w, [250., 115.]), far_target_tank(&w)];

        // When
        let opacity = fire_opacity(&w, others, Some(VehicleIndex(2)));

        // Then: like without any vehicle
        assert_eq!(opacity, fire_opacity(&w, vec![], None));
    }

    #[test]
    fn fire_opacity_keeps_obstacle_just_before_target_when_no_target_vehicle() {
        // Given: a chassis (y 108.25..121.75) in the last 40 pixels before a non vehicle target
        let w = w().with_ignore_lasts_fire_opacity(Meters(8.));
        let others = vec![other_tank(&w, [250., 115.])];

        // When
        let opacity = fire_opacity(&w, others, None);

        // Then
        assert!(opacity.opacity.0 >= 1.0);
    }

    #[test]
    fn fire_opacity_keeps_obstacle_far_from_target_vehicle() {
        // Given: a chassis (y 168.25..181.75) before the last 40 pixels before the target vehicle
        let w = w().with_ignore_lasts_fire_opacity(Meters(8.));
        let others = vec![other_tank(&w, [250., 175.]), far_target_tank(&w)];

        // When
        let opacity = fire_opacity(&w, others, Some(VehicleIndex(2)));

        // Then
        assert!(opacity.opacity.0 >= 1.0);
    }

    #[test]
    fn fire_opacity_zero_when_target_vehicle_inside_ignored_pixels() {
        // Given: target vehicle closer than the ignored pixels, behind a chassis
        let w = w().with_ignore_lasts_fire_opacity(Meters(51.));
        let others = vec![other_tank(&w, [250., 175.]), far_target_tank(&w)];

        // When
        let opacity = fire_opacity(&w, others, Some(VehicleIndex(2)));

        // Then
        assert_eq!(opacity, FireOpacity::ZERO);
    }

    #[test]
    fn fired_shell_deviates_inside_inaccuracy_cone() {
        // Given: moving tank (high inaccuracy), turret on target. No depth factor: shells aimed
        // at the ground before the target would make the horizontal angle unbounded.
        let w = inaccurate_w().with_inaccuracy_depth_factor(0.);
        let world = firing_world(&w, |mut vehicle| {
            vehicle.forces = vec![Force::Translation(WorldVec3::new(0., 1., 0.), TANK_SPEED)];
            vehicle
        });
        let from = world.vehicle(VEHICLE).position;
        let distance = Meters::from_pixels(Vec2::new(250. - from.x, 400. - from.y).length(), &w);
        // Maximum aim error radius (whole 3d line of fire opaque, bounded by twice the horizontal
        // distance), plus spread radius around the perceived target (at most `distance +
        // aim_error` from the gun). Both are widened by the lateral factor, seen from the gun.
        let aim_error = w.opacity_aim_error() * distance.0 * 2.;
        let spread_radius =
            (distance.0 + aim_error) * shell_inaccuracy(&world).0.to_radians().tan();
        let lateral = w.inaccuracy_lateral_factor() * (aim_error + spread_radius);
        let spread = (lateral / distance.0).atan();
        let expected = Vec2::new(250. - from.x, 400. - from.y).normalize();

        // When: fire several times
        let angles: Vec<f32> = (0..50)
            .map(|_| {
                let fired = shell_fired(&step(&world, 1)).unwrap();
                let [Force::Translation(direction, _)] = fired.forces.as_slice() else {
                    panic!("Shell must have one translation force");
                };
                Vec2::new(direction.x, direction.y)
                    .normalize()
                    .angle_to(expected)
                    .abs()
            })
            .collect();

        // Then: shells deviate, but never more than the maximum inaccuracy
        assert!(angles.iter().any(|a| *a > 1e-4));
        assert!(angles.iter().all(|a| *a <= spread + 1e-4));
    }
}
