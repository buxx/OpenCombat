use glam::Vec2;
use oc_mod::{
    Mod,
    illustration::IllustrationIndex,
    nature::Traversability,
    shell::ShellIndex,
    vehicle::{VehicleSide, VehicleWeaponIndex, VehicleWeaponKind},
};
use oc_physics::{Force, IgnoreSide, Physic, collision::Material, volume::Volume};
use oc_root::{
    WorldConfig,
    geo::{WorldVec2, WorldVec3},
    inaccuracy::{FactorKind, Inaccuracy},
    material::MaterialKind,
    side::Side,
    utils::Progress,
};
use oc_utils::d2::Direction;
use oc_utils::index::AtIndex;

pub mod network;

oc_utils::index_type! {
    pub struct VehicleIndex(pub u64);
}

/// Tolerance (pixels) to consider the vehicle reached its destination
pub const DESTINATION_TOLERANCE: f32 = 5.0;

#[oc_derive::archivable]
#[derive(Debug, PartialEq, Clone)]
pub struct Vehicle {
    pub side: Side,
    pub type_: oc_mod::vehicle::VehicleIndex,
    pub illustration: IllustrationIndex,
    pub position: WorldVec3,
    pub forces: Vec<Force>,
    pub chassis_direction: Direction,
    pub turret_direction: Option<Direction>,
    pub chassis_target: Option<Direction>,
    pub turret_target: Option<Direction>,
    pub destination: Option<WorldVec2>,
    /// State of each weapon, same index as the mod vehicle `weapons`
    pub weapons: Vec<WeaponState>,
    /// Current chassis resistance to shell penetration of each side (reduced by hits)
    pub structure: VehicleStructure,
    /// Vehicle destroyed
    pub destroyed: bool,
}

/// Current resistance to shell penetration (mod `PenetrationResistance` reduced by hits)
pub type CurrentPenetrationResistance = f32;

// FIXME: turret damaged, ytacks, etc
/// Current chassis resistance to shell penetration of each side
#[oc_derive::archivable]
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct VehicleStructure {
    pub front: CurrentPenetrationResistance,
    pub left: CurrentPenetrationResistance,
    pub right: CurrentPenetrationResistance,
    pub rear: CurrentPenetrationResistance,
}

impl From<&oc_mod::vehicle::VehicleStructure> for VehicleStructure {
    fn from(value: &oc_mod::vehicle::VehicleStructure) -> Self {
        Self {
            front: value.front,
            left: value.left,
            right: value.right,
            rear: value.rear,
        }
    }
}

impl VehicleStructure {
    pub fn get(&self, side: VehicleSide) -> CurrentPenetrationResistance {
        match side {
            VehicleSide::Front => self.front,
            VehicleSide::Left => self.left,
            VehicleSide::Right => self.right,
            VehicleSide::Rear => self.rear,
        }
    }

    /// Structure with `side` resistance reduced by `damage` (not under zero)
    pub fn damaged(mut self, side: VehicleSide, damage: f32) -> Self {
        let value = match side {
            VehicleSide::Front => &mut self.front,
            VehicleSide::Left => &mut self.left,
            VehicleSide::Right => &mut self.right,
            VehicleSide::Rear => &mut self.rear,
        };
        *value = (*value - damage).max(0.);
        self
    }
}

/// Ammunition of a vehicle weapon
#[oc_derive::archivable]
#[derive(Debug, Clone, PartialEq)]
pub enum Ammo {
    /// Cannon shells stored in the vehicle: count by shell type
    Shells(Vec<(ShellIndex, u32)>),
    /// Gun rounds: in the filled magazine (or belt) and stored in the vehicle
    Rounds { filled: u16, stock: u32 },
}

impl Ammo {
    /// Total count of shells or rounds (filled and stored)
    pub fn count(&self) -> u32 {
        match self {
            Ammo::Shells(shells) => shells.iter().map(|(_, count)| *count).sum(),
            Ammo::Rounds { filled, stock } => *filled as u32 + stock,
        }
    }
}

/// Runtime state of a vehicle weapon
#[oc_derive::archivable]
#[derive(Debug, Clone, PartialEq)]
pub struct WeaponState {
    pub reload_progress: Progress,
    pub aim_progress: Progress,
    pub ammo: Ammo,
}

