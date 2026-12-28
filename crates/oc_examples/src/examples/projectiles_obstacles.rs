#![allow(clippy::unwrap_used)]

use std::{
    path::PathBuf,
    time::{Duration, Instant},
};

use crate::{
    logging, run,
    snapshot::SnapshotBuilder,
    utils::{self, Firing, Loaded, armed_soldier, direction, soldier},
};
use bevy::prelude::*;
use clap::{Parser, ValueEnum};
use oc_battle_gui::{ingame::FirstIngameEnter, states::GameConfig};
use oc_individual::{Individual, IndividualIndex, order::Order, squad::Squad};
use oc_mod::Mod;
use oc_network::ToServer;
use oc_root::{WorldConfig, side::Side};
use oc_utils::let_some;
use tests::squad::TestSquad;

#[derive(Parser, Debug, Clone)]
#[command(version, about, long_about = None)]
struct Args {
    #[arg()]
    case: TestCase,

    #[arg(long, action)]
    test: bool,

    /// Mod name, in the `mods` folder (must declare the weapons used by the cases)
    #[arg(long = "mod", default_value = "tests1")]
    mod_: String,
}

/// Mod weapons used by the cases
#[derive(Debug, Clone, Copy)]
struct Weapons {
    /// Single shot rifle
    rifle1: &'static str,
    /// Another single shot rifle
    rifle2: &'static str,
    /// Weapon with "Single" and "Burst3" shots, also used to arm soldiers
    burst: &'static str,
    /// Mortar with "Single" shot
    mortar: &'static str,
}

impl Weapons {
    fn of(mod_name: &str) -> anyhow::Result<Self> {
        Ok(match mod_name {
            "tests1" => Self {
                rifle1: "Weapon1",
                rifle2: "Weapon2",
                burst: "Weapon3",
                mortar: "Mortar1",
            },
            "std1" => Self {
                rifle1: "Karabiner 98k",
                rifle2: "M1 Garand",
                burst: "MP 40",
                mortar: "8 cm Granatwerfer 34",
            },
            other => {
                anyhow::bail!("No weapons defined for mod '{other}' (expected tests1 or std1)")
            }
        })
    }
}

#[derive(Debug, Clone, Copy, ValueEnum)]
enum TestCase {
    OneAgainstWall,
    MultipleAgainstWall,
    OneAgainstHill,
    MultipleAgainstHill,
    OneTraverseVolumes,
    OneStartInsideWall,
    IndividualShotTraverseVolume,
    IndividualShotBlockedByVolume,
    GrazingRicochets,
    ShellRicochets,
}

pub fn main() -> anyhow::Result<()> {
    logging::setup_logging()?;

    let args = Args::parse_from(crate::args());
    utils::ensure_test_feature(args.test);

    let weapons = Weapons::of(&args.mod_)?;
    let mod_ = PathBuf::from("mods").join(&args.mod_);
    let map = PathBuf::from("maps/height");
    let Loaded {
        mod_: mod__,
        map: map_,
        w,
        ..
    } = Loaded::new(&mod_, &map)?;

    #[cfg(feature = "debug")]
    let w = match args.case {
        TestCase::IndividualShotTraverseVolume | TestCase::IndividualShotBlockedByVolume => {
            w.with_debug_inaccuracy_spread(Some(oc_root::inaccuracy::Inaccuracy::ZERO))
        }
        _ => w,
    };

    let (individuals, squads) = individuals_and_squads(&args, &w, &mod__, &weapons);
    let projectiles = projectiles(args.case, &mod__, &weapons);
    let snapshot = SnapshotBuilder::fight(map_, individuals, squads).build(w, &mod__)?;

    let example = run::Example::builder()
        .world(map)
        .mod_(mod_)
        .install(Box::new({
            let args = args.clone();
            move |app| install(app, &args, projectiles.clone())
        }))
        .snapshot(snapshot)
        .test_app_exit_code(args.test)
        .mute(args.test)
        .build();

    #[cfg(feature = "test")]
    let tracker = example.run().unwrap();
    #[cfg(not(feature = "test"))]
    example.run().unwrap();

    if args.test {
        #[cfg(feature = "test")]
        {
            use utils::tracked;

            let tracker = tracker.take();
            let collisions = tracked::tile_collisions(&tracker);

            match args.case {
                // We consider success if physics event own at least 10 projectiles collisions
                TestCase::MultipleAgainstWall | TestCase::MultipleAgainstHill => {
                    assert!(collisions >= 10)
                }
                TestCase::OneAgainstWall | TestCase::OneAgainstHill => assert!(collisions == 1),
                // Soldier B (index 1) must be killed
                TestCase::IndividualShotTraverseVolume => {
                    assert!(tracked::dead(&tracker, IndividualIndex(1)))
                }
                TestCase::IndividualShotBlockedByVolume => {
                    // Soldier A (index 0) must still be operational
                    assert!(!tracked::dead(&tracker, IndividualIndex(0)));
                    // Ensure soldier B really shot (else test is meaningless)
                    assert!(collisions > 0);
                }
                TestCase::OneTraverseVolumes | TestCase::OneStartInsideWall => {
                    assert!(collisions == 0)
                }
                // Wall grazing shots ricochet with high chance (many bullets)
                TestCase::GrazingRicochets => {
                    assert!(collisions > 0);
                    assert!(!tracker.ricochets.is_empty());
                }
                // Shell ricochets are rare: only ensure shells hit
                TestCase::ShellRicochets => assert!(collisions > 0),
            };
            println!("✅ Test success");
        }
    }

    Ok(())
}

