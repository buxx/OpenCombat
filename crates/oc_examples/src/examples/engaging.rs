#![allow(clippy::unwrap_used)]

use std::{path::PathBuf, sync::atomic::AtomicBool};
#[cfg(feature = "test")]
use std::{
    sync::{Mutex, atomic::Ordering},
    time::{Duration, Instant},
};

use bevy::prelude::*;

use crate::{
    logging, run,
    snapshot::SnapshotBuilder,
    utils::{self, Loaded, armed_soldier, soldier, squad},
};
use clap::{Parser, ValueEnum};
#[cfg(feature = "test")]
use oc_battle_gui::{
    entity::individual::IndividualIndex,
    ingame::{
        individual::{
            Gesture, SetBehaviorEvent, SetGestureEvent, SetMagazinesEvent, SetStatusEvent,
            SetWeaponsEvent, Status,
        },
        input::{left_click::order::engage_target, projectile::InsertProjectileEvent},
        vehicle::VehicleTurret,
    },
    network::output::ToServerEvent,
    states::Game,
    world::World,
};
use oc_individual::order::Order;
#[cfg(feature = "test")]
use oc_network::ToServer;
#[cfg(feature = "test")]
use oc_root::Wcfg;
use oc_root::{
    WorldConfig,
    geo::{WorldVec2, WorldVec3},
    side::Side,
    utils::Frequency,
};
use oc_utils::d2::Direction;
#[cfg(feature = "test")]
use oc_utils::{let_some, true_};
use oc_vehicle::{Vehicle, VehicleIndex};
use tests::{
    individual::TestIndividual,
    squad::TestSquad,
    weapons::{TestWeapon, TestWeapons},
};

const SUPPRESS_FIRE_MAGAZINES: usize = 2;

#[cfg(feature = "test")]
const AFTER_SUCCESS_WAIT: Duration = Duration::from_secs(1);

#[derive(Parser, Debug, Clone)]
#[command(version, about, long_about = None)]
struct Args {
    #[arg()]
    case: TestCase,

    #[arg(long, action)]
    test: bool,

    /// All shots are precise (true when --test)
    #[arg(long, action)]
    precise: bool,
}

#[cfg(feature = "test")]
impl Args {
    fn timeout(&self) -> Duration {
        match self.case {
            TestCase::Direct
            | TestCase::Direct2
            | TestCase::EngageOneByOne
            | TestCase::FarMachineGun
            | TestCase::Hedge => Duration::from_secs(10),
            TestCase::Suppressed | TestCase::SuppressFire => Duration::from_secs(45),
            TestCase::MoveToHiding | TestCase::MoveToHidingThenDiscover => Duration::from_secs(30),
            TestCase::EngageWhileRunning => Duration::from_secs(45),
            TestCase::EngageTankWithAntiTank
            | TestCase::EngageTankOrderWithBazookaTeam
            | TestCase::EngageLostTankWithBazookaTeam => Duration::from_secs(30),
            TestCase::MortarTeam => Duration::from_secs(60),
        }
    }
}

#[derive(Debug, Clone, Copy, ValueEnum)]
enum TestCase {
    Direct,
    Direct2,
    EngageOneByOne,
    FarMachineGun,
    Hedge,
    Suppressed,
    SuppressFire,
    MoveToHiding,
    MoveToHidingThenDiscover,
    /// Squad of two soldiers running and firing on an (unarmed) enemy
    EngageWhileRunning,
    /// Soldier owning a rifle and an anti-tank weapon (bazooka) engages an enemy tank: he must use
    /// the anti-tank weapon (rifle can't target the tank crew) and destroy the tank
    EngageTankWithAntiTank,
    /// Bazooka team (bazooka gunner owning a carbine, and a rifleman assistant) receives (during
    /// the game, like given by the player by clicking on the vehicle) an engage order on an enemy
    /// static tank: the bazooka must be fired and no bullet must be fired on the tank (primary
    /// weapons are useless against a tank)
    EngageTankOrderWithBazookaTeam,
    /// Bazooka team ordered to engage an enemy tank seen through a hedge gap. The tank then moves
    /// behind the hedge (its crew become traces): no bullet must be fired on the trace (suppress
    /// fire uses primary weapons, useless against a tank)
    EngageLostTankWithBazookaTeam,
    /// M2 mortar team (std1) with its assistant 20m away, an enemy 60m away: the gunner sets the
    /// mortar up and fires on the enemy, the assistant joins the gunner
    MortarTeam,
}

