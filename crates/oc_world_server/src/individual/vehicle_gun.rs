use std::time::Duration;

use glam::Vec3;
use oc_individual::{Individual, IndividualIndex};
use oc_mod::{
    vehicle::{VehicleWeaponIndex, VehicleWeaponKind},
    weapons::IndexedWeapon,
};
use oc_physics::fx::SoundBus;
use oc_projectile::spawn::SpawnProjectiles;
use oc_root::{
    geo::{Direction3, WorldVec2, WorldVec3},
    utils::Progress,
};
use oc_utils::{index::AtIndex, random::aim_with_inaccuracy};
use oc_vehicle::{Ammo, Update as VehicleUpdate, Vehicle, WeaponState};

use super::{OtherUpdates, Processor, VehicleUpdates};
use crate::runner::update::Update as RunnerUpdate;

/// Where a vehicle gun must fire
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct FireTarget {
    pub position: WorldVec2,
    /// Individual at `position`, if any (its movement is anticipated)
    pub individual: Option<IndividualIndex>,
}

/// One vehicle gun, as operated during one tick
struct Gun<'a> {
    /// Index of the gun in vehicle weapons
    i: VehicleWeaponIndex,
    state: &'a WeaponState,
    weapon: &'a IndexedWeapon,
    /// Rounds in the magazine (or belt)
    filled: u16,
    /// Rounds stored in the vehicle
    stock: u32,
}

impl Gun<'_> {
    /// Update resetting the aim, if aim has started
    fn reset_aim(&self) -> Option<VehicleUpdate> {
        (!self.state.aim_progress.is_zero())
            .then(|| VehicleUpdate::SetAimProgress(self.i, Progress::ZERO))
    }

    /// Rounds a full magazine holds
    fn magazine_capacity(&self) -> u32 {
        self.weapon
            .magazines()
            .first()
            .map(|m| m.capacity() as u32)
            .unwrap_or(0)
    }
}

