//! Vehicles examples on a real map with real tanks (copied from `std1` mod into `tests1`). They exist for humans to watch
//! (e.g. fire precision) and, with `--test` (requires the `test` feature), check each case
//! expectation (see `test` module).
#![allow(clippy::unwrap_used)]

use std::path::PathBuf;

use bevy::prelude::{Commands, On, Vec2};
use clap::{Parser, ValueEnum};
use oc_battle_gui::ingame::{GameConfigReceived, camera::move_::CenterCameraOn};
use oc_individual::{Individual, IndividualIndex, order::Order, squad::Squad};
use oc_mod::{Mod, shell::ShellIndex, vehicle::CrewRole};
use oc_root::{WorldConfig, geo::WorldVec2, side::Side};
use oc_utils::d2::Direction;
use oc_vehicle::{Ammo, Vehicle, VehicleIndex};
use oc_world::tile::Tile;
use tests::squad::TestSquad;

use crate::{
    logging, run,
    snapshot::SnapshotBuilder,
    utils::{self, Loaded},
};

const MOD: &str = "mods/tests1";

// Tank vs tank: two enemy tanks facing each other, without orders: they engage each other by
// themselves. Lets watch the fire precision.
const TVT_TANK1: &str = "M4 Sherman";
const TVT_TANK2: &str = "Panzer IV Ausf. H";
// Near (~156m), on demo2
const TVT_TANK1_POSITION: [f32; 2] = [664., 1075.];
const TVT_TANK2_POSITION: [f32; 2] = [692., 1857.];
// Far (480m), on world1
const TVTF_TANK1_POSITION: [f32; 2] = [250., 4650.];
const TVTF_TANK2_POSITION: [f32; 2] = [250., 2250.];
/// Shells count of each tank (its most penetrating compatible shell)
const TVT_SHELLS: u32 = 20;

// Tank vs infantry, on demo2 open field (west of the road, east of the orchard). M4 Sherman has a
// gunner (coaxial) gun, an operator gun and a commander gun.
const TVI_TANK: &str = "M4 Sherman";
/// Tank (side A) at south, facing north
const TVI_TANK_POSITION: [f32; 2] = [600., 1850.];
/// Enemy infantry (side B) center, 80m north of the tank
const TVI_INFANTRY_POSITION: [f32; 2] = [600., 1450.];
/// Enemy infantry members count, spread along a west-east line
const TVI_INFANTRY_COUNT: usize = 4;
/// Distance (pixels) between two infantry members
const TVI_INFANTRY_SPACING: f32 = 10.;
/// AP and HE shells count of the tank (both kinds, to watch the cannon picks HE on infantry)
const TVI_SHELLS: u32 = 10;
/// Gunner gun rounds when it must empty quickly: in its belt and stored in the vehicle (Browning
/// M1919A4 fires bursts of 6 rounds: a burst, a reload, a burst, then the cannon takes over). Few
/// rounds, else infantry is killed before the gun empties.
const TVI_GUN_SHORT_FILLED: u16 = 6;
const TVI_GUN_SHORT_STOCK: u32 = 6;
// Tank (side A) vs enemy tank (side B) and enemy infantry. Enemy tank has no shell: it is a
// target only (else it may destroy the tank before watching it)
const TVTI_ENEMY_TANK: &str = "Panzer IV Ausf. H";
const TVTI_ENEMY_TANK_POSITION: [f32; 2] = [650., 1400.];
const TVTI_INFANTRY_POSITION: [f32; 2] = [520., 1450.];
// Tank suppress (no enemy)
const TS_TARGET: [f32; 2] = [600., 1450.];
// Tank moving north (100m) while enemy infantry, 25m east of its path, is visible
const TM_START: [f32; 2] = [530., 1850.];
const TM_TARGET: [f32; 2] = [530., 1350.];
const TM_INFANTRY_POSITION: [f32; 2] = [655., 1600.];
/// Highest speed (multiplied by ten, see `WorldConfig::set_speed`) of `TankGunMoving`
#[cfg(feature = "debug")]
const TM_MAX_SPEED_RAW: u32 = 250;
// Tank (side A, at north facing south) vs enemy tank (side B, at south, without shells: a target
// only) which needs more than one round to be destroyed: M4 Sherman AP (0.65 penetration force)
// doesn't penetrate Tiger I front (0.71) but damages it (0.65 / 3 per hit), then penetrates it.
const TMR_TANK: &str = "M4 Sherman";
const TMR_ENEMY_TANK: &str = "Tiger I";
// Same as above but the enemy tank (facing south) shows its rear: Tiger I HE (0.38 penetration
// force) only penetrates Panzer IV rear (0.38), not its front (0.62) nor its sides (0.42).
// Destroyed in one round. Values of std1 mod: update them when it is rebalanced.
const TR_TANK: &str = "Tiger I";
const TR_ENEMY_TANK: &str = "Panzer IV Ausf. H";