/// Soldier armed with a rifle and an anti-tank weapon (std1 mod)
const AT_RIFLE: &str = "M1 Garand";
const AT_WEAPON: &str = "M1A1 Bazooka";
const AT_ROUND: &str = "M6A3 rocket";
const AT_SOLDIER: [f32; 3] = [250., 350., 0.];
/// Enemy tank (without shells, to not fire back) at 40m (200px) of the soldier
const AT_TANK_TYPE: &str = "M4 Sherman";
const AT_TANK: [f32; 2] = [250., 150.];
/// Bazooka team members: individuals 0 (gunner) and 1 (assistant)
#[cfg(feature = "test")]
const BT_TEAM: [oc_individual::IndividualIndex; 2] = [
    oc_individual::IndividualIndex(0),
    oc_individual::IndividualIndex(1),
];
/// Bazooka team (std1 mod "Bazooka team" squad)
const BT_GUNNER_PRIMARY: &str = "M1 Carbine";
const BT_GUNNER_MAGAZINE: &str = "M1Carbine15x";
const BT_ASSISTANT_PRIMARY: &str = "M1 Garand";
const BT_ASSISTANT_MAGAZINE: &str = "Garand8x";
const BT_GUNNER: [f32; 3] = [250., 350., 0.];
const BT_ASSISTANT: [f32; 3] = [260., 350., 0.];
/// Static enemy tank, at 40m of the team
const BT_TANK: [f32; 2] = [250., 150.];
/// Enemy tank in the hedge gap (visible from the team), then moving north behind the hedge
const BT_LOST_TANK: [f32; 2] = [430., 360.];
const BT_LOST_TANK_DESTINATION: [f32; 2] = [430., 60.];
/// M2 mortar team (std1 mod "M2 mortar team" squad): assistant 20m (100px) from the gunner, and an
/// unarmed enemy 60m (300px) north of the gunner
const MT_MORTAR: &str = "M2 60mm mortar";
const MT_BOMB: &str = "M49A2 bomb";
const MT_GUNNER: [f32; 3] = [250., 400., 0.];
const MT_ASSISTANT: [f32; 3] = [350., 400., 0.];
const MT_ENEMY: [f32; 3] = [250., 100., 0.];
/// No bullet must be fired during this duration
#[cfg(feature = "test")]
const BT_NO_BULLET_DURATION: f32 = 15.;

pub fn main() -> Result<(), anyhow::Error> {
    logging::setup_logging()?;

    let args = Args::parse_from(crate::args());
    utils::ensure_test_debug_features(args.test);

    let mod_ = match args.case {
        TestCase::Direct
        | TestCase::Direct2
        | TestCase::EngageOneByOne
        | TestCase::FarMachineGun
        | TestCase::Hedge
        | TestCase::Suppressed
        | TestCase::SuppressFire
        | TestCase::EngageWhileRunning => PathBuf::from("mods/tests1"),
        TestCase::MoveToHiding
        | TestCase::MoveToHidingThenDiscover
        | TestCase::EngageTankWithAntiTank
        | TestCase::EngageTankOrderWithBazookaTeam
        | TestCase::EngageLostTankWithBazookaTeam
        | TestCase::MortarTeam => PathBuf::from("mods/std1"),
    };
    let map = PathBuf::from("maps/meadow1");
    let loaded = Loaded::new(&mod_, &map)?;
    let tiles = loaded.tiles(&loaded.w)?;
    let Loaded {
        mod_: mod__,
        map: map_,
        w,
        ..
    } = loaded;
    let w = w.with_visibilities_tick(Frequency::new(2.0)); // To ensure one shot and test it

    // For som cases, apply perfect accuracy
    #[cfg(feature = "debug")]
    let w = match args.test || args.precise {
        true => w.with_debug_inaccuracy_spread(Some(oc_root::inaccuracy::Inaccuracy::ZERO)),
        false => w,
    };

    // For some case (and when test) increase the individual tick rate
    let w = match args.case {
        TestCase::Direct
        | TestCase::Direct2
        | TestCase::EngageOneByOne
        | TestCase::MoveToHiding
        | TestCase::MoveToHidingThenDiscover
        | TestCase::EngageWhileRunning
        | TestCase::EngageTankWithAntiTank
        | TestCase::EngageTankOrderWithBazookaTeam
        | TestCase::EngageLostTankWithBazookaTeam
        | TestCase::MortarTeam => w,
        TestCase::FarMachineGun
        | TestCase::Suppressed
        | TestCase::SuppressFire
        | TestCase::Hedge => match args.test {
            true => w.with_individual_tick(Frequency::new(10.0)),
            false => w,
        },
    };

    // For some case, enable the immortal settings
    #[cfg(feature = "debug")]
    let w = match args.case {
        TestCase::Direct
        | TestCase::Direct2
        | TestCase::EngageOneByOne
        | TestCase::FarMachineGun
        | TestCase::Hedge
        | TestCase::SuppressFire
        | TestCase::MoveToHiding
        | TestCase::EngageTankWithAntiTank
        | TestCase::EngageTankOrderWithBazookaTeam
        | TestCase::EngageLostTankWithBazookaTeam => w,
        // Immortal to let each soldier fire on the enemy (first hit would kill it). For mortar
        // team, the battle would end (no more enemy) before the assistant joins the gunner.
        TestCase::Suppressed | TestCase::EngageWhileRunning => w.with_debug_immortality(true),
        // std1 M2 bomb shrapnel radius (39m) plus the full observer opacity scatter (cap 3.0 *
        // 10m) exceed the enemy distance (60m): the gunner itself is a friend near the target and
        // automatic fire is refused. Limit the opacity part of the safety radius.
        TestCase::MortarTeam => w
            .with_debug_immortality(true)
            .with_mortar_opacity_cap(1.0),
        // Hidden enemies are discovered from inside the melee distance: (random) hand to hand
        // combat would kill the (running, so tired) shooters before both enemies are discovered
        TestCase::MoveToHidingThenDiscover => w.with_melee_distance(oc_root::physics::Meters(0.0)),
    };

    let individuals = individuals(&w, &mod__, &args);
    let squads = squads(&individuals, &args);
    let vehicles = vehicles(&w, &mod__, &tiles, &args);
    let snapshot = SnapshotBuilder::fight(map_, individuals, squads)
        .with_vehicles(vehicles)
        .build(w, &mod__)?;

    let example = run::Example::builder()
        .world(map)
        .mod_(mod_)
        .snapshot(snapshot)
        .test_app_exit_code(args.test)
        .mute(args.test);

    #[cfg(feature = "test")]
    let example = example.install(Box::new(install));

    example.build().run()?;

    if args.test {
        utils::test_result(&SUCCESS)?;
    }

    Ok(())
}

