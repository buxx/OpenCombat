#![cfg_attr(not(feature = "test"), allow(dead_code, unused_imports))]
#![allow(clippy::unwrap_used)]

#[cfg(feature = "test")]
use std::time::Instant;
use std::{path::PathBuf, time::Duration};

use crate::{
    logging, run,
    snapshot::SnapshotBuilder,
    utils::{self, Loaded},
};
use bevy::prelude::*;
use clap::{Parser, ValueEnum};
use oc_battle_gui::ingame::{GameConfigReceived, camera::move_::CenterCameraOn};
#[cfg(any(feature = "test", feature = "debug"))]
use oc_battle_gui::states::GameConfig;
use oc_individual::order::Order;
use oc_mod::shell::ShellIndex;
use oc_root::{WorldConfig, geo::WorldVec2, side::Side, utils::Frequency};
#[cfg(any(feature = "test", feature = "debug"))]
use oc_utils::let_some;
#[cfg(feature = "test")]
use oc_world::interior::Interior;
use oc_world::tile::Tile;
use tests::squad::TestSquad;

#[derive(Parser, Debug, Clone)]
#[command(version, about, long_about = None)]
struct Args {
    #[arg()]
    case: Case,

    #[arg(long, action)]
    test: bool,

    /// Mod directory to use. Shell indexes of cases are not checked against it
    #[arg(long = "mod", default_value = "mods/tests1")]
    mod_: PathBuf,
}

#[derive(Debug, Clone, Copy, ValueEnum)]
enum Case {
    /// Individual (our side) enter an interior show this interior
    Enter,
    /// Individual (our side) exit an interior hide this interior
    Out,
    /// Individual inside an interior survives an explosion outside it: wall resistance is enough
    OutsideExplosionProtected,
    /// Individual inside an interior dies of an explosion outside it: wall resistance is not enough
    OutsideExplosionNotProtected,
    /// Individual inside a protected interior survives a non penetrating explosion inside it
    OnTheTopExplosionProtected,
    /// Individual inside an interior dies of a non penetrating explosion inside it, because a first
    /// explosion destructed the interior tiles
    OnTheTopExplosionNotProtectedBecauseBroken,
    /// Individual inside an interior without protection dies of an explosion inside it
    OnTheTopExplosionNotProtected,
    /// Squad of three individuals inside a bunker survives a salvo of explosions near it
    NearExplosionProtectedInBunker,
    /// Individual in a trench (meadow1 map) survives a penetrating explosion outside the trench
    TrenchOutsideExplosionProtected,
    /// Individual in a trench (meadow1 map) dies of an explosion inside the trench whose penetration
    /// force is superior to the trench penetration resistance
    TrenchInsideExplosionNotProtected,
}

impl Case {
    fn is_explosion(&self) -> bool {
        matches!(
            self,
            Case::OutsideExplosionProtected
                | Case::OnTheTopExplosionProtected
                | Case::OnTheTopExplosionNotProtected
                | Case::OnTheTopExplosionNotProtectedBecauseBroken
                | Case::OutsideExplosionNotProtected
                | Case::NearExplosionProtectedInBunker
                | Case::TrenchOutsideExplosionProtected
                | Case::TrenchInsideExplosionNotProtected
        )
    }

    fn is_trench(&self) -> bool {
        matches!(
            self,
            Case::TrenchOutsideExplosionProtected | Case::TrenchInsideExplosionNotProtected
        )
    }

    fn map(&self) -> PathBuf {
        if self.is_trench() {
            PathBuf::from("maps/meadow1")
        } else {
            PathBuf::from("maps/minidblue")
        }
    }

    /// Where to center the camera
    fn camera(&self) -> [f32; 2] {
        if self.is_trench() {
            [340., 35.]
        } else if self.is_explosion() {
            [220., 350.]
        } else {
            // The house
            [885., 50.]
        }
    }

    fn individual_positions(&self) -> Vec<[f32; 2]> {
        match self {
            Case::OnTheTopExplosionNotProtected
            | Case::OnTheTopExplosionNotProtectedBecauseBroken
            | Case::OutsideExplosionNotProtected => vec![[111., 192.]],
            Case::NearExplosionProtectedInBunker => {
                vec![[167.5, 357.5], [158., 351.], [178., 364.]]
            }
            // On a trench tile of meadow1 map
            Case::TrenchOutsideExplosionProtected | Case::TrenchInsideExplosionNotProtected => {
                vec![[332.5, 27.5]]
            }
            _ => vec![[185., 344.]],
        }
    }