#[derive(Parser, Debug, Clone)]
#[command(version, about, long_about = None)]
struct Args {
    #[arg()]
    case: TestCase,

    /// Exit with success when the case expectation is reached, error on failure or timeout
    #[arg(long, action)]
    test: bool,
}

#[allow(clippy::enum_variant_names)]
#[derive(Debug, Clone, Copy, ValueEnum)]
enum TestCase {
    /// Two enemy tanks engage each other: one of them is destroyed
    TankVsTank,
    /// Same as [`TestCase::TankVsTank`], far
    TankVsTankFar,
    /// Tank without order facing enemy infantry: guns (gunner coaxial, operator, commander) fire
    /// on it, cannon must not
    TankGunOnInfantry,
    /// Same as [`TestCase::TankGunOnInfantry`] but guns have no rounds: cannon fires HE shells
    /// (not AP) on infantry
    TankHeOnInfantry,
    /// Same as [`TestCase::TankGunOnInfantry`] but only the gunner gun has rounds (few): it
    /// reloads from the vehicle stock, empties, then gunner switches to cannon (HE)
    TankGunEmptiesThenCannon,
    /// Tank facing an enemy tank and (nearer) enemy infantry: gunner attacks the tank first (AP
    /// shells) before using its coaxial gun on infantry. Operator and commander guns fire on
    /// infantry only.
    TankVsTankAndInfantry,
    /// Tank ordered to suppress a position (no enemy): gunner, operator and commander guns fire on
    /// it
    TankGunSuppress,
    /// Tank ordered to move while enemy infantry is visible: guns fire on it during the move (with
    /// the vehicle moving inaccuracy)
    TankGunMoving,
    /// Tank destroys an enemy tank (facing it) in more than one round: first hits don't penetrate
    /// its front but damage it, until a hit penetrates it
    TankDestroyedInManyRounds,
    /// Tank destroys an enemy tank in one round by its rear, with a shell which doesn't penetrate
    /// its other sides
    TankDestroyedByRear,
}

impl TestCase {
    fn map(&self) -> &'static str {
        match self {
            TestCase::TankVsTank
            | TestCase::TankGunOnInfantry
            | TestCase::TankHeOnInfantry
            | TestCase::TankGunEmptiesThenCannon
            | TestCase::TankVsTankAndInfantry
            | TestCase::TankGunSuppress
            | TestCase::TankGunMoving
            | TestCase::TankDestroyedInManyRounds
            | TestCase::TankDestroyedByRear => "maps/demo2",
            TestCase::TankVsTankFar => "maps/world1",
        }
    }
}

/// Rounds of the vehicle guns at deployment
#[derive(Debug, Clone, Copy)]
enum GunsSetup {
    /// As defined by the mod (filled magazine and mod rounds stock)
    Mod,
    /// No round at all (empty magazines, no stock)
    Empty,
    /// Only the gunner gun has rounds: `filled` in its magazine (at most the mod one) and `stock`
    /// stored in the vehicle
    GunnerOnly { filled: u16, stock: u32 },
}

struct TankSetup {
    type_: &'static str,
    side: Side,
    position: WorldVec2,
    direction: Direction,
    /// Count of the most penetrating compatible shell (AP)
    shells: u32,
    /// Count of the least penetrating compatible shell (HE)
    he_shells: u32,
    guns: GunsSetup,
    orders: Vec<Order>,
}

impl TankSetup {
    fn new(type_: &'static str, side: Side, position: [f32; 2], direction: Direction) -> Self {
        Self {
            type_,
            side,
            position: WorldVec2::new(position[0], position[1]),
            direction,
            shells: 0,
            he_shells: 0,
            guns: GunsSetup::Mod,
            orders: vec![],
        }
    }

    fn with_shells(mut self, value: u32) -> Self {
        self.shells = value;
        self
    }

    fn with_he_shells(mut self, value: u32) -> Self {
        self.he_shells = value;
        self
    }

    fn with_guns(mut self, value: GunsSetup) -> Self {
        self.guns = value;
        self
    }

    fn with_orders(mut self, value: Vec<Order>) -> Self {
        self.orders = value;
        self
    }
}