impl WeaponState {
    /// State at deployment: cannon loaded without stored shell, gun with a filled magazine (first
    /// compatible one) and its stock of rounds
    pub fn initial(weapon: &oc_mod::vehicle::VehicleWeapon, mod_: &Mod) -> Self {
        let ammo = match &weapon.kind {
            VehicleWeaponKind::Cannon(_) => Ammo::Shells(vec![]),
            VehicleWeaponKind::Gun { weapon, rounds } => Ammo::Rounds {
                filled: mod_
                    .weapon(*weapon)
                    .magazines()
                    .first()
                    .map(|m| m.capacity())
                    .unwrap_or(0),
                stock: *rounds,
            },
        };

        Self {
            reload_progress: Progress::DONE,
            aim_progress: Progress::ZERO,
            ammo,
        }
    }

    pub fn loaded(&self) -> bool {
        self.reload_progress.is_done()
    }
}

#[oc_derive::archivable]
#[derive(Debug, Clone, PartialEq)]
pub enum Update {
    SetPosition(WorldVec3),
    SetForces(Vec<Force>),
    SetChassisOrientation(Direction),
    SetTurretDirection(Direction),
    SetChassisTarget(Option<Direction>),
    SetTurretTarget(Option<Direction>),
    SetDestination(Option<WorldVec2>),
    /// Reload progress of the weapon at given index
    SetReloadProgress(VehicleWeaponIndex, Progress),
    /// Aim progress of the weapon at given index
    SetAimProgress(VehicleWeaponIndex, Progress),
    /// Ammunition of the weapon at given index
    SetAmmo(VehicleWeaponIndex, Ammo),
    SetDestroyed(bool),
    SetStructure(VehicleStructure),
}

