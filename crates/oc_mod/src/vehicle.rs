use std::{collections::HashSet, path::Path};

use oc_root::inaccuracy::Inaccuracy;
use oc_root::physics::{DegreesPerSeconds, Meters, MetersSeconds, Seconds};
use thiserror::Error;

use crate::{
    indexed::{ArchivedDebug, Indexed, read_ron},
    shell::ShellIndex,
    sound::SoundIndex,
    weapons::WeaponIndex,
};

pub const VEHICLES_RON: &str = "vehicles.ron";

oc_utils::index_type! {
    pub struct VehicleIndex(pub u16);
}

oc_utils::index_type! {
    /// Index of a weapon (cannon or gun) in a vehicle `weapons`
    pub struct VehicleWeaponIndex(pub u8);
}

pub type IndexedVehicle = Indexed<VehicleIndex, Vehicle>;

#[oc_derive::archivable(serde)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum CrewRole {
    Commander,
    Gunner,
    Loader,
    Driver,
    Operator,
    Passenger,
}

pub type PenetrationResistance = f32;

/// Side of a vehicle chassis
#[oc_derive::archivable(serde)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum VehicleSide {
    Front,
    Left,
    Right,
    Rear,
}

/// Chassis resistance to shell penetration of each side
#[oc_derive::archivable(serde)]
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct VehicleStructure {
    pub front: PenetrationResistance,
    pub left: PenetrationResistance,
    pub right: PenetrationResistance,
    pub rear: PenetrationResistance,
}

impl VehicleStructure {
    pub fn get(&self, side: VehicleSide) -> PenetrationResistance {
        match side {
            VehicleSide::Front => self.front,
            VehicleSide::Left => self.left,
            VehicleSide::Right => self.right,
            VehicleSide::Rear => self.rear,
        }
    }
}

/// Main gun firing shells, operated by the gunner and loaded by the loader (or the gunner without
/// loader). Generic over references to other mod items: by name in the `.ron` file, resolved to
/// indexes once the mod is loaded.
#[oc_derive::archivable(serde)]
#[derive(Debug, Clone, PartialEq)]
pub struct Cannon<S: ArchivedDebug = Vec<ShellIndex>, N: ArchivedDebug = Vec<SoundIndex>> {
    /// Duration for the loader to load the gun
    pub reload_duration: Seconds,
    /// Duration for the gunner to aim, once the turret is oriented to the target, before firing
    pub aim_duration: Seconds,
    /// Gun inaccuracy, added to other shell fire inaccuracy factors
    pub inaccuracy: Inaccuracy,
    /// Shells this gun can fire
    pub compatible_shell: S,
    /// Gun shot sounds (one picked randomly at each shot)
    #[serde(default)]
    pub fire_sounds: N,
}

impl Cannon {
    pub fn pick_fire_sound(&self) -> Option<SoundIndex> {
        crate::sound::pick(&self.fire_sounds)
    }
}

/// Kind of vehicle weapon
#[oc_derive::archivable(serde)]
#[derive(Debug, Clone, PartialEq)]
pub enum VehicleWeaponKind<
    S: ArchivedDebug = Vec<ShellIndex>,
    N: ArchivedDebug + Default = Vec<SoundIndex>,
    W: ArchivedDebug = WeaponIndex,
> where
    Cannon<S, N>: ArchivedDebug,
{
    /// Main gun firing shells
    Cannon(Cannon<S, N>),
    /// Bullet weapon (like a machine gun) of `weapons.ron`: its ammunition, magazines, shots,
    /// sounds, aim and reload durations come from there. All guns fire in all directions.
    Gun {
        /// Weapon (by name in `.ron`)
        weapon: W,
        /// Rounds stored in the vehicle for this weapon at deployment (in addition to the
        /// initially filled magazine)
        rounds: u32,
    },
}

/// A vehicle weapon and the crew role operating it
#[oc_derive::archivable(serde)]
#[derive(Debug, Clone, PartialEq)]
pub struct VehicleWeapon<
    S: ArchivedDebug = Vec<ShellIndex>,
    N: ArchivedDebug + Default = Vec<SoundIndex>,
    W: ArchivedDebug = WeaponIndex,