fn individuals(w: &WorldConfig, mod_: &oc_mod::Mod, args: &Args) -> Vec<oc_individual::Individual> {
    let armed = |side, position: [f32; 3], weapon| armed_soldier(w, mod_, side, position, weapon);
    const MOSIN: &str = "Mosin Nagant M1924";

    match args.case {
        TestCase::Direct => vec![
            armed(Side::A, [250., 250., 0.], "Weapon3"),
            soldier(w, Side::B, [250., 150., 0.]),
        ],
        TestCase::Direct2 | TestCase::EngageOneByOne => vec![
            armed(Side::A, [250., 250., 0.], "Weapon3"),
            soldier(w, Side::B, [250., 150., 0.]),
            soldier(w, Side::B, [260., 150., 0.]),
        ],
        TestCase::FarMachineGun => vec![
            armed(Side::A, [350., 450., 0.], "FullFast"),
            soldier(w, Side::B, [50., 50., 0.]),
        ],
        TestCase::Suppressed => std::iter::once(armed(Side::A, [104., 311., 0.], "Weapon3"))
            .chain((0..10).map(|i| armed(Side::B, [387., 160. + i as f32 * 30., 0.], "FullFast")))
            .collect(),
        TestCase::SuppressFire => {
            let magazine = mod_
                .magazines
                .iter()
                .find(|m| m.name() == "Magazine1")
                .unwrap()
                .index();
            vec![
                TestIndividual::builder()
                    .side(Side::A)
                    .position(WorldVec3::new(104., 311., 0.))
                    .weapons(utils::armed(mod_, "Weapon3"))
                    .magazines(vec![magazine; SUPPRESS_FIRE_MAGAZINES])
                    .build()
                    .make(w),
            ]
        }
        TestCase::Hedge => vec![
            soldier(w, Side::A, [104., 311., 0.]),
            armed(Side::B, [387., 160., 0.], "Weapon3"),
        ],
        TestCase::MoveToHiding => vec![
            armed(Side::A, [119., 92., 0.], MOSIN),
            armed(Side::A, [119., 99., 0.], MOSIN),
            armed(Side::B, [389., 64., 0.], MOSIN),
            armed(Side::B, [389., 71., 0.], MOSIN),
        ],
        TestCase::MoveToHidingThenDiscover => vec![
            armed(Side::A, [119., 92., 0.], MOSIN),
            armed(Side::A, [119., 99., 0.], MOSIN),
            soldier(w, Side::B, [389., 64., 0.]),
            soldier(w, Side::B, [389., 71., 0.]),
        ],
        TestCase::EngageWhileRunning => vec![
            armed(Side::A, [100., 250., 0.], "Weapon3"),
            armed(Side::A, [100., 265., 0.], "Weapon3"),
            soldier(w, Side::B, [300., 150., 0.]),
        ],
        TestCase::EngageTankWithAntiTank => {
            let round = mod_.magazine_from_name(AT_ROUND).unwrap().index();
            let weapons = TestWeapons::builder()
                .primary(TestWeapon::filled(mod_, AT_RIFLE).make())
                .anti_tank(TestWeapon::filled(mod_, AT_WEAPON).make())
                .build()
                .make();
            let soldier_ = TestIndividual::builder()
                .side(Side::A)
                .position(WorldVec3::from(AT_SOLDIER))
                .weapons(weapons)
                .magazines(vec![round; 2])
                .build()
                .make(w);
            std::iter::once(soldier_)
                .chain(tank_crew(w, mod_, AT_TANK))
                .collect()
        }
        TestCase::EngageTankOrderWithBazookaTeam | TestCase::EngageLostTankWithBazookaTeam => {
            let tank = match args.case {
                TestCase::EngageLostTankWithBazookaTeam => BT_LOST_TANK,
                _ => BT_TANK,
            };
            let magazine = |name| mod_.magazine_from_name(name).unwrap().index();
            let gunner = TestIndividual::builder()
                .side(Side::A)
                .position(WorldVec3::from(BT_GUNNER))
                .weapons(
                    TestWeapons::builder()
                        .primary(TestWeapon::filled(mod_, BT_GUNNER_PRIMARY).make())
                        .anti_tank(TestWeapon::filled(mod_, AT_WEAPON).make())
                        .build()
                        .make(),
                )
                .magazines(vec![
                    magazine(BT_GUNNER_MAGAZINE),
                    magazine(AT_ROUND),
                    magazine(AT_ROUND),
                ])
                .build()
                .make(w);
            let assistant = TestIndividual::builder()
                .side(Side::A)
                .position(WorldVec3::from(BT_ASSISTANT))
                .weapons(
                    TestWeapons::builder()
                        .primary(TestWeapon::filled(mod_, BT_ASSISTANT_PRIMARY).make())
                        .build()
                        .make(),
                )
                .magazines(vec![magazine(BT_ASSISTANT_MAGAZINE); 2])
                .build()
                .make(w);
            std::iter::once(gunner)
                .chain(std::iter::once(assistant))
                .chain(tank_crew(w, mod_, tank))
                .collect()
        }
        TestCase::MortarTeam => {
            let bomb = mod_.magazine_from_name(MT_BOMB).unwrap().index();
            let gunner = TestIndividual::builder()
                .side(Side::A)
                .position(WorldVec3::from(MT_GUNNER))
                .weapons(
                    TestWeapons::builder()
                        .primary(TestWeapon::filled(mod_, BT_GUNNER_PRIMARY).make())
                        .support(TestWeapon::filled(mod_, MT_MORTAR).make())
                        .build()
                        .make(),
                )
                .build()
                .make(w);
            let assistant = TestIndividual::builder()
                .side(Side::A)
                .position(WorldVec3::from(MT_ASSISTANT))
                .weapons(
                    TestWeapons::builder()
                        .primary(TestWeapon::filled(mod_, BT_ASSISTANT_PRIMARY).make())
                        .build()
                        .make(),
                )
                .magazines(vec![bomb; 10])
                .build()
                .make(w);
            vec![gunner, assistant, soldier(w, Side::B, MT_ENEMY)]
        }
    }
}