impl Vehicle {
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        mod_: &Mod,
        side: Side,
        type_: oc_mod::vehicle::VehicleIndex,
        illustration: IllustrationIndex,
        position: WorldVec3,
        forces: Vec<Force>,
        chassis_direction: Direction,
        turret_direction: Option<Direction>,
    ) -> Self {
        Self {
            side,
            type_,
            illustration,
            position,
            forces,
            chassis_direction,
            turret_direction,
            chassis_target: None,
            turret_target: None,
            destination: None,
            weapons: mod_
                .vehicle(type_)
                .weapons
                .iter()
                .map(|weapon| WeaponState::initial(weapon, mod_))
                .collect(),
            structure: (&mod_.vehicle(type_).structure).into(),
            destroyed: false,
        }
    }

    /// Cannon (main gun) reload progress
    pub fn with_reload_progress(mut self, value: Progress) -> Self {
        if let Some(i) = self.cannon_index() {
            self.weapons.at_mut(i).reload_progress = value;
        }
        self
    }

    /// Cannon (main gun) stored shells
    pub fn with_shells(mut self, value: Vec<(ShellIndex, u32)>) -> Self {
        if let Some(i) = self.cannon_index() {
            self.weapons.at_mut(i).ammo = Ammo::Shells(value);
        }
        self
    }

    fn cannon_index(&self) -> Option<VehicleWeaponIndex> {
        self.weapons
            .iter()
            .position(|weapon| matches!(weapon.ammo, Ammo::Shells(_)))
            .map(VehicleWeaponIndex::from)
    }

    /// Cannon (main gun) state and its index in `weapons`
    pub fn cannon(&self) -> Option<(VehicleWeaponIndex, &WeaponState)> {
        self.cannon_index().map(|i| (i, self.weapons.at(i)))
    }

    /// State of the weapon at `i` in `weapons`
    pub fn weapon(&self, i: VehicleWeaponIndex) -> Option<&WeaponState> {
        self.weapons.get_at(i)
    }

    /// Cannon stored shells (empty without cannon)
    pub fn shells(&self) -> &[(ShellIndex, u32)] {
        match self.cannon() {
            Some((
                _,
                WeaponState {
                    ammo: Ammo::Shells(shells),
                    ..
                },
            )) => shells,
            _ => &[],
        }
    }

    /// True if the cannon is loaded (false without cannon)
    pub fn loaded(&self) -> bool {
        self.cannon().is_some_and(|(_, cannon)| cannon.loaded())
    }

    /// Cannon aim progress (zero without cannon)
    pub fn aim_progress(&self) -> Progress {
        self.cannon()
            .map(|(_, cannon)| cannon.aim_progress)
            .unwrap_or(Progress::ZERO)
    }

    /// Total count of stored shells
    pub fn shells_count(&self) -> u32 {
        self.shells().iter().map(|(_, count)| *count).sum()
    }

    /// Label (for HUD) of what a crew member having `role` is doing in this vehicle. `gunner_loads`
    /// must be true when there is no loader (gunner loads the gun himself).
    pub fn crew_hud_label(
        &self,
        type_: &oc_mod::vehicle::Vehicle,
        role: oc_mod::vehicle::CrewRole,
        gunner_loads: bool,
    ) -> &'static str {
        use oc_mod::vehicle::CrewRole;

        /// Tolerance (radians) to consider a rotation as finished
        const ROTATED: f32 = 0.01;
        let rotating = |current: Direction, target: Option<Direction>| {
            target.is_some_and(|target| current.angle_to(&target).abs() > ROTATED)
        };

        if self.destroyed {
            return "Disabled";
        }

        match role {
            CrewRole::Driver => {
                if self.destination.is_some() {
                    "Driving"
                } else if rotating(self.chassis_direction, self.chassis_target) {
                    "Turning"
                } else {
                    "Idle"
                }
            }
            CrewRole::Gunner => {
                if !self.aim_progress().is_zero() {
                    "Aiming"
                } else if gunner_loads && !self.loaded() {
                    "Reloading"
                } else if self
                    .turret_direction
                    .is_some_and(|turret| rotating(turret, self.turret_target))
                {
                    "Rotating"
                } else if self.shells_count() == 0 {
                    "No ammo"
                } else {
                    "Idle"
                }
            }
            CrewRole::Loader => match self.loaded() {
                true => "Idle",
                false => "Loading",
            },
            CrewRole::Commander | CrewRole::Operator => {
                match type_.gun_of(role).and_then(|(i, _)| self.weapon(i)) {
                    Some(gun) => gun_hud_label(gun),
                    None if role == CrewRole::Commander => "Commanding",
                    None => "Operating",
                }
            }
            CrewRole::Passenger => "Passenger",
        }
    }

    pub fn apply(&mut self, update: &Update) {
        match update {
            Update::SetPosition(position) => self.position = *position,
            Update::SetForces(forces) => self.forces = forces.clone(),
            Update::SetChassisOrientation(direction) => self.chassis_direction = *direction,
            Update::SetTurretDirection(direction) => self.turret_direction = Some(*direction),
            Update::SetChassisTarget(direction) => self.chassis_target = *direction,
            Update::SetTurretTarget(direction) => self.turret_target = *direction,
            Update::SetDestination(destination) => self.destination = *destination,
            Update::SetReloadProgress(i, progress) => {
                if let Some(weapon) = self.weapons.get_at_mut(*i) {
                    weapon.reload_progress = *progress
                }
            }
            Update::SetAimProgress(i, progress) => {
                if let Some(weapon) = self.weapons.get_at_mut(*i) {
                    weapon.aim_progress = *progress
                }
            }
            Update::SetAmmo(i, ammo) => {
                if let Some(weapon) = self.weapons.get_at_mut(*i) {
                    weapon.ammo = ammo.clone()
                }
            }
            Update::SetStructure(structure) => self.structure = *structure,
            Update::SetDestroyed(destroyed) => {
                self.destroyed = *destroyed;
                if *destroyed {
                    // Destroyed vehicle stops moving and rotating
                    self.forces = vec![];
                    self.destination = None;
                    self.chassis_target = None;
                    self.turret_target = None;
                }
            }
        }
    }

    /// Chassis and turret directions after rotating `delta` seconds toward their targets (at `type_` rotation speeds).
    /// Turret is mounted on the chassis: it is carried by the chassis rotation, then rotates (relatively to
    /// the chassis) toward its target.
    pub fn rotate(
        &self,
        type_: &oc_mod::vehicle::Vehicle,
        delta: f32,
    ) -> (Direction, Option<Direction>) {
        let chassis = match self.chassis_target {
            Some(target) => self
                .chassis_direction
                .rotated_toward(&target, type_.chassis_rotation_speed.radians(delta)),
            None => self.chassis_direction,
        };
        let turret = self.turret_direction.map(|turret| {
            let carried = match chassis == self.chassis_direction {
                true => turret,
                false => {
                    let angle = self.chassis_direction.angle_to(&chassis);
                    let rotation = Direction::new(angle.cos(), angle.sin());
                    let (x, y) = rotation.rotate(turret.x, turret.y);
                    Direction::new(x, y)
                }
            };
            match self.turret_target {
                Some(target) => {
                    carried.rotated_toward(&target, type_.turret_rotation_speed.radians(delta))
                }
                None => carried,
            }
        });

        (chassis, turret)
    }

    /// Position after translating `delta` seconds with forces, stopping at destination. Ignore
    /// collisions: used by clients to animate vehicles between server updates.
    pub fn translate(&self, w: &WorldConfig, delta: f32) -> WorldVec3 {
        let mut position = self.position;

        for force in &self.forces {
            let Force::Translation(direction, speed) = force;
            let pixels = speed.pixels(delta, w);
            let mut next = WorldVec3::new(
                position.x + direction.x * pixels,
                position.y + direction.y * pixels,
                position.z,
            );

            if let Some(destination) = self.destination {
                let destination = Vec2::from(destination);
                let remaining = Vec2::from(WorldVec2::from(position)).distance(destination);
                if remaining <= pixels {
                    next = WorldVec3::new(destination.x, destination.y, position.z);
                }
            }

            position = next;
        }

        position
    }

    // WARNING: AT generated
    /// Whether `point` is on the chassis footprint (considering chassis orientation),
    /// enlarged by `tolerance` pixels on each side
    pub fn chassis_contains(
        &self,
        type_: &oc_mod::vehicle::Vehicle,
        w: &WorldConfig,
        point: WorldVec2,
        tolerance: f32,
    ) -> bool {
        let (width, length) = type_.size;
        let (half_width, half_length) = (width.pixels(w) / 2., length.pixels(w) / 2.);
        let forward = Vec2::new(self.chassis_direction.x, self.chassis_direction.y)
            .try_normalize()
            .unwrap_or(Vec2::new(Direction::NORTH.x, Direction::NORTH.y));
        let lateral = forward.perp();
        let to = Vec2::from(point) - Vec2::new(self.position.x, self.position.y);

        to.dot(forward).abs() <= half_length + tolerance
            && to.dot(lateral).abs() <= half_width + tolerance
    }

    pub fn hit_side(
        &self,
        type_: &oc_mod::vehicle::Vehicle,
        w: &WorldConfig,
        point: WorldVec2,
    ) -> VehicleSide {
        let (width, length) = type_.size;
        let (half_width, half_length) = (width.pixels(w) / 2., length.pixels(w) / 2.);
        let forward = Vec2::new(self.chassis_direction.x, self.chassis_direction.y)
            .try_normalize()
            .unwrap_or(Vec2::new(Direction::NORTH.x, Direction::NORTH.y));
        let lateral = forward.perp();
        let to = Vec2::from(point) - Vec2::new(self.position.x, self.position.y);
        let along = to.dot(forward) / half_length.max(f32::EPSILON);
        let across = to.dot(lateral) / half_width.max(f32::EPSILON);

        if along.abs() >= across.abs() {
            if along >= 0. {
                VehicleSide::Front
            } else {
                VehicleSide::Rear
            }
        } else if across >= 0. {
            // `perp` of forward is on the right (y axis goes down)
            VehicleSide::Right
        } else {
            VehicleSide::Left
        }
    }

    /// Whether the chassis occupies given altitude (pixels)
    pub fn occupies_z(&self, z: f32, w: &WorldConfig, mod_: &Mod) -> bool {
        z >= self.position.z && z <= self.position.z + mod_.vehicle(self.type_).height.pixels(w)
    }

    /// Position from where vehicle weapons fire (on top of the chassis)
    pub fn gun_point(&self, w: &WorldConfig, mod_: &Mod) -> WorldVec3 {
        let height = mod_.vehicle(self.type_).height.pixels(w);
        WorldVec3::new(self.position.x, self.position.y, self.position.z + height)
    }

    /// Inaccuracy added to vehicle weapons fire when the vehicle moves
    pub fn moving_inaccuracy(&self, w: &WorldConfig) -> Inaccuracy {
        match self.forces.is_empty() {
            true => Inaccuracy::ZERO,
            false => w.vehicle_moving_inaccuracy(),
        }
    }

    /// Fire spread factors of a vehicle weapon (`weapon_inaccuracy`) used by an operator with
    /// `operator_xp_inaccuracy`. Operator suppression is not part of it (vehicle protects its
    /// crew).
    pub fn inaccuracy_factors(
        &self,
        w: &WorldConfig,
        operator_xp_inaccuracy: Inaccuracy,
        weapon_inaccuracy: Inaccuracy,
    ) -> Vec<(FactorKind, Inaccuracy)> {
        vec![
            (FactorKind::Base, w.base_inaccuracy()),
            (FactorKind::Experience, operator_xp_inaccuracy),
            (FactorKind::Weapon, weapon_inaccuracy),
            (FactorKind::Moving, self.moving_inaccuracy(w)),
        ]
    }

    /// Chassis points an opposite individual can see: chassis center and corners (considering
    /// chassis orientation). Seeing one of them is seeing the vehicle.
    pub fn chassis_sight_points(&self, w: &WorldConfig, mod_: &Mod) -> Vec<WorldVec3> {
        let type_ = mod_.vehicle(self.type_);
        let (width, length) = type_.size;
        let (half_width, half_length) = (width.pixels(w) / 2., length.pixels(w) / 2.);
        let z = self.position.z + type_.height.pixels(w) / 2.;
        let forward = Vec2::new(self.chassis_direction.x, self.chassis_direction.y)
            .try_normalize()
            .unwrap_or(Vec2::new(Direction::NORTH.x, Direction::NORTH.y));
        let lateral = forward.perp();
        let center = Vec2::new(self.position.x, self.position.y);

        [(0., 0.), (1., 1.), (1., -1.), (-1., 1.), (-1., -1.)]
            .into_iter()
            .map(|(f, l)| {
                let point = center + forward * (f * half_length) + lateral * (l * half_width);
                WorldVec3::new(point.x, point.y, z)
            })
            .collect()
    }
}