    /// Explosions to fire: delay since the first one, shell and position
    fn explosions(&self, speed: f32) -> Vec<(Duration, ShellIndex, [f32; 2])> {
        let second = Duration::from_secs(3).div_f32(speed);
        match self {
            Case::OutsideExplosionProtected => {
                vec![(Duration::ZERO, EXPLOSION_PROTECTED_SHELL, [255., 356.])]
            }
            Case::OnTheTopExplosionProtected => {
                vec![(Duration::ZERO, EXPLOSION_PROTECTED_SHELL, [180., 341.])]
            }
            Case::OnTheTopExplosionNotProtected => {
                vec![(Duration::ZERO, EXPLOSION_PROTECTED_SHELL, [111., 192.])]
            }
            Case::OnTheTopExplosionNotProtectedBecauseBroken => vec![
                (Duration::ZERO, DESTRUCTION_SHELL, [111., 192.]),
                // On a wall tile of the interior, destructed by the first explosion
                (second, NO_PENETRATION_SHELL, [117.5, 152.5]),
            ],
            Case::OutsideExplosionNotProtected => {
                vec![(Duration::ZERO, EXPLOSION_NOT_PROTECTED_SHELL, [118., 211.])]
            }
            Case::NearExplosionProtectedInBunker => (0..10)
                .map(|i| {
                    (
                        Duration::from_millis(250 * i).div_f32(speed),
                        NAVAL_SHELL,
                        [167., 365.],
                    )
                })
                .collect(),
            // On a grass tile, near the trench: penetration force is irrelevant outside
            Case::TrenchOutsideExplosionProtected => {
                vec![(Duration::ZERO, EXPLOSION_PROTECTED_SHELL, [312.5, 32.5])]
            }
            // On another trench tile: shell penetration force (0.5) is superior to trench
            // penetration resistance (0.0)
            Case::TrenchInsideExplosionNotProtected => {
                vec![(Duration::ZERO, EXPLOSION_PROTECTED_SHELL, [352.5, 22.5])]
            }
            Case::Enter | Case::Out => unreachable!(),
        }
    }

    /// Time after which the individual is expected to be (or not) dead
    fn test_duration(&self, speed: f32) -> Duration {
        let last = self
            .explosions(speed)
            .last()
            .map(|e| e.0)
            .unwrap_or_default();
        last + Duration::from_secs(5).div_f32(speed).max(MIN_TEST_DURATION)
    }

    fn expect_dead(&self) -> bool {
        matches!(
            self,
            Case::OnTheTopExplosionNotProtected
                | Case::OnTheTopExplosionNotProtectedBecauseBroken
                | Case::OutsideExplosionNotProtected
                | Case::TrenchInsideExplosionNotProtected
        )
    }
}

/// "5/38 shell"
const NAVAL_SHELL: ShellIndex = ShellIndex(0);
/// "Kill & Stun only (no shrapnel & 0.1 destruction force)": walls resist. Penetration force is 0.5
/// (penetrates trench)
const EXPLOSION_PROTECTED_SHELL: ShellIndex = ShellIndex(2);
/// "Kill & Stun only (no shrapnel & 1.0 destruction force)": walls do not resist
const EXPLOSION_NOT_PROTECTED_SHELL: ShellIndex = ShellIndex(4);
/// "Kill & Stun only (no shrapnel & 0.0 penetration)": interior is not penetrated, unless broken
const NO_PENETRATION_SHELL: ShellIndex = ShellIndex(5);
/// "Destruction Only (10 meters)"
const DESTRUCTION_SHELL: ShellIndex = ShellIndex(3);