/// Full crew of the (`AT_TANK_TYPE`) tank
fn tank_crew(
    w: &WorldConfig,
    mod_: &oc_mod::Mod,
    position: [f32; 2],
) -> Vec<oc_individual::Individual> {
    mod_.vehicle_from_name(AT_TANK_TYPE)
        .unwrap()
        .crew
        .iter()
        .map(|role| {
            soldier(w, Side::B, [position[0], position[1], 0.])
                .with_embarked(Some((VehicleIndex(0), *role)))
        })
        .collect()
}

fn vehicles(
    w: &WorldConfig,
    mod_: &oc_mod::Mod,
    tiles: &[oc_world::tile::Tile],
    args: &Args,
) -> Vec<Vehicle> {
    match args.case {
        TestCase::EngageTankWithAntiTank
        | TestCase::EngageTankOrderWithBazookaTeam
        | TestCase::EngageLostTankWithBazookaTeam => {
            let (position, direction) = match args.case {
                TestCase::EngageTankOrderWithBazookaTeam => (BT_TANK, Direction::SOUTH),
                TestCase::EngageLostTankWithBazookaTeam => (BT_LOST_TANK, Direction::NORTH),
                _ => (AT_TANK, Direction::SOUTH),
            };
            let type_ = mod_.vehicle_from_name(AT_TANK_TYPE).unwrap();
            vec![Vehicle::new(
                mod_,
                Side::B,
                type_.index(),
                oc_mod::illustration::IllustrationIndex(0),
                utils::on_ground(w, tiles, WorldVec2::from(position)),
                vec![],
                direction,
                Some(direction),
            )]
        }
        _ => vec![],
    }
}