/// HUD label of a crew member operating the gun `state`
fn gun_hud_label(state: &WeaponState) -> &'static str {
    if !state.aim_progress.is_zero() {
        "Firing"
    } else if state.ammo.count() == 0 {
        "No ammo"
    } else if !state.loaded() {
        "Reloading"
    } else {
        "Idle"
    }
}

impl Physic for Vehicle {
    fn position(&self, _: &WorldConfig) -> WorldVec3 {
        self.position
    }

    fn forces(&self, _: &WorldConfig) -> &Vec<Force> {
        &self.forces
    }

    fn volumes(
        &self,
        ref_: WorldVec3,
        _: bool,
        w: &WorldConfig,
        mod_: &Mod,
    ) -> Vec<(Volume, Traversability, Direction)> {
        // Chassis box, oriented with the chassis (width on x and length on y when facing north)
        let type_ = mod_.vehicle(self.type_);
        let (width, length) = type_.size;
        let cube = Volume::Cube {
            x: 0.,
            y: 0.,
            z: 0.,
            width: width.pixels(w),
            height: length.pixels(w),
            depth: type_.height.pixels(w),
        }
        .with_ref(ref_);

        vec![(
            cube,
            Traversability {
                individual: true,
                vehicle: false,
                projectile: false,
            },
            self.chassis_direction,
        )]
    }