impl Processor<'_> {
    /// Operate the gun at `weapon_i` in `vehicle` weapons during one tick: reload it from the
    /// vehicle stock when its magazine is empty, otherwise aim at `target` then fire one shot
    /// (aiming restarts after each shot).
    pub fn operate_gun(
        &self,
        operator: &Individual,
        vehicle: &Vehicle,
        weapon_i: VehicleWeaponIndex,
        target: Option<FireTarget>,
    ) -> (VehicleUpdates, OtherUpdates) {
        let Some(gun) = self.vehicle_gun(vehicle, weapon_i) else {
            return (vec![], vec![]);
        };

        if gun.filled == 0 {
            let mut updates: Vec<_> = gun.reset_aim().into_iter().collect();

            if gun.stock == 0 {
                return (updates, vec![]);
            }

            let (reload_updates, runner_updates) = self.reload_gun(operator, vehicle, &gun);
            updates.extend(reload_updates);

            return (updates, runner_updates);
        }

        match target {
            Some(target) => self.aim_and_fire_gun(operator, vehicle, &gun, target),
            None => (gun.reset_aim().into_iter().collect(), vec![]),
        }
    }

    /// Gun at `weapon_i` in `vehicle` weapons, if this weapon is a gun
    fn vehicle_gun<'a>(
        &'a self,
        vehicle: &'a Vehicle,
        weapon_i: VehicleWeaponIndex,
    ) -> Option<Gun<'a>> {
        let mod_ = &self.world.mod_;
        let state = vehicle.weapon(weapon_i)?;
        let Ammo::Rounds { filled, stock } = state.ammo else {
            return None;
        };
        let type_ = mod_.vehicle(vehicle.type_);
        let vehicle_weapon_kind = &type_.weapons.get_at(weapon_i)?.kind;
        let VehicleWeaponKind::Gun { weapon, .. } = vehicle_weapon_kind else {
            return None;
        };

        Some(Gun {
            i: weapon_i,
            state,
            weapon: mod_.weapon(*weapon),
            filled,
            stock,
        })
    }

    /// Progress the gun reload; once done, fill the magazine from the vehicle stock
    fn reload_gun(
        &self,
        operator: &Individual,
        vehicle: &Vehicle,
        gun: &Gun,
    ) -> (VehicleUpdates, OtherUpdates) {
        // Only continue reload if no finished
        if let Err(progress) = self.aim(gun.state.reload_progress, gun.weapon.gun().reload) {
            return (
                vec![VehicleUpdate::SetReloadProgress(gun.i, progress)],
                vec![],
            );
        }

        let filled = gun.magazine_capacity().min(gun.stock);
        let ammo = Ammo::Rounds {
            filled: filled as u16,
            stock: gun.stock - filled,
        };
        let updates = vec![
            VehicleUpdate::SetAmmo(gun.i, ammo),
            VehicleUpdate::SetReloadProgress(gun.i, Progress::DONE),
        ];
        let sound = gun.weapon.reload_sound().map(|sound| {
            RunnerUpdate::PlaySoundWithGeo(
                sound,
                vehicle.position,
                operator.region(),
                SoundBus::Effects,
            )
        });

        (updates, sound.into_iter().collect())
    }

    /// Progress the gun aim at `target`; once aimed, fire one shot and restart aiming
    fn aim_and_fire_gun(
        &self,
        operator: &Individual,
        vehicle: &Vehicle,
        gun: &Gun,
        target: FireTarget,
    ) -> (VehicleUpdates, OtherUpdates) {
        // Only continue aim if no finished
        if let Err(progress) = self.aim(gun.state.aim_progress, gun.weapon.gun().aim) {
            return (vec![VehicleUpdate::SetAimProgress(gun.i, progress)], vec![]);
        }

        let (spawn, consumed) = self.gun_shot(operator, vehicle, gun.weapon, target, gun.filled);
        let filled = gun.filled - consumed;
        let ammo = Ammo::Rounds {
            filled,
            stock: gun.stock,
        };
        let mut updates = vec![
            VehicleUpdate::SetAmmo(gun.i, ammo),
            VehicleUpdate::SetAimProgress(gun.i, Progress::ZERO),
        ];

        // If no more ammo in magazine/belt: reload
        if filled == 0 {
            updates.push(VehicleUpdate::SetReloadProgress(gun.i, Progress::ZERO));
        }

        (
            updates,
            spawn
                .map(RunnerUpdate::SpawnProjectiles)
                .into_iter()
                .collect(),
        )
    }

    /// Bullets of one shot (first shot mode of `weapon`, limited to `filled` rounds) fired from
    /// the vehicle to `target`, and consumed rounds count
    fn gun_shot(
        &self,
        operator: &Individual,
        vehicle: &Vehicle,
        weapon: &IndexedWeapon,
        target: FireTarget,
        filled: u16,
    ) -> (Option<SpawnProjectiles>, u16) {
        let (Some(shot), Some(ammunition)) = (weapon.shots().first(), weapon.ammunitions().first())
        else {
            return (None, 0);
        };
        let rounds = (shot.rounds() as u16).min(filled);
        let from = self.vehicle_fire_position(vehicle);
        let position = self.gun_target_position(operator, weapon, from, target);
        let directions = self.gun_directions(operator, vehicle, weapon, from, position, rounds);
        tracing::debug!(name="individual-step-embarked-gun-fire", i=?self.i, from=?from, target=?target);

        let spawn = SpawnProjectiles {
            weapon: weapon.index(),
            ammunition: ammunition.index(),
            shot: shot.index(),
            repeat: 1,
            from,
            directions,
            side: vehicle.side,
            lag: Duration::ZERO,
            shooter: Some(self.i),
        };
        (Some(spawn), rounds)
    }

    /// Point aimed at `target`, anticipating the targeted individual movement
    fn gun_target_position(
        &self,
        operator: &Individual,
        weapon: &IndexedWeapon,
        from: WorldVec3,
        target: FireTarget,
    ) -> WorldVec3 {
        let position = target.position.extend(self.ground_z(target.position));
        // Lost target (only its trace is known) movement can't be anticipated
        let anticipated = target
            .individual
            .filter(|i| self.traced(operator, *i).is_none());

        match anticipated {
            Some(individual) => self.anticipate(
                operator,
                self.world.individual(individual),
                from,
                position,
                weapon.velocity(),
                Duration::ZERO,
            ),
            None => position,
        }
    }

    /// Direction of each of the `rounds` bullets fired from `from` to `position` (different because inaccuracy)
    fn gun_directions(
        &self,
        operator: &Individual,
        vehicle: &Vehicle,
        weapon: &IndexedWeapon,
        from: WorldVec3,
        position: WorldVec3,
        rounds: u16,
    ) -> Vec<Direction3> {
        let w = &self.world.w;
        let opacity = self.fire_opacity(from, position, None);
        // Opacity makes the operator aim at a perceived target (the same for the whole burst), it
        // doesn't change the fire spread around it
        let (perceived, ground_z) = self.perceived_target(from, position, opacity);
        let spread = w
            .debug_inaccuracy_spread()
            .unwrap_or_else(|| self.gun_inaccuracy(operator, vehicle, weapon));
        let from_ = Vec3::from(from);

        (0..rounds)
            .map(|_| {
                let aim = aim_with_inaccuracy(
                    from_,
                    perceived,
                    ground_z,
                    spread,
                    w.inaccuracy_depth_factor(),
                    w.inaccuracy_lateral_factor(),
                );
                Direction3::new(aim - from_)
            })
            .collect()
    }

    /// Gun fire inaccuracy (degrees): base inaccuracy plus operator experience, weapon and
    /// vehicle movement. Like shells, operator suppression is not part of it (vehicle protects
    /// its crew).
    pub fn gun_inaccuracy(
        &self,
        operator: &Individual,
        vehicle: &Vehicle,
        weapon: &IndexedWeapon,
    ) -> f32 {
        let w = &self.world.w;
        w.base_inaccuracy()
            + operator.xp_inaccuracy(w)
            + weapon.inaccuracy(w)
            + self.vehicle_moving_inaccuracy(vehicle)
    }
}