fn squads(
    individuals: &[oc_individual::Individual],
    args: &Args,
) -> Vec<oc_individual::squad::Squad> {
    match args.case {
        TestCase::Direct | TestCase::FarMachineGun | TestCase::Hedge => vec![
            squad(individuals, &[0], vec![]),
            squad(individuals, &[1], vec![]),
        ],
        TestCase::Direct2 => vec![
            squad(individuals, &[0], vec![]),
            squad(individuals, &[1, 2], vec![]),
        ],
        TestCase::EngageOneByOne => vec![
            squad(
                individuals,
                &[0],
                vec![Order::Engage(oc_individual::IndividualIndex(1))],
            ),
            squad(individuals, &[1, 2], vec![]),
        ],
        TestCase::Suppressed => (0..=10).map(|i| squad(individuals, &[i], vec![])).collect(),
        TestCase::SuppressFire => vec![squad(
            individuals,
            &[0],
            vec![Order::Suppress(WorldVec2::new(387., 160.))],
        )],
        TestCase::MoveToHiding => vec![
            squad(
                individuals,
                &[0, 1],
                vec![Order::MoveTo(WorldVec2::new(458., 70.))],
            ),
            squad(individuals, &[2, 3], vec![Order::Hide(Direction::WEST)]),
        ],
        TestCase::MoveToHidingThenDiscover => vec![
            squad(
                individuals,
                &[0, 1],
                // Hidden enemies are visible from about x=388 to x=395 (not at x=397). Destination
                // is in the middle of it, because when fast, individual can stop some pixels after.
                vec![Order::MoveFastTo(WorldVec2::new(391., 68.))],
            ),
            squad(individuals, &[2, 3], vec![Order::Hide(Direction::WEST)]),
        ],
        TestCase::EngageWhileRunning => vec![
            squad(
                individuals,
                &[0, 1],
                vec![Order::MoveFastTo(WorldVec2::new(450., 250.))],
            ),
            squad(individuals, &[2], vec![]),
        ],
        TestCase::EngageTankWithAntiTank => {
            let crew: Vec<_> = (1..individuals.len() as u64)
                .map(oc_individual::IndividualIndex)
                .collect();
            vec![
                squad(individuals, &[0], vec![]),
                TestSquad::builder()
                    .side(Side::B)
                    .position(WorldVec2::from(AT_TANK))
                    .members(crew)
                    .orders(vec![])
                    .build()
                    .make(),
            ]
        }
        TestCase::EngageTankOrderWithBazookaTeam => {
            let crew: Vec<_> = (2..individuals.len() as u64)
                .map(oc_individual::IndividualIndex)
                .collect();
            vec![
                // Engage order is given during the game (see `give_engage_order`)
                squad(individuals, &[0, 1], vec![]),
                TestSquad::builder()
                    .side(Side::B)
                    .position(WorldVec2::from(BT_TANK))
                    .members(crew)
                    .orders(vec![])
                    .build()
                    .make(),
            ]
        }
        TestCase::MortarTeam => vec![
            squad(individuals, &[0, 1], vec![]),
            squad(individuals, &[2], vec![]),
        ],
        TestCase::EngageLostTankWithBazookaTeam => {
            let crew: Vec<_> = (2..individuals.len() as u64)
                .map(oc_individual::IndividualIndex)
                .collect();
            vec![
                squad(individuals, &[0, 1], vec![Order::Engage(crew[0])]),
                TestSquad::builder()
                    .side(Side::B)
                    .position(WorldVec2::from(BT_LOST_TANK))
                    .members(crew)
                    .orders(vec![Order::MoveTo(WorldVec2::from(
                        BT_LOST_TANK_DESTINATION,
                    ))])
                    .build()
                    .make(),
            ]
        }
    }
}

static SUCCESS: AtomicBool = AtomicBool::new(false);