    fn ignore_side(&self) -> IgnoreSide {
        IgnoreSide::None
    }

    fn side(&self) -> Option<Side> {
        Some(self.side)
    }

    fn ignore_underground(&self) -> bool {
        true
    }

    fn receive_z(&self) -> bool {
        true
    }

    fn want_stop(&self) -> Option<(WorldVec2, f32)> {
        self.destination.map(|d| (d, DESTINATION_TOLERANCE))
    }
}

impl<'a> oc_utils::collections::WithIds<VehicleIndex, &'a Vehicle> for &'a [Vehicle] {
    fn with_ids(&self) -> Vec<(VehicleIndex, &'a Vehicle)> {
        self.iter()
            .enumerate()
            .map(|(i, vehicle)| (VehicleIndex(i as u64), vehicle))
            .collect()
    }
}

impl Material for Vehicle {
    fn kind(&self) -> Option<MaterialKind> {
        Some(MaterialKind::Vehicle)
    }
}

#[cfg(test)]
mod tests {
    use oc_root::inaccuracy::spread;
    use oc_root::physics::{DegreesPerSeconds, Meters, MetersSeconds};

    use super::*;

    fn type_() -> oc_mod::vehicle::Vehicle {
        oc_mod::vehicle::Vehicle {
            name: "Tank".to_string(),
            row: 0,
            crew: vec![],
            size: (Meters(2.), Meters(4.)),
            height: Meters(2.),
            speed: MetersSeconds(2.),
            chassis_rotation_speed: DegreesPerSeconds(90.),
            turret_rotation_speed: DegreesPerSeconds(45.),
            structure: oc_mod::vehicle::VehicleStructure {
                front: 1.,
                left: 0.85,
                right: 0.85,
                rear: 0.8,
            },
            ricochet: oc_mod::ricochet::Ricochet::armor(),
            weapons: vec![],
        }
    }