pub fn main() -> Result<(), anyhow::Error> {
    logging::setup_logging()?;

    let args = Args::parse_from(crate::args());
    utils::ensure_test_feature(args.test);

    let mod_ = PathBuf::from(MOD);
    let map = PathBuf::from(args.case.map());
    let loaded = Loaded::new(&mod_, &map)?;
    let w = &world_config(loaded.w.clone(), &args);
    let mod__ = &loaded.mod_;
    let tiles = loaded.tiles(w)?;

    let tanks = tanks(&args);
    let mut individuals = crews(w, &tiles, mod__, &tanks);
    individuals.extend(infantry(w, &tiles, &args));
    let squads = squads(&individuals, &tanks);
    let vehicles = vehicles(w, &tiles, mod__, &tanks);
    let center = center(&tanks, &individuals);
    #[cfg(feature = "test")]
    let expect = test::Expect::new(mod__, &tanks, &individuals, &vehicles);
    let snapshot = SnapshotBuilder::fight(tiles, individuals, squads)
        .with_vehicles(vehicles)
        .build(w.clone(), mod__)?;

    run::Example::builder()
        .world(map)
        .mod_(mod_)
        .test_app_exit_code(args.test)
        .mute(args.test)
        .snapshot(snapshot)
        .install(Box::new(move |app: &mut bevy::app::App| {
            app.add_observer(move |_: On<GameConfigReceived>, mut commands: Commands| {
                commands.trigger(CenterCameraOn(center));
            });

            #[cfg(feature = "test")]
            if args.test {
                app.insert_resource(test::Args_(args.clone(), expect.clone()))
                    .add_systems(bevy::app::Update, test::end_when_success_or_failure);
            }
        }))
        .build()
        .run()?;

    Ok(())
}

fn world_config(w: WorldConfig, args: &Args) -> WorldConfig {
    #[cfg(feature = "debug")]
    let w = match args.case {
        TestCase::TankVsTank
        | TestCase::TankVsTankFar
        | TestCase::TankHeOnInfantry
        | TestCase::TankDestroyedInManyRounds
        | TestCase::TankDestroyedByRear
        | TestCase::TankGunEmptiesThenCannon => {
            w.with_debug_inaccuracy_spread(Some(oc_root::inaccuracy::Inaccuracy::ZERO))
        }
        _ => w,
    };

    // A gun must fire during the (100m) move: with a high speed (OC_SPEED, e2e tests), the move
    // ends before the visibility and aim latencies (not scaled by speed) let it fire
    #[cfg(feature = "debug")]
    if matches!(args.case, TestCase::TankGunMoving) {
        WorldConfig::set_speed(WorldConfig::speed_raw().min(TM_MAX_SPEED_RAW));
    }

    match args.case {
        TestCase::TankVsTank | TestCase::TankVsTankFar => w,
        // Prevent battle end by morale (infantry losses or enemy tank crew stunned by not
        // penetrating hits), to keep watching the tank fire
        TestCase::TankDestroyedInManyRounds
        | TestCase::TankDestroyedByRear
        | TestCase::TankGunOnInfantry
        | TestCase::TankHeOnInfantry
        | TestCase::TankGunEmptiesThenCannon
        | TestCase::TankVsTankAndInfantry
        | TestCase::TankGunSuppress
        | TestCase::TankGunMoving => w.with_morale_end_threshold(0.),
    }
}