#[cfg(feature = "test")]
#[derive(Debug, Resource, Default)]
struct State {
    success: Option<Instant>,
    start: Option<Instant>,
    last_shoots: Vec<(oc_individual::IndividualIndex, Instant)>,
    /// Shooters of bullets (primary weapons)
    bullet_shooters: Vec<oc_individual::IndividualIndex>,
    /// Shooters of shells (anti-tank weapons)
    shell_shooters: Vec<oc_individual::IndividualIndex>,
    gestures: Vec<(oc_individual::IndividualIndex, oc_individual::Gesture)>,
    statuses: Vec<(oc_individual::IndividualIndex, oc_individual::Status)>,
    behaviors: Vec<(
        oc_individual::IndividualIndex,
        oc_individual::behavior::Behavior,
    )>,
    filled_counts: Vec<u16>,
    magazine_counts: Vec<usize>,
    /// Gunner mortar seen set up
    mortar_deployed: bool,
    /// Gunner mortar seen fired (deployed and emptied)
    mortar_fired: bool,
}

#[cfg(feature = "test")]
fn install(app: &mut bevy::app::App) {
    let args = Args::parse_from(crate::args());

    #[cfg(feature = "test")]
    if args.test {
        app.add_systems(Update, test_tracker)
            .add_systems(Startup, setup)
            .add_observer(on_set_status)
            .add_observer(on_set_gesture)
            .add_observer(on_set_behavior)
            .add_observer(on_set_magazines);
    }

    #[cfg(feature = "test")]
    app.init_resource::<State>();

    match args.case {
        TestCase::Direct
        | TestCase::Direct2
        | TestCase::EngageOneByOne
        | TestCase::FarMachineGun
        | TestCase::Suppressed
        | TestCase::MoveToHiding
        | TestCase::MoveToHidingThenDiscover
        | TestCase::SuppressFire
        | TestCase::Hedge
        | TestCase::EngageWhileRunning
        | TestCase::EngageTankWithAntiTank
        | TestCase::EngageTankOrderWithBazookaTeam
        | TestCase::EngageLostTankWithBazookaTeam
        | TestCase::MortarTeam => {
            #[cfg(feature = "test")]
            app.add_systems(Update, (tracking,))
                .add_observer(on_spawn_projectile)
                .add_observer(on_set_weapons);
        }
    }

    if let TestCase::EngageTankOrderWithBazookaTeam = args.case {
        app.add_systems(Update, give_engage_order);
    }
}

/// Give (once) to the bazooka team an engage order on the tank, as soon as it is visible. Like
/// when the player clicks on the vehicle center: the clicked entity is the turret sprite (child of
/// the chassis one). As in `order::on_click`, without target found, the engage order becomes a
/// suppress one.
#[cfg(feature = "test")]
fn give_engage_order(
    mut commands: Commands,
    world: Res<World>,
    turrets: Query<Entity, With<VehicleTurret>>,
    individuals: Query<&IndividualIndex>,
    vehicles: Query<&oc_battle_gui::ingame::vehicle::VehicleIndex>,
    parents: Query<&ChildOf>,
    mut given: Local<bool>,
) {
    true_!(!*given, return);
    true_!(
        world.vehicle_engageable(VehicleIndex(0), Side::B).is_some(),
        return
    );
    let_some!(turret = turrets.iter().next(), return);
    let point = WorldVec2::from(BT_TANK);
    let target = engage_target(
        turret,
        point,
        &world,
        Side::B,
        &individuals,
        &vehicles,
        &parents,
    );
    let order = match target {
        Some(target) => Order::Engage(target),
        None => Order::Suppress(point),
    };
    tracing::debug!(name = "engaging-give-engage-order", order = ?order);
    let orders = oc_network::SquadMessage::SetOrders(vec![order]);
    let squad = oc_individual::squad::SquadIndex(0);
    commands.trigger(ToServerEvent(ToServer::Squad(squad, orders)));
    *given = true;
}

#[cfg(feature = "test")]
fn on_set_weapons(event: On<SetWeaponsEvent>, mut state: ResMut<State>) {
    true_!(event.0 == oc_individual::IndividualIndex(0), return);
    if let Some(support) = &event.1.support {
        state.mortar_deployed |= support.deployed;
        state.mortar_fired |= support.deployed && support.filled.is_none();
    }
    let_some!(primary = &event.1.primary, return);
    state.filled_counts.push(primary.filled_count);
}

#[cfg(feature = "test")]
fn on_set_magazines(event: On<SetMagazinesEvent>, mut state: ResMut<State>) {
    true_!(event.0 == oc_individual::IndividualIndex(0), return);
    state.magazine_counts.push(event.1.len());
}