    fn mod_() -> Mod {
        let path = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../mods/tests1");
        Mod::load(&path, None).unwrap()
    }

    fn vehicle() -> Vehicle {
        vehicle_of(&mod_(), "Tank1")
    }

    fn vehicle_of(mod_: &Mod, name: &str) -> Vehicle {
        Vehicle::new(
            mod_,
            Side::A,
            mod_.vehicle_from_name(name).unwrap().index(),
            IllustrationIndex(0),
            WorldVec3::new(10., 10., 0.),
            vec![],
            Direction::NORTH,
            Some(Direction::NORTH),
        )
    }

    #[test]
    fn initial_weapon_states() {
        // MgTank1 of tests1: cannon + 3 VehicleMg (Magazine1 capacity 5, rounds 10)
        let vehicle = vehicle_of(&mod_(), "MgTank1");

        assert_eq!(vehicle.weapons.len(), 4);
        assert_eq!(vehicle.weapons[0].ammo, Ammo::Shells(vec![]));
        assert_eq!(
            vehicle.weapons[1].ammo,
            Ammo::Rounds {
                filled: 5,
                stock: 10
            }
        );
        assert!(vehicle.weapons.iter().all(|w| w.loaded()));
        assert_eq!(
            vehicle.cannon().map(|(i, _)| i),
            Some(VehicleWeaponIndex(0))
        );
    }

    #[test]
    fn apply_indexed_updates() {
        let mut vehicle = vehicle_of(&mod_(), "MgTank1");

        vehicle.apply(&Update::SetAmmo(
            VehicleWeaponIndex(1),
            Ammo::Rounds {
                filled: 0,
                stock: 3,
            },
        ));
        vehicle.apply(&Update::SetReloadProgress(
            VehicleWeaponIndex(1),
            Progress::ZERO,
        ));

        assert_eq!(vehicle.weapons[1].ammo.count(), 3);
        assert!(!vehicle.weapons[1].loaded());
        // Cannon untouched
        assert!(vehicle.loaded());
    }

    #[test]
    fn commander_gun_hud_labels() {
        use oc_mod::vehicle::CrewRole;
        let mod_ = mod_();
        let mg_tank = mod_.vehicle_from_name("MgTank1").unwrap();
        let label = |vehicle: &Vehicle| vehicle.crew_hud_label(mg_tank, CrewRole::Commander, false);
        let mut mg = vehicle_of(&mod_, "MgTank1");
        let vehicle = &mut mg;

        assert_eq!(label(vehicle), "Idle");
        vehicle.weapons[3].aim_progress = Progress(0.5);
        assert_eq!(label(vehicle), "Firing");
        vehicle.weapons[3].aim_progress = Progress::ZERO;
        vehicle.weapons[3].reload_progress = Progress::ZERO;
        vehicle.weapons[3].ammo = Ammo::Rounds {
            filled: 0,
            stock: 5,
        };
        assert_eq!(label(vehicle), "Reloading");
        vehicle.weapons[3].ammo = Ammo::Rounds {
            filled: 0,
            stock: 0,
        };
        assert_eq!(label(vehicle), "No ammo");

        // Without gun
        let tank = super::tests::vehicle();
        let tank1 = mod_.vehicle_from_name("Tank1").unwrap();
        assert_eq!(
            tank.crew_hud_label(tank1, CrewRole::Commander, false),
            "Commanding"
        );
        assert_eq!(
            tank.crew_hud_label(tank1, CrewRole::Operator, false),
            "Operating"
        );
    }