> where
    Cannon<S, N>: ArchivedDebug,
    VehicleWeaponKind<S, N, W>: ArchivedDebug,
{
    /// Crew role operating this weapon
    pub operator: CrewRole,
    pub kind: VehicleWeaponKind<S, N, W>,
}

/// Vehicle weapon as written in vehicles.ron (references by name)
pub type VehicleWeaponRaw = VehicleWeapon<Vec<String>, Vec<String>, String>;

#[oc_derive::archivable(serde)]
#[derive(Debug, Clone, PartialEq)]
pub struct Vehicle<
    S: ArchivedDebug = Vec<ShellIndex>,
    N: ArchivedDebug + Default = Vec<SoundIndex>,
    W: ArchivedDebug = WeaponIndex,
> where
    Cannon<S, N>: ArchivedDebug,
    VehicleWeaponKind<S, N, W>: ArchivedDebug,
    VehicleWeapon<S, N, W>: ArchivedDebug,
    Vec<VehicleWeapon<S, N, W>>: ArchivedDebug,
{
    pub name: String,
    /// Row of this vehicle in the mod `sprites/vehicles.png` spritesheet
    pub row: u8,
    /// Existing Crew role for this vehicle
    pub crew: Vec<CrewRole>,
    /// Chassis (width, height), used for physics
    pub size: (Meters, Meters),
    /// Chassis height, used for physics
    pub height: Meters,
    /// Maximum chassis translation speed
    pub speed: MetersSeconds,
    /// Chassis rotation speed
    pub chassis_rotation_speed: DegreesPerSeconds,
    /// Turret rotation speed
    pub turret_rotation_speed: DegreesPerSeconds,
    /// Chassis resistance to shell penetration, by side
    pub structure: VehicleStructure,
    /// Projectiles ricochet on the vehicle armor
    #[serde(default = "crate::ricochet::Ricochet::armor")]
    pub ricochet: crate::ricochet::Ricochet,
    /// Weapons of the vehicle (at most one cannon), each operated by a crew role
    pub weapons: Vec<VehicleWeapon<S, N, W>>,
}

/// Vehicle as written in vehicles.ron (shells, sounds and weapons referenced by name)
pub type VehicleRaw = Vehicle<Vec<String>, Vec<String>, String>;

impl Vehicle {
    /// Main gun (the first cannon) and its index in `weapons`
    pub fn cannon(&self) -> Option<(VehicleWeaponIndex, &Cannon)> {
        self.weapons
            .iter()
            .enumerate()
            .find_map(|(i, weapon)| match &weapon.kind {
                VehicleWeaponKind::Cannon(cannon) => Some((i.into(), cannon)),
                VehicleWeaponKind::Gun { .. } => None,
            })
    }

    /// First gun operated by `role`: its index in `weapons` and its weapon
    pub fn gun_of(&self, role: CrewRole) -> Option<(VehicleWeaponIndex, WeaponIndex)> {
        self.weapons
            .iter()
            .enumerate()
            .find_map(|(i, weapon)| match &weapon.kind {
                VehicleWeaponKind::Gun { weapon: w, .. } if weapon.operator == role => {
                    Some((i.into(), *w))
                }
                _ => None,
            })
    }
}

pub fn load(path: &Path) -> Result<Vec<VehicleRaw>, Error> {
    let vehicles: Vec<VehicleRaw> = read_ron::<_, Error>(path, VEHICLES_RON)?;

    let mut names = HashSet::new();
    if let Some(vehicle) = vehicles.iter().find(|v| !names.insert(v.name.as_str())) {
        return Err(Error::DuplicateName(vehicle.name.clone()));
    }

    Ok(vehicles)
}

#[derive(Debug, Error)]
pub enum Error {
    #[error(transparent)]
    File(#[from] oc_root::format::FileError),
    #[error("Duplicate vehicle name: {0}")]
    DuplicateName(String),
}