#[cfg(feature = "test")]
fn on_set_status(event: On<SetStatusEvent>, mut state: ResMut<State>) {
    state.statuses.push((event.0, event.1));
}

#[cfg(feature = "test")]
fn on_set_behavior(event: On<SetBehaviorEvent>, mut state: ResMut<State>) {
    state.behaviors.push((event.0, event.1.clone()));
}

#[cfg(feature = "test")]
fn on_set_gesture(event: On<SetGestureEvent>, mut state: ResMut<State>) {
    state.gestures.push((event.0, event.1.clone()));
}

#[cfg(feature = "test")]
fn test_tracker(mut commands: Commands, game: Res<Game>, state: ResMut<State>, w: Res<Wcfg>) {
    let args = Args::parse_from(crate::args());
    let speed = w.0.as_ref().map(|w| w.speed()).unwrap_or(1.0);
    // Success is detected as soon as it happens: a large minimal timeout does not slow down tests,
    // and let time to (maybe slow) rendering and "network" exchange with server
    let timeout = args.timeout().div_f32(speed).max(Duration::from_secs(30));
    if game.started.elapsed() > timeout
        || state
            .success
            .map(|success| success.elapsed() > AFTER_SUCCESS_WAIT)
            .unwrap_or_default()
    {
        commands.write_message(bevy::app::AppExit::from_code(0));
    }
}

#[cfg(feature = "test")]
fn setup(mut state: ResMut<State>) {
    state.start = Some(Instant::now());
}

#[cfg(feature = "test")]
fn on_spawn_projectile(projectile: On<InsertProjectileEvent>, mut state: ResMut<State>) {
    if let Some(shooter) = projectile.1.shooter() {
        state.last_shoots.push((shooter, Instant::now()));
        if matches!(projectile.1, oc_projectile::Projectile::Bullet(_)) {
            if state.bullet_shooters.is_empty() {
                tracing::debug!(name = "engaging-first-bullet", shooter = ?shooter);
            }
            state.bullet_shooters.push(shooter);
        }
        if matches!(projectile.1, oc_projectile::Projectile::Shell(_)) {
            state.shell_shooters.push(shooter);
        }
    }
}

/// True if a bazooka team member fired a bullet (tank crew can fire its guns on the team)
#[cfg(feature = "test")]
fn bazooka_team_fired_bullet(state: &State) -> bool {
    state.bullet_shooters.iter().any(|s| BT_TEAM.contains(s))
}