pub fn main() -> Result<(), anyhow::Error> {
    let args = Args::parse_from(crate::args());
    utils::ensure_test_debug_features(args.test);

    logging::setup_logging()?;

    let map = args.case.map();
    let loaded = Loaded::new(&args.mod_, &map)?;
    let speed = loaded.w.speed();
    let w = loaded
        .w
        .clone()
        .with_interiors_tick(Frequency::each(Duration::from_secs(1).div_f32(speed)));
    let tiles = loaded.tiles(&w)?;

    let individuals = individuals(&w, &tiles, &args);
    let squads = squads(&individuals, &args);
    let snapshot =
        SnapshotBuilder::fight(loaded.map, individuals, squads).build(w, &loaded.mod_)?;

    let example = run::Example::builder()
        .world(map)
        .mod_(args.mod_.clone())
        .snapshot(snapshot)
        .test_app_exit_code(args.test)
        .mute(args.test);

    let example = example.install(Box::new(install));

    example.build().run()?;

    Ok(())
}

fn individuals(w: &WorldConfig, tiles: &[Tile], args: &Args) -> Vec<oc_individual::Individual> {
    let positions = match args.case {
        Case::Enter => vec![[915., 50.]],
        Case::Out => vec![[850., 70.]],
        Case::OutsideExplosionProtected
        | Case::OnTheTopExplosionProtected
        | Case::OnTheTopExplosionNotProtected
        | Case::OnTheTopExplosionNotProtectedBecauseBroken
        | Case::OutsideExplosionNotProtected
        | Case::NearExplosionProtectedInBunker
        | Case::TrenchOutsideExplosionProtected
        | Case::TrenchInsideExplosionNotProtected => args.case.individual_positions(),
    };
    positions
        .into_iter()
        .map(|position| {
            let position = utils::on_ground(w, tiles, WorldVec2::from(position));
            utils::soldier(w, Side::A, position)
        })
        .collect()
}

fn squads(
    individuals: &[oc_individual::Individual],
    args: &Args,
) -> Vec<oc_individual::squad::Squad> {
    match args.case {
        Case::Enter => vec![utils::squad(
            individuals,
            &[0],
            vec![Order::MoveFastTo(WorldVec2::new(850., 70.))],
        )],
        Case::Out => vec![utils::squad(
            individuals,
            &[0],
            vec![Order::MoveFastTo(WorldVec2::new(915., 50.))],
        )],
        Case::OutsideExplosionProtected
        | Case::OnTheTopExplosionProtected
        | Case::OnTheTopExplosionNotProtected
        | Case::OnTheTopExplosionNotProtectedBecauseBroken
        | Case::OutsideExplosionNotProtected
        | Case::NearExplosionProtectedInBunker
        | Case::TrenchOutsideExplosionProtected
        | Case::TrenchInsideExplosionNotProtected => vec![
            TestSquad::builder()
                .position(individuals.first().unwrap().position.into())
                .members(
                    (0..individuals.len() as u64)
                        .map(oc_individual::IndividualIndex)
                        .collect(),
                )
                .build()
                .make(),
        ],
    }
}

fn install(app: &mut bevy::app::App) {
    let args = Args::parse_from(crate::args());

    let camera = WorldVec2::from(args.case.camera());
    app.add_observer(move |_: On<GameConfigReceived>, mut commands: Commands| {
        commands.trigger(CenterCameraOn(camera));
    });

    if args.case.is_explosion() {
        #[cfg(feature = "debug")]
        app.init_resource::<Fired>()
            .add_systems(Update, fire_explosion);

        #[cfg(feature = "test")]
        if args.test {
            app.init_resource::<ExplosionProtectedTest>()
                .add_systems(Update, explosion_protected_test);
        }
    } else {
        #[cfg(feature = "test")]
        if args.test {
            let state = State {
                start: Instant::now(),
            };
            app.insert_resource(state)
                .add_systems(Update, test_interior_visibility);
        }
    }
}