fn tanks(args: &Args) -> Vec<TankSetup> {
    let infantry_tank = || {
        TankSetup::new(TVI_TANK, Side::A, TVI_TANK_POSITION, Direction::NORTH)
            .with_shells(TVI_SHELLS)
            .with_he_shells(TVI_SHELLS)
    };

    match args.case {
        // Tank 1 at north facing south, tank 2 at south facing north
        TestCase::TankVsTank => vec![
            TankSetup::new(TVT_TANK1, Side::A, TVT_TANK1_POSITION, Direction::SOUTH)
                .with_shells(TVT_SHELLS),
            TankSetup::new(TVT_TANK2, Side::B, TVT_TANK2_POSITION, Direction::NORTH)
                .with_shells(TVT_SHELLS),
        ],
        // Tank 1 at south facing north, tank 2 at north facing south
        TestCase::TankVsTankFar => vec![
            TankSetup::new(TVT_TANK1, Side::A, TVTF_TANK1_POSITION, Direction::NORTH)
                .with_shells(TVT_SHELLS),
            TankSetup::new(TVT_TANK2, Side::B, TVTF_TANK2_POSITION, Direction::SOUTH)
                .with_shells(TVT_SHELLS),
        ],
        TestCase::TankGunOnInfantry => vec![infantry_tank()],
        TestCase::TankHeOnInfantry => vec![infantry_tank().with_guns(GunsSetup::Empty)],
        TestCase::TankGunEmptiesThenCannon => {
            vec![infantry_tank().with_guns(GunsSetup::GunnerOnly {
                filled: TVI_GUN_SHORT_FILLED,
                stock: TVI_GUN_SHORT_STOCK,
            })]
        }
        // Enemy tank at north facing south
        TestCase::TankVsTankAndInfantry => vec![
            infantry_tank(),
            TankSetup::new(
                TVTI_ENEMY_TANK,
                Side::B,
                TVTI_ENEMY_TANK_POSITION,
                Direction::SOUTH,
            ),
        ],
        TestCase::TankGunSuppress => {
            vec![infantry_tank().with_orders(vec![Order::Suppress(TS_TARGET.into())])]
        }
        TestCase::TankGunMoving => vec![
            TankSetup::new(TVI_TANK, Side::A, TM_START, Direction::NORTH)
                .with_shells(TVI_SHELLS)
                .with_he_shells(TVI_SHELLS)
                .with_orders(vec![Order::MoveTo(TM_TARGET.into())]),
        ],
        // Enemy tank facing the tank
        TestCase::TankDestroyedInManyRounds => vec![
            TankSetup::new(TMR_TANK, Side::A, TVT_TANK1_POSITION, Direction::SOUTH)
                .with_shells(TVT_SHELLS),
            TankSetup::new(
                TMR_ENEMY_TANK,
                Side::B,
                TVT_TANK2_POSITION,
                Direction::NORTH,
            ),
        ],
        // Enemy tank showing its rear to the tank. Tank has HE shells only.
        TestCase::TankDestroyedByRear => vec![
            TankSetup::new(TR_TANK, Side::A, TVT_TANK1_POSITION, Direction::SOUTH)
                .with_he_shells(TVT_SHELLS),
            TankSetup::new(TR_ENEMY_TANK, Side::B, TVT_TANK2_POSITION, Direction::SOUTH),
        ],
    }
}

/// Middle of the tanks and infantry, to center the camera on
fn center(tanks: &[TankSetup], individuals: &[Individual]) -> WorldVec2 {
    let tanks = tanks.iter().map(|tank| Vec2::from(tank.position));
    let infantry = individuals
        .iter()
        .filter(|individual| !individual.is_embarked())
        .map(|individual| Vec2::new(individual.position.x, individual.position.y));
    let center = oc_utils::d2::centroid(tanks.chain(infantry)).unwrap_or(Vec2::ZERO);
    WorldVec2::new(center.x, center.y)
}

/// Full crew (all roles of the vehicle type) of each tank
fn crews(w: &WorldConfig, tiles: &[Tile], mod_: &Mod, tanks: &[TankSetup]) -> Vec<Individual> {
    let mut individuals = vec![];

    for (i, tank) in tanks.iter().enumerate() {
        let position = utils::on_ground(w, tiles, tank.position);
        for role in &mod_.vehicle_from_name(tank.type_).unwrap().crew {
            let individual = utils::soldier(w, tank.side, position)
                .with_embarked(Some((VehicleIndex(i as u64), *role)));
            individuals.push(individual);
        }
    }

    individuals
}

/// Enemy (side B) infantry members (unarmed), spread along a west-east line centered on the case
/// infantry position (if any)
fn infantry(w: &WorldConfig, tiles: &[Tile], args: &Args) -> Vec<Individual> {
    let center = match args.case {
        TestCase::TankGunOnInfantry
        | TestCase::TankHeOnInfantry
        | TestCase::TankGunEmptiesThenCannon => TVI_INFANTRY_POSITION,
        TestCase::TankVsTankAndInfantry => TVTI_INFANTRY_POSITION,
        TestCase::TankGunMoving => TM_INFANTRY_POSITION,
        TestCase::TankVsTank
        | TestCase::TankVsTankFar
        | TestCase::TankGunSuppress
        | TestCase::TankDestroyedInManyRounds
        | TestCase::TankDestroyedByRear => {
            return vec![];
        }
    };

    let width = (TVI_INFANTRY_COUNT - 1) as f32 * TVI_INFANTRY_SPACING;
    (0..TVI_INFANTRY_COUNT)
        .map(|i| {
            let x = center[0] - width / 2. + i as f32 * TVI_INFANTRY_SPACING;
            let position = utils::on_ground(w, tiles, WorldVec2::new(x, center[1]));
            utils::soldier(w, Side::B, position)
        })
        .collect()
}