    #[test]
    fn chassis_contains_oriented() {
        // Given: chassis (2m x 4m) facing est, so 4m along x and 2m along y
        let w = WorldConfig::new(100, 100);
        let type_ = type_();
        let mut vehicle = vehicle();
        vehicle.chassis_direction = Direction::EST;
        let (x, y) = (vehicle.position.x, vehicle.position.y);
        let ppm = w.geo_pixels_per_meters();

        // Then
        assert!(vehicle.chassis_contains(&type_, &w, WorldVec2::new(x, y), 0.));
        assert!(vehicle.chassis_contains(&type_, &w, WorldVec2::new(x + 1.9 * ppm, y), 0.));
        assert!(!vehicle.chassis_contains(&type_, &w, WorldVec2::new(x, y + 1.9 * ppm), 0.));
        assert!(vehicle.chassis_contains(&type_, &w, WorldVec2::new(x, y + 1.9 * ppm), ppm));
    }

    #[test]
    fn hit_side_oriented() {
        // Given: chassis (2m x 4m) facing est
        let w = WorldConfig::new(100, 100);
        let type_ = type_();
        let mut vehicle = vehicle();
        vehicle.chassis_direction = Direction::EST;
        let (x, y) = (vehicle.position.x, vehicle.position.y);
        let ppm = w.geo_pixels_per_meters();
        let side = |dx: f32, dy: f32| {
            vehicle.hit_side(&type_, &w, WorldVec2::new(x + dx * ppm, y + dy * ppm))
        };

        // Then: front is est, rear west, right south (y down) and left north
        assert_eq!(side(2.2, 0.), VehicleSide::Front);
        assert_eq!(side(-2.2, 0.5), VehicleSide::Rear);
        assert_eq!(side(1.5, 1.2), VehicleSide::Right);
        assert_eq!(side(-1.5, -1.2), VehicleSide::Left);
    }

    #[test]
    fn structure_damaged() {
        let structure = VehicleStructure {
            front: 1.,
            left: 0.85,
            right: 0.85,
            rear: 0.8,
        };

        let damaged = structure.damaged(VehicleSide::Left, 0.25);
        assert_eq!(damaged.left, 0.6);
        assert_eq!(damaged.front, 1.);
        assert_eq!(damaged.right, 0.85);
        assert_eq!(damaged.rear, 0.8);
        assert_eq!(structure.damaged(VehicleSide::Rear, 2.).rear, 0.);
    }

    #[test]
    fn destroyed_stops_vehicle() {
        // Given: moving and rotating vehicle
        let mut vehicle = vehicle();
        vehicle.forces = vec![Force::Translation(
            WorldVec3::new(0., 1., 0.),
            MetersSeconds(2.),
        )];
        vehicle.destination = Some(WorldVec2::new(10., 50.));
        vehicle.chassis_target = Some(Direction::EST);
        vehicle.turret_target = Some(Direction::EST);

        // When
        vehicle.apply(&Update::SetDestroyed(true));

        // Then
        assert!(vehicle.destroyed);
        assert!(vehicle.forces.is_empty());
        assert_eq!(vehicle.destination, None);
        assert_eq!(vehicle.chassis_target, None);
        assert_eq!(vehicle.turret_target, None);
    }

    #[test]
    fn rotate_toward_targets() {
        // Given: chassis and turret must rotate to est (90°)
        let mut vehicle = vehicle();
        vehicle.chassis_target = Some(Direction::EST);
        vehicle.turret_target = Some(Direction::EST);

        // When: a quarter of second
        let (chassis, turret) = vehicle.rotate(&type_(), 0.25);

        // Then: chassis rotated 22.5°, turret carried by chassis (22.5°) plus its own 11.25°
        assert!((Direction::NORTH.angle_to(&chassis).abs() - 22.5f32.to_radians()).abs() < 1e-4);
        let turret = turret.unwrap();
        assert!((Direction::NORTH.angle_to(&turret).abs() - 33.75f32.to_radians()).abs() < 1e-4);

        // When: enough time, targets are reached
        let (chassis, turret) = vehicle.rotate(&type_(), 2.);
        assert_eq!(chassis, Direction::EST);
        assert_eq!(turret, Some(Direction::EST));
    }