fn individuals_and_squads(
    args: &Args,
    w: &WorldConfig,
    mod_: &Mod,
    weapons: &Weapons,
) -> (Vec<Individual>, Vec<Squad>) {
    match args.case {
        TestCase::IndividualShotTraverseVolume => (
            vec![
                armed_soldier(w, mod_, Side::A, [123., 127., 0.], weapons.burst),
                soldier(w, Side::B, [180., 125., 0.]),
            ],
            vec![
                TestSquad::builder()
                    .side(Side::A)
                    .position([123., 127.].into())
                    .members(vec![IndividualIndex(0)])
                    // Wall hides soldier B: suppress his position (engage needs visibility)
                    .orders(vec![Order::Suppress([180., 125.].into())])
                    .build()
                    .make(),
                TestSquad::builder()
                    .side(Side::B)
                    .position([180., 125.].into())
                    .members(vec![IndividualIndex(1)])
                    .build()
                    .make(),
            ],
        ),
        TestCase::IndividualShotBlockedByVolume => (
            vec![
                soldier(w, Side::A, [123., 127., 0.]),
                armed_soldier(w, mod_, Side::B, [245., 125., 19.5], weapons.burst),
            ],
            vec![
                TestSquad::builder()
                    .side(Side::A)
                    .position([123., 127.].into())
                    .members(vec![IndividualIndex(0)])
                    .build()
                    .make(),
                TestSquad::builder()
                    .side(Side::B)
                    .position([195., 125.].into())
                    .members(vec![IndividualIndex(1)])
                    // Wall hides soldier A: suppress his position (engage needs visibility)
                    .orders(vec![Order::Suppress([123., 127.].into())])
                    .build()
                    .make(),
            ],
        ),
        _ => (vec![], vec![]),
    }
}

/// When the game entered ingame (projectiles are fired then)
#[derive(Resource, Default)]
struct IngameStart(Option<Instant>);

fn install(app: &mut bevy::app::App, args: &Args, projectiles: Vec<ToServer>) {
    if args.test {
        let case = args.case;
        // Timeout counts from projectiles firing, not app start (loading duration varies)
        app.init_resource::<IngameStart>()
            .add_observer(|_: On<FirstIngameEnter>, mut start: ResMut<IngameStart>| {
                start.0 = Some(Instant::now());
            });
        app.add_systems(
            Update,
            move |mut commands: Commands, start: Res<IngameStart>, g: Res<GameConfig>| {
                let_some!(g = &g.0, return);
                let_some!(start = start.0, return);
                let timeout = match case {
                    TestCase::IndividualShotTraverseVolume => Duration::from_secs(15),
                    TestCase::IndividualShotBlockedByVolume => Duration::from_secs(30),
                    _ => Duration::from_secs(5),
                };
                // Ensure a minimal timeout to let time to bevy to make "network" exchange with server
                let timeout = timeout.div_f32(g.w.speed()).max(Duration::from_secs(1));
                if start.elapsed() > timeout {
                    commands.write_message(bevy::app::AppExit::from_code(0));
                }
            },
        );
    }

    utils::send_on_first_ingame(app, projectiles);
}

/// Projectiles fired at game start
fn projectiles(case: TestCase, mod_: &Mod, weapons: &Weapons) -> Vec<ToServer> {
    // Each weapon fires its first ammunition
    let firing = |weapon, shot| Firing::first_ammunition(mod_, weapon, shot);
    let firing1 = firing(weapons.rifle1, "Single");
    let firing2 = firing(weapons.rifle2, "Single");
    let firing3 = firing(weapons.burst, "Burst3");
    let mortar = firing(weapons.mortar, "Single");

    // Projectiles: firing, repeat, from and to (ten directions)
    let projectiles = match case {
        // Flat area (tiles rows 20 to 29, z 0) with a concrete wall box (pixels x 110..140,
        // y 115..140): ground hit with ~1.5° grazing angle (under std1 soils 3° critical angle),
        // wall north face with ~4° (out of the collision ignored distance around the origin)
        TestCase::GrazingRicochets => vec![
            (firing1, 10, [10., 103., 2.], [100., 103., 0.]),
            (firing3, 10, [60., 110., 5.], [160., 117., 5.]),
        ],
        // Ground hit with ~0.75° grazing angle
        TestCase::ShellRicochets => vec![(mortar, 10, [10., 145., 3.], [240., 145., 0.])],
        TestCase::MultipleAgainstHill => vec![
            (firing1, 10, [70., 60., 8.5], [100., 60., 8.5]),
            (firing2, 10, [70., 65., 8.5], [100., 65., 8.5]),
            (firing3, 10, [70., 70., 8.5], [100., 70., 8.5]),
        ],
        TestCase::OneAgainstHill => vec![(firing1, 1, [70., 60., 8.5], [100., 60., 8.5])],
        TestCase::MultipleAgainstWall => vec![
            (firing1, 10, [5., 125., 8.5], [100., 125., 8.5]),
            (firing2, 10, [5., 130., 8.5], [100., 130., 8.5]),
            (firing3, 10, [5., 135., 8.5], [100., 135., 8.5]),
        ],
        TestCase::OneAgainstWall => vec![(firing1, 1, [5., 125., 8.5], [100., 125., 8.5])],
        TestCase::OneTraverseVolumes => vec![(firing1, 1, [120., 145., 1.0], [120., 245., 1.0])],
        TestCase::OneStartInsideWall => vec![(firing1, 1, [122., 136., 8.5], [122., 236., 8.5])],
        TestCase::IndividualShotTraverseVolume | TestCase::IndividualShotBlockedByVolume => {
            vec![]
        }
    };

    projectiles
        .into_iter()
        .map(|(firing, repeat, from, to)| {
            let spawn = firing.spawn(repeat, from, vec![direction(from, to); 10], Side::A);
            ToServer::ExplodeProjectile(spawn)
        })
        .collect()
}