/// One squad per tank crew (with the tank orders) and one squad for the infantry
fn squads(individuals: &[Individual], tanks: &[TankSetup]) -> Vec<Squad> {
    let mut squads: Vec<(Option<VehicleIndex>, Vec<IndividualIndex>)> = vec![];

    for (i, individual) in individuals.iter().enumerate() {
        let vehicle = individual.embarked.map(|(vehicle, _)| vehicle);
        match squads.last_mut() {
            Some((vehicle_, members)) if *vehicle_ == vehicle => {
                members.push(IndividualIndex(i as u64));
            }
            _ => squads.push((vehicle, vec![IndividualIndex(i as u64)])),
        }
    }

    squads
        .into_iter()
        .map(|(vehicle, members)| {
            let leader = &individuals[members[0].0 as usize];
            let orders = vehicle
                .map(|vehicle| tanks[vehicle.0 as usize].orders.clone())
                .unwrap_or_default();
            TestSquad::builder()
                .side(leader.side)
                .position(leader.position.into())
                .members(members)
                .orders(orders)
                .build()
                .make()
        })
        .collect()
}

fn vehicles(w: &WorldConfig, tiles: &[Tile], mod_: &Mod, tanks: &[TankSetup]) -> Vec<Vehicle> {
    tanks
        .iter()
        .map(|tank| {
            let type_ = mod_.vehicle_from_name(tank.type_).unwrap();
            let mut shells: Vec<(ShellIndex, u32)> = vec![];
            if tank.shells > 0 {
                shells.push((penetrating_shell(mod_, tank.type_, true), tank.shells));
            }
            if tank.he_shells > 0 {
                shells.push((penetrating_shell(mod_, tank.type_, false), tank.he_shells));
            }
            let mut vehicle = Vehicle::new(
                mod_,
                tank.side,
                type_.index(),
                oc_mod::illustration::IllustrationIndex(0),
                utils::on_ground(w, tiles, tank.position),
                vec![],
                tank.direction,
                Some(tank.direction),
            )
            .with_shells(shells);
            setup_guns(mod_, tank, &mut vehicle);
            vehicle
        })
        .collect()
}

/// Most (AP) or least (HE) penetrating compatible shell of the `type_` vehicle cannon
fn penetrating_shell(mod_: &Mod, type_: &str, most: bool) -> ShellIndex {
    let shells = mod_
        .vehicle_from_name(type_)
        .unwrap()
        .cannon()
        .unwrap()
        .1
        .compatible_shell
        .iter()
        .copied();
    let force = |shell: &ShellIndex| mod_.shell(*shell).penetration_force;
    match most {
        true => shells.max_by(|a, b| force(a).total_cmp(&force(b))),
        false => shells.min_by(|a, b| force(a).total_cmp(&force(b))),
    }
    .unwrap()
}

/// Apply the tank guns setup to the vehicle guns rounds
fn setup_guns(mod_: &Mod, tank: &TankSetup, vehicle: &mut Vehicle) {
    let type_ = mod_.vehicle_from_name(tank.type_).unwrap();
    let gunner_gun = type_.gun_of(CrewRole::Gunner).map(|(i, _)| i);

    for (i, state) in vehicle.weapons.iter_mut().enumerate() {
        let Ammo::Rounds { filled, .. } = state.ammo else {
            continue;
        };
        state.ammo = match tank.guns {
            GunsSetup::Mod => continue,
            GunsSetup::Empty => Ammo::Rounds {
                filled: 0,
                stock: 0,
            },
            GunsSetup::GunnerOnly {
                filled: filled_,
                stock,
            } if gunner_gun == Some(i.into()) => Ammo::Rounds {
                filled: filled.min(filled_),
                stock,
            },
            GunsSetup::GunnerOnly { .. } => Ammo::Rounds {
                filled: 0,
                stock: 0,
            },
        };
    }
}

#[cfg(feature = "test")]
mod test {
    use std::{
        sync::{
            Mutex,
            atomic::{AtomicBool, Ordering},
        },
        time::{Duration, Instant},
    };

    use bevy::prelude::*;
    use oc_battle_gui::{states::Game, world::World};
    use oc_individual::{Individual, IndividualIndex};
    use oc_mod::{
        Mod,
        shell::ShellIndex,
        vehicle::{CrewRole, VehicleWeaponIndex},
    };
    use oc_root::{Wcfg, geo::WorldVec2};
    use oc_utils::let_some;
    use oc_vehicle::{Vehicle, VehicleIndex, VehicleStructure};
    use oc_world_server::runner::update::ExplosionOrigin;

    use super::{
        Args, TM_START, TM_TARGET, TVI_INFANTRY_POSITION, TVTI_ENEMY_TANK_POSITION, TankSetup,
        TestCase, penetrating_shell,
    };