    #[test]
    fn turret_follows_chassis_rotation() {
        // Given: turret without target, chassis must rotate to est (90°)
        let mut vehicle = vehicle();
        vehicle.turret_direction = Some(Direction::WEST);
        vehicle.chassis_target = Some(Direction::EST);

        // When: half a second
        let (chassis, turret) = vehicle.rotate(&type_(), 0.5);

        // Then: turret rotated as much as the chassis (45° clockwise)
        let turret = turret.unwrap();
        assert!((Direction::NORTH.angle_to(&chassis) - 45f32.to_radians()).abs() < 1e-4);
        assert!((Direction::WEST.angle_to(&turret) - 45f32.to_radians()).abs() < 1e-4);
    }

    #[test]
    fn turret_compensates_chassis_rotation_to_keep_target() {
        // Given: turret on its target (north) while chassis rotates to est
        let mut vehicle = vehicle();
        vehicle.chassis_target = Some(Direction::EST);
        vehicle.turret_target = Some(Direction::NORTH);
        let type_ = oc_mod::vehicle::Vehicle {
            chassis_rotation_speed: DegreesPerSeconds(30.),
            ..type_()
        };

        // When
        let (_, turret) = vehicle.rotate(&type_, 0.5);

        // Then: turret faster than chassis, it stays on target
        assert_eq!(turret, Some(Direction::NORTH));
    }

    #[test]
    fn rotate_without_turret() {
        let mut vehicle = vehicle();
        vehicle.turret_direction = None;
        vehicle.turret_target = Some(Direction::EST);

        let (chassis, turret) = vehicle.rotate(&type_(), 1.);

        assert_eq!(chassis, Direction::NORTH);
        assert_eq!(turret, None);
    }

    #[test]
    fn translate_stops_at_destination() {
        // Given: 1 pixel per meter, moving north at 2m/s
        let w = WorldConfig::new(100, 100).with_geo_pixels_per_meters(1.);
        let mut vehicle = vehicle();
        vehicle.forces = vec![Force::Translation(
            WorldVec3::new(0., 1., 0.),
            MetersSeconds(2.),
        )];

        // When / Then: free translation
        assert_eq!(vehicle.translate(&w, 1.), WorldVec3::new(10., 12., 0.));

        // When / Then: stops on destination
        vehicle.destination = Some(WorldVec2::new(10., 11.));
        assert_eq!(vehicle.translate(&w, 1.), WorldVec3::new(10., 11., 0.));
    }

    #[test]
    fn gun_point_is_on_top_of_chassis() {
        let w = WorldConfig::new(100, 100);
        let mod_ = mod_();
        let vehicle = vehicle_of(&mod_, "Tank1");
        let height = mod_.vehicle(vehicle.type_).height.pixels(&w);

        assert_eq!(
            vehicle.gun_point(&w, &mod_),
            WorldVec3::new(10., 10., height)
        );
    }

    #[test]
    fn inaccuracy_factors_with_moving_vehicle() {
        let w = WorldConfig::new(100, 100);
        let mut vehicle = vehicle();
        let factors =
            |vehicle: &Vehicle| vehicle.inaccuracy_factors(&w, Inaccuracy(0.5), Inaccuracy(2.0));

        assert_eq!(
            factors(&vehicle),
            vec![
                (FactorKind::Base, w.base_inaccuracy()),
                (FactorKind::Experience, Inaccuracy(0.5)),
                (FactorKind::Weapon, Inaccuracy(2.0)),
                (FactorKind::Moving, Inaccuracy(0.0)),
            ]
        );
        vehicle.forces = vec![Force::Translation(
            WorldVec3::new(0., 1., 0.),
            MetersSeconds(2.),
        )];
        assert_eq!(
            spread(&factors(&vehicle)),
            w.base_inaccuracy() + Inaccuracy(0.5 + 2.0) + w.vehicle_moving_inaccuracy()
        );
    }
}