#[cfg(feature = "test")]
fn tracking(
    mut state: ResMut<State>,
    query: Query<(&IndividualIndex, &Status, &Gesture, &Visibility)>,
    w: Res<Wcfg>,
    world: Res<World>,
) {
    let_some!(w = &w.0, return);
    let speed = w.speed();
    let args = Args::parse_from(crate::args());

    static I0_SEEN_PRONE: AtomicBool = AtomicBool::new(false);
    static I0_SEEN_DEAD: AtomicBool = AtomicBool::new(false);
    static I1_SEEN_DEAD: AtomicBool = AtomicBool::new(false);
    static I2_SEEN_DEAD: AtomicBool = AtomicBool::new(false);
    static I3_SEEN_DEAD: AtomicBool = AtomicBool::new(false);
    static I2_AND_I3_HIDDEN_SINCE: Mutex<Option<Instant>> = Mutex::new(None);

    let i2_visibility = query
        .iter()
        .filter_map(|(i, _, _, visibility)| {
            (i.0 == oc_individual::IndividualIndex(2)).then_some(*visibility)
        })
        .next();
    let i3_visibility = query
        .iter()
        .filter_map(|(i, _, _, visibility)| {
            (i.0 == oc_individual::IndividualIndex(3)).then_some(*visibility)
        })
        .next();

    if state.gestures.iter().any(|(i, gesture)| {
        *i == oc_individual::IndividualIndex(0)
            && matches!(gesture.body, oc_individual::BodyGesture::Prone(_))
    }) {
        I0_SEEN_PRONE.store(true, Ordering::Relaxed);
    }
    if state.statuses.iter().any(|(i, status)| {
        *i == oc_individual::IndividualIndex(0) && *status == oc_individual::Status::Dead
    }) {
        I0_SEEN_DEAD.store(true, Ordering::Relaxed);
    }
    if state.statuses.iter().any(|(i, status)| {
        *i == oc_individual::IndividualIndex(1) && *status == oc_individual::Status::Dead
    }) {
        I1_SEEN_DEAD.store(true, Ordering::Relaxed);
    }
    if state.statuses.iter().any(|(i, status)| {
        *i == oc_individual::IndividualIndex(2) && *status == oc_individual::Status::Dead
    }) {
        I2_SEEN_DEAD.store(true, Ordering::Relaxed);
    }
    if state.statuses.iter().any(|(i, status)| {
        *i == oc_individual::IndividualIndex(3) && *status == oc_individual::Status::Dead
    }) {
        I3_SEEN_DEAD.store(true, Ordering::Relaxed);
    }
    let i0_last_shoot = state.last_shoots.last().cloned().and_then(|(i, instant)| {
        match i == oc_individual::IndividualIndex(0) {
            true => Some(instant),
            false => None,
        }
    });
    if matches!(i2_visibility, Some(Visibility::Hidden))
        && matches!(i3_visibility, Some(Visibility::Hidden))
    {
        I2_AND_I3_HIDDEN_SINCE
            .lock()
            .unwrap()
            .get_or_insert_with(Instant::now);
    } else {
        *I2_AND_I3_HIDDEN_SINCE.lock().unwrap() = None;
    }

    if match args.case {
        TestCase::Direct | TestCase::FarMachineGun => {
            I1_SEEN_DEAD.load(Ordering::Relaxed) && I0_SEEN_PRONE.load(Ordering::Relaxed)
        }
        TestCase::Direct2 => {
            I1_SEEN_DEAD.load(Ordering::Relaxed)
                && I2_SEEN_DEAD.load(Ordering::Relaxed)
                && I0_SEEN_PRONE.load(Ordering::Relaxed)
        }
        TestCase::EngageOneByOne => [1, 2].into_iter().all(|target| {
            state.behaviors.iter().any(|(i, behavior)| {
                *i == oc_individual::IndividualIndex(0)
                    && *behavior
                        == oc_individual::behavior::Behavior::Engage(
                            oc_individual::IndividualIndex(target),
                        )
            })
        }),
        TestCase::Suppressed => i0_last_shoot
            .or(state.start)
            .map(|t| t.elapsed().as_secs_f32() > 8. / speed)
            .unwrap_or_default(),
        TestCase::SuppressFire => {
            state.filled_counts == [4, 3, 2, 1, 0, 5, 4, 3, 2, 1, 0, 5, 4, 3, 2, 1, 0]
                && state.magazine_counts == [1, 0]
        }
        TestCase::Hedge => I0_SEEN_DEAD.load(Ordering::Relaxed),
        TestCase::MoveToHiding => I2_AND_I3_HIDDEN_SINCE
            .lock()
            .unwrap()
            .map(|s| s.elapsed().as_secs_f32() > 5. / speed)
            .unwrap_or_default(),
        TestCase::MoveToHidingThenDiscover => {
            state
                .start
                .is_some_and(|s| s.elapsed().as_secs_f32() > 2. / speed)
                && matches!(i2_visibility, Some(Visibility::Visible))
                && matches!(i3_visibility, Some(Visibility::Visible))
        }
        TestCase::EngageWhileRunning => [0, 1].into_iter().all(|shooter| {
            state
                .last_shoots
                .iter()
                .any(|(i, _)| *i == oc_individual::IndividualIndex(shooter))
        }),
        TestCase::EngageTankWithAntiTank => world
            .vehicle(VehicleIndex(0))
            .is_some_and(|vehicle| vehicle.destroyed),
        TestCase::EngageTankOrderWithBazookaTeam => {
            !bazooka_team_fired_bullet(&state)
                && state
                    .shell_shooters
                    .contains(&oc_individual::IndividualIndex(0))
                && state
                    .start
                    .is_some_and(|s| s.elapsed().as_secs_f32() > BT_NO_BULLET_DURATION / speed)
        }
        TestCase::EngageLostTankWithBazookaTeam => {
            !bazooka_team_fired_bullet(&state)
                && state
                    .start
                    .is_some_and(|s| s.elapsed().as_secs_f32() > BT_NO_BULLET_DURATION / speed)
        }
        TestCase::MortarTeam => {
            let near = match (
                world.individual(oc_individual::IndividualIndex(0)),
                world.individual(oc_individual::IndividualIndex(1)),
            ) {
                (Some(gunner), Some(assistant)) => {
                    gunner.position.distance(assistant.position) <= 3.0 * w.geo_pixels_per_meters()
                }
                _ => false,
            };
            state.mortar_deployed && state.mortar_fired && near
        }
    } {
        if state.success.is_none() {
            state.success = Some(Instant::now());
        };

        SUCCESS.store(true, Ordering::Relaxed);
    }
}