    /// The tested tank (side A, always the first one)
    const TANK: VehicleIndex = VehicleIndex(0);
    /// The enemy tank (side B, the second one, if any)
    const ENEMY_TANK: VehicleIndex = VehicleIndex(1);
    /// Distance (pixels, 20m) from its target under which a shell explosion is considered on it
    /// (target anticipation and fire inaccuracy)
    const EXPLOSION_TOLERANCE: f32 = 100.;
    /// Distance (pixels) from its start position from which the tank is considered moving
    const MOVING_TOLERANCE: f32 = 5.;

    /// Set once the gunner fired an AP shell on the enemy tank without having used its gun before
    /// (`TankVsTankAndInfantry`)
    static ENEMY_TANK_ATTACKED_FIRST: AtomicBool = AtomicBool::new(false);
    /// Set once a gun fired while the tank was moving (`TankGunMoving`)
    static FIRED_WHILE_MOVING: AtomicBool = AtomicBool::new(false);

    #[derive(Debug, Resource)]
    pub struct Args_(pub Args, pub Expect);

    /// Case data needed to check expectations
    #[derive(Debug, Clone)]
    pub struct Expect {
        /// Not embarked enemies
        infantry: Vec<IndividualIndex>,
        /// Tested tank AP and HE shells
        ap: ShellIndex,
        he: ShellIndex,
        /// Tested tank guns, by operating role
        gunner_gun: Option<VehicleWeaponIndex>,
        crew_guns: Vec<VehicleWeaponIndex>,
        /// Tested tank rounds count (filled and stock) of each weapon at deployment
        rounds: Vec<u32>,
        /// Tested tank AP shells count at deployment
        ap_shells: u32,
        /// Tested tank shells count (all types) at deployment
        shells: u32,
        /// Enemy tank (if any) structure at deployment
        enemy_structure: Option<VehicleStructure>,
    }

    /// Count of `shell` in `vehicle` cannon
    fn shells_count(vehicle: &Vehicle, shell: ShellIndex) -> u32 {
        vehicle
            .shells()
            .iter()
            .filter(|(s, _)| *s == shell)
            .map(|(_, count)| *count)
            .sum()
    }

    impl Expect {
        pub fn new(
            mod_: &Mod,
            tanks: &[TankSetup],
            individuals: &[Individual],
            vehicles: &[Vehicle],
        ) -> Self {
            let type_ = mod_.vehicle_from_name(tanks[0].type_).unwrap();
            let gun = |role| type_.gun_of(role).map(|(i, _)| i);
            Self {
                infantry: individuals
                    .iter()
                    .enumerate()
                    .filter(|(_, individual)| !individual.is_embarked())
                    .map(|(i, _)| IndividualIndex(i as u64))
                    .collect(),
                ap: penetrating_shell(mod_, tanks[0].type_, true),
                ap_shells: shells_count(
                    &vehicles[0],
                    penetrating_shell(mod_, tanks[0].type_, true),
                ),
                he: penetrating_shell(mod_, tanks[0].type_, false),
                shells: vehicles[0].shells().iter().map(|(_, count)| *count).sum(),
                gunner_gun: gun(CrewRole::Gunner),
                crew_guns: [CrewRole::Operator, CrewRole::Commander]
                    .into_iter()
                    .filter_map(gun)
                    .collect(),
                rounds: vehicles[0]
                    .weapons
                    .iter()
                    .map(|weapon| weapon.ammo.count())
                    .collect(),
                enemy_structure: vehicles.get(1).map(|vehicle| vehicle.structure),
            }
        }

        /// True if the tested tank `gun` fired (its rounds count decreased)
        fn fired(&self, tank: &Vehicle, gun: VehicleWeaponIndex) -> bool {
            let i = gun.0 as usize;
            tank.weapons[i].ammo.count() < self.rounds[i]
        }

        /// True if the tested tank fired an AP shell (a penetrating AP shell kills the crew of
        /// the hit vehicle without explosion)
        fn ap_fired(&self, tank: &Vehicle) -> bool {
            shells_count(tank, self.ap) < self.ap_shells
        }

        /// True if the tested tank cannon fired (its shells count decreased). Unlike server
        /// tracked explosions, it is read from the client world: so it is never seen before the
        /// gun updates the server sent earlier (ex. gunner gun emptied)
        fn cannon_fired(&self, tank: &Vehicle) -> bool {
            tank.shells().iter().map(|(_, count)| *count).sum::<u32>() < self.shells
        }

        /// True if the tested tank gunner gun fired
        fn gunner_fired(&self, tank: &Vehicle) -> bool {
            self.gunner_gun.is_some_and(|gun| self.fired(tank, gun))
        }