#[cfg(feature = "debug")]
fn fire_explosion(
    mut commands: Commands,
    mut start: Local<Option<std::time::Instant>>,
    mut fired: ResMut<Fired>,
    individuals: Query<&oc_battle_gui::entity::individual::IndividualIndex>,
    g: Res<GameConfig>,
) {
    use oc_battle_gui::network::output::ToServerEvent;
    use oc_network::ToServer;

    // Do not fire if individual is not yet displayed
    if !individuals
        .iter()
        .any(|i| i.0 == oc_individual::IndividualIndex(0))
    {
        return;
    }

    let_some!(g = &g.0, return);
    let start = *start.get_or_insert_with(std::time::Instant::now);
    let explosions = Args::parse_from(crate::args()).case.explosions(g.w.speed());
    fired.frames_since_last = fired.frames_since_last.saturating_add(1);
    while let Some((delay, shell, position)) = explosions.get(fired.count) {
        if start.elapsed() < *delay {
            break;
        }
        commands.trigger(ToServerEvent(ToServer::DebugExplosion(
            *shell,
            WorldVec2::from(*position),
        )));
        fired.count += 1;
        fired.frames_since_last = 0;
    }
}

const MIN_TEST_DURATION: Duration = Duration::from_millis(500);
/// Frames to wait after last explosion before checking result: explosion effects are received by
/// network, so test must not depend only on (wall clock) duration when frames are slow
#[cfg(feature = "test")]
const MIN_FRAMES_AFTER_LAST_EXPLOSION: u32 = 10;

/// Count of explosions fired, and frames elapsed since the last one
#[cfg(feature = "debug")]
#[derive(Debug, Resource, Default)]
struct Fired {
    count: usize,
    frames_since_last: u32,
}

#[cfg(feature = "test")]
#[derive(Debug, Resource, Default)]
struct ExplosionProtectedTest {
    fired: Option<Instant>,
}

/// Individual must be dead (or not, according to the case) after explosion.
#[cfg(feature = "test")]
fn explosion_protected_test(
    mut commands: Commands,
    mut test: ResMut<ExplosionProtectedTest>,
    g: Res<GameConfig>,
    fired_: Res<Fired>,
    individuals: Query<(
        &oc_battle_gui::entity::individual::IndividualIndex,
        &oc_battle_gui::ingame::individual::Status,
    )>,
) {
    let_some!(g = &g.0, return);
    let expected = Args::parse_from(crate::args())
        .case
        .individual_positions()
        .len();
    if individuals.iter().count() < expected {
        return;
    }
    let fired = *test.fired.get_or_insert_with(Instant::now);

    let dead = individuals
        .iter()
        .any(|(_, status)| matches!(status.0, oc_individual::Status::Dead));
    let case = Args::parse_from(crate::args()).case;
    let all_fired = fired_.count == case.explosions(g.w.speed()).len()
        && fired_.frames_since_last >= MIN_FRAMES_AFTER_LAST_EXPLOSION;
    let elapsed = all_fired && fired.elapsed() > case.test_duration(g.w.speed());
    if !(dead || elapsed) {
        return;
    }

    if dead == Args::parse_from(crate::args()).case.expect_dead() {
        println!("✅ Success !");
        commands.write_message(bevy::app::AppExit::from_code(0));
    } else {
        eprintln!("❌ Test failed ! Individual dead: {dead}");
        commands.write_message(bevy::app::AppExit::from_code(1));
    }
}

#[cfg(feature = "test")]
#[derive(Debug, Resource)]
struct State {
    start: Instant,
}

#[cfg(feature = "test")]
fn test_interior_visibility(
    mut commands: Commands,
    g: Res<GameConfig>,
    query: Query<(&Interior, &Visibility)>,
    state: Res<State>,
) {
    let_some!(g = &g.0, return);
    let speed = g.w.speed();
    let args = Args::parse_from(crate::args());

    let timeout = match args.case {
        Case::Enter | Case::Out => Duration::from_secs(10),
        _ => return,
    }
    .div_f32(speed)
    // Success is detected as soon as it happens: a large minimal timeout does not slow down the
    // test, and let time to (maybe slow) app start and rendering
    .max(Duration::from_secs(15));

    if match args.case {
        Case::Enter => query.iter().any(|(_, v)| matches!(v, Visibility::Visible)),
        Case::Out => {
            state.start.elapsed().as_secs_f32() > 2. / speed
                && query.iter().any(|(_, v)| matches!(v, Visibility::Hidden))
        }
        _ => false,
    } {
        println!("✅ Success !");
        commands.write_message(bevy::app::AppExit::from_code(0));
    }

    if state.start.elapsed() > timeout {
        println!("❌ Test failed !");
        commands.write_message(bevy::app::AppExit::from_code(1));
    }
}