        /// True if any tested tank gun fired
        fn any_gun_fired(&self, tank: &Vehicle) -> bool {
            self.gunner_gun
                .iter()
                .chain(&self.crew_guns)
                .any(|gun| self.fired(tank, *gun))
        }

        /// True if the tested tank gunner gun has no more round
        fn gunner_gun_empty(&self, tank: &Vehicle) -> bool {
            self.gunner_gun
                .is_some_and(|gun| tank.weapons[gun.0 as usize].ammo.count() == 0)
        }
    }

    /// Case outcome at a frame
    enum Outcome {
        Pending,
        Success,
        Failure(String),
    }

    /// Exit with success code when case expectation is reached (and kept during one second), with
    /// error code on failure or when timeout is reached.
    pub fn end_when_success_or_failure(
        mut commands: Commands,
        game: Res<Game>,
        args: Res<Args_>,
        w: Res<Wcfg>,
        world: Res<World>,
        tracker: Res<crate::run::TrackerRes>,
    ) {
        let_some!(w = &w.0, return);
        static SUCCESS_SINCE: Mutex<Option<Instant>> = Mutex::new(None);
        let (args, expect) = (&args.0, &args.1);

        let speed = w.speed();
        let timeout = match args.case {
            // Turret rotation, aims, reloads and shell flights until a penetration
            TestCase::TankVsTank => Duration::from_secs(180),
            TestCase::TankVsTankFar => Duration::from_secs(300),
            // Guns kill (unarmed, standing) infantry in a few bursts
            TestCase::TankGunOnInfantry => Duration::from_secs(90),
            // Turret rotation, aim, then shell flight
            TestCase::TankHeOnInfantry | TestCase::TankVsTankAndInfantry => Duration::from_secs(60),
            // Two bursts, a reload, then cannon aim and shell flight
            TestCase::TankGunEmptiesThenCannon => Duration::from_secs(90),
            // Turret rotation and guns aim
            TestCase::TankGunSuppress => Duration::from_secs(30),
            // Visibility and guns aim during the move (100m)
            TestCase::TankGunMoving => Duration::from_secs(60),
            // Turret rotation, aims, reloads and shell flights until a penetration
            TestCase::TankDestroyedInManyRounds | TestCase::TankDestroyedByRear => {
                Duration::from_secs(180)
            }
        };
        // Real time floor: client startup and update latency don't scale with speed
        let timeout = timeout.div_f32(speed).max(Duration::from_secs(30));

        let_some!(tank = world.vehicle(TANK), return);
        let explosions = tracker.0.take().explosions.clone();
        let shell_explosions = |shell: ShellIndex| {
            explosions
                .iter()
                .filter(
                    move |(_, origin)| matches!(origin, ExplosionOrigin::Shell(s) if *s == shell),
                )
                .map(|(position, _)| *position)
        };
        let near = |position: WorldVec2, target: [f32; 2]| {
            Vec2::from(position).distance(target.into()) <= EXPLOSION_TOLERANCE
        };
        // Whether the first shell explosion of interest is an HE near the infantry (`true`) or an AP
        // (`false`). Explosions are tracked in order: at high speed, the client can check for the
        // first time after all HE shells are fired, the gunner then rightly falls back on AP
        // shells.
        let he_on_infantry_before_ap = || {
            explosions
                .iter()
                .find_map(|(position, origin)| match origin {
                    ExplosionOrigin::Shell(shell) if *shell == expect.ap => Some(false),
                    ExplosionOrigin::Shell(shell)
                        if *shell == expect.he && near(*position, TVI_INFANTRY_POSITION) =>
                    {
                        Some(true)
                    }
                    _ => None,
                })
        };
        let infantry_dead = || {
            expect.infantry.iter().all(|i| {
                world
                    .individual(*i)
                    .is_some_and(|individual| individual.status.is_dead())
            })
        };

        // Enemy tank destroyed, with whether its structure was damaged before (by not penetrating
        // hits: a penetrating hit destroys it without changing its structure)
        let enemy_destroyed = || {
            let enemy = world.vehicle(ENEMY_TANK)?;
            let initial = expect.enemy_structure?;
            enemy.destroyed.then_some(enemy.structure != initial)
        };

        let outcome = match args.case {
            TestCase::TankVsTank | TestCase::TankVsTankFar => {
                match (0..2).any(|i| world.vehicle(VehicleIndex(i)).is_some_and(|v| v.destroyed)) {
                    true => Outcome::Success,
                    false => Outcome::Pending,
                }
            }
            TestCase::TankGunOnInfantry => {
                if !explosions.is_empty() {
                    Outcome::Failure("cannon fired on infantry while guns have rounds".into())
                } else if expect.any_gun_fired(tank) && infantry_dead() {
                    Outcome::Success
                } else {
                    Outcome::Pending
                }
            }
            TestCase::TankHeOnInfantry => match he_on_infantry_before_ap() {
                Some(false) => Outcome::Failure("AP shell fired on infantry".into()),
                Some(true) => Outcome::Success,
                None => Outcome::Pending,
            },
            TestCase::TankGunEmptiesThenCannon => {
                // Compare client states only: server explosions are tracked before the client
                // receives the gun last rounds update (at high speed, the cannon aim and the
                // shell flight can be shorter than the client latency)
                if expect.cannon_fired(tank) && !expect.gunner_gun_empty(tank) {
                    Outcome::Failure("cannon fired while gunner gun has rounds".into())
                } else {
                    match he_on_infantry_before_ap() {
                        Some(false) => Outcome::Failure("AP shell fired on infantry".into()),
                        Some(true) => Outcome::Success,
                        None => Outcome::Pending,
                    }
                }
            }
            TestCase::TankVsTankAndInfantry => {
                // Gunner targets the enemy tank first (its crew), see `natural_target`
                let ap_on_tank = shell_explosions(expect.ap)
                    .any(|p| near(p, TVTI_ENEMY_TANK_POSITION))
                    || expect.ap_fired(tank);
                // A gun shot on infantry seen before (at a previous check) is a failure. At high
                // speed, the AP shot and the next gun burst can be received at once: AP fired
                // first (gunner only uses its gun once no enemy vehicle is targetable).
                if ap_on_tank {
                    ENEMY_TANK_ATTACKED_FIRST.store(true, Ordering::Relaxed);
                }
                if ENEMY_TANK_ATTACKED_FIRST.load(Ordering::Relaxed) {
                    Outcome::Success
                } else if expect.gunner_fired(tank) {
                    Outcome::Failure("gunner used its gun on infantry before attacking tank".into())
                } else if shell_explosions(expect.he).next().is_some() {
                    Outcome::Failure("gunner fired HE before attacking tank".into())
                } else {
                    Outcome::Pending
                }
            }
            TestCase::TankGunSuppress => {
                let guns: Vec<_> = expect.gunner_gun.iter().chain(&expect.crew_guns).collect();
                if !explosions.is_empty() {
                    Outcome::Failure("cannon fired while guns have rounds".into())
                } else if guns.len() == 3 && guns.iter().all(|gun| expect.fired(tank, **gun)) {
                    Outcome::Success
                } else {
                    Outcome::Pending
                }
            }
            TestCase::TankGunMoving => {
                let position = Vec2::from(WorldVec2::from(tank.position));
                let moving = position.distance(TM_START.into()) > MOVING_TOLERANCE
                    && position.distance(TM_TARGET.into()) > oc_vehicle::DESTINATION_TOLERANCE;
                if moving && expect.any_gun_fired(tank) {
                    FIRED_WHILE_MOVING.store(true, Ordering::Relaxed);
                }
                match FIRED_WHILE_MOVING.load(Ordering::Relaxed) {
                    true => Outcome::Success,
                    false => Outcome::Pending,
                }
            }
            TestCase::TankDestroyedInManyRounds => match enemy_destroyed() {
                Some(true) => Outcome::Success,
                Some(false) => Outcome::Failure("enemy tank destroyed in one round".into()),
                None => Outcome::Pending,
            },
            TestCase::TankDestroyedByRear => match enemy_destroyed() {
                Some(false) => Outcome::Success,
                Some(true) => {
                    Outcome::Failure("enemy tank hit without penetration before destroyed".into())
                }
                None => Outcome::Pending,
            },
        };

        let success = match outcome {
            Outcome::Failure(reason) => {
                eprintln!("❌ FAILED ! {reason} ({:?})", args.case);
                commands.write_message(bevy::app::AppExit::from_code(1));
                return;
            }
            Outcome::Success => true,
            Outcome::Pending => false,
        };

        let mut since = SUCCESS_SINCE.lock().unwrap();
        *since = match (success, *since) {
            (true, None) => Some(Instant::now()),
            (true, Some(since)) => Some(since),
            (false, _) => None,
        };

        if since.is_some_and(|since| since.elapsed().as_secs_f32() > 1. / speed) {
            println!("✅ SUCCESS ! ({:?})", args.case);
            commands.write_message(bevy::app::AppExit::from_code(0));
        } else if game.started.elapsed() > timeout {
            eprintln!("❌ FAILED ! Timeout reached ({:?})", args.case);
            commands.write_message(bevy::app::AppExit::from_code(1));
        }
    }
}
