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

#[derive(Debug, Clone, Copy, ValueEnum, Resource)]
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
    // Next cases use the interiors_floors map, see `floors` module.
    /// Individual outside enters a three floors building (H3): it ends at its last floor (6m)
    EnterUpperFloor,
    /// Individual in H3 exits it: it ends on the ground
    ExitUpperFloor,
    /// Individual placed in H3 (without moving) is at its last floor from the start
    DeployedUpperFloor,
    /// Individual entering a one floor house (H1) stays on the ground
    SingleFloorUnchanged,
    /// Watcher at H3 last floor window sees an enemy prone behind a low wall
    UpperFloorSeesOverWall,
    /// Watcher on the ground at H3 foot (same distance) doesn't see the same enemy (a control
    /// enemy, in the open, is seen)
    GroundSeesNotOverWall,
    /// Watcher at H3 last floor window doesn't see an enemy behind another three floors building
    /// (T2), but sees one behind the one floor house (H1)
    TallBuildingBlocksSight,
    /// Individual in H3 survives an explosion which destroys its floor, then moves a bit: it ends
    /// on the ground
    DestroyedFloorFallsToGround,
    /// Shooter at H3 last floor window kills an enemy standing in the open near the building
    UpperFloorOccupantShootsDown,
    /// Shooter on the ground suppresses (H3 hides its occupants) an enemy at H3 last floor window
    /// and finally kills him: the building block under the floor doesn't stop all the shots
    UpperFloorOccupantCanBeShot,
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

    fn is_floors(&self) -> bool {
        matches!(
            self,
            Case::EnterUpperFloor
                | Case::ExitUpperFloor
                | Case::DeployedUpperFloor
                | Case::SingleFloorUnchanged
                | Case::UpperFloorSeesOverWall
                | Case::GroundSeesNotOverWall
                | Case::TallBuildingBlocksSight
                | Case::DestroyedFloorFallsToGround
                | Case::UpperFloorOccupantShootsDown
                | Case::UpperFloorOccupantCanBeShot
        )
    }

    fn map(&self) -> PathBuf {
        if self.is_floors() {
            PathBuf::from("maps/interiors_floors")
        } else if self.is_trench() {
            PathBuf::from("maps/meadow1")
        } else {
            PathBuf::from("maps/minidblue")
        }
    }

    /// Where to center the camera
    fn camera(&self) -> [f32; 2] {
        if self.is_floors() {
            floors::CAMERA
        } else if self.is_trench() {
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
            _ => unreachable!(),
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

    if args.case.is_floors() {
        let w = floors::world_config(w, args.case);
        let individuals = floors::individuals(&w, &loaded.mod_, &tiles, args.case);
        let squads = floors::squads(&individuals, args.case);
        let snapshot =
            SnapshotBuilder::fight(loaded.map, individuals, squads).build(w, &loaded.mod_)?;
        run::Example::builder()
            .world(map)
            .mod_(args.mod_.clone())
            .snapshot(snapshot)
            .test_app_exit_code(args.test)
            .mute(args.test)
            .install(Box::new(move |app| install(app, &args)))
            .build()
            .run()?;
        return Ok(());
    }

    let individuals = individuals(&w, &tiles, &args);
    let squads = squads(&individuals, &args);
    let snapshot = SnapshotBuilder::fight(tiles, individuals, squads).build(w, &loaded.mod_)?;

    let example = run::Example::builder()
        .world(map)
        .mod_(args.mod_.clone())
        .snapshot(snapshot)
        .test_app_exit_code(args.test)
        .mute(args.test);
    // Trench cases check explosion protection only: tile save (random) must not spare the
    // individual
    #[cfg(feature = "debug")]
    let example = example.natures_save(match args.case.is_trench() {
        true => vec![("Trench".to_string(), 0.0)],
        false => vec![],
    });

    let example = example.install(Box::new(move |app| install(app, &args)));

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
        _ => unreachable!(),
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
        _ => unreachable!(),
    }
}

fn install(app: &mut bevy::app::App, args: &Args) {
    app.insert_resource(args.case);
    let camera = WorldVec2::from(args.case.camera());
    app.add_observer(move |_: On<GameConfigReceived>, mut commands: Commands| {
        commands.trigger(CenterCameraOn(camera));
    });

    if args.case.is_floors() {
        floors::install(app, args.case, args.test);
    } else if args.case.is_explosion() {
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
    case: Res<Case>,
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
    let explosions = case.explosions(g.w.speed());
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
    case: Res<Case>,
    individuals: Query<(
        &oc_battle_gui::entity::individual::IndividualIndex,
        &oc_battle_gui::ingame::individual::Status,
    )>,
) {
    let_some!(g = &g.0, return);
    let expected = case.individual_positions().len();
    if individuals.iter().count() < expected {
        return;
    }
    let fired = *test.fired.get_or_insert_with(Instant::now);

    let dead = individuals
        .iter()
        .any(|(_, status)| matches!(status.0, oc_individual::Status::Dead));
    let all_fired = fired_.count == case.explosions(g.w.speed()).len()
        && fired_.frames_since_last >= MIN_FRAMES_AFTER_LAST_EXPLOSION;
    let elapsed = all_fired && fired.elapsed() > case.test_duration(g.w.speed());
    if !(dead || elapsed) {
        return;
    }

    if dead == case.expect_dead() {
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
    case: Res<Case>,
) {
    let_some!(g = &g.0, return);
    let speed = g.w.speed();

    let timeout = match *case {
        Case::Enter | Case::Out => Duration::from_secs(10),
        _ => return,
    }
    .div_f32(speed)
    // Success is detected as soon as it happens: a large minimal timeout does not slow down the
    // test, and let time to (maybe slow) app start and rendering
    .max(Duration::from_secs(15));

    if match *case {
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

/// Cases on the interiors_floors map: a three floors building (H3, its window at east), a one floor
/// house (H1, north-east of H3 window), another three floors building (T2, south-east of H3
/// window) and a low stone wall (0.7m) east of them. One tile is one meter, ground is at 2m.
mod floors {
    use std::time::Duration;
    #[cfg(feature = "test")]
    use std::time::Instant;

    use bevy::prelude::*;
    use oc_individual::{
        BodyGesture, Gesture, Individual, IndividualIndex,
        behavior::Behavior,
        order::Order,
        squad::{Squad, SquadIndex},
    };
    use oc_mod::Mod;
    use oc_root::{WorldConfig, geo::WorldVec2, physics::Meters, side::Side, utils::Frequency};
    use oc_utils::d2::Direction;
    use oc_world::tile::Tile;
    use tests::{individual::TestIndividual, squad::TestSquad};

    use super::Case;
    use crate::utils;

    pub const CAMERA: [f32; 2] = [180., 130.];

    /// H3 last floor, against its east window
    const H3_WINDOW: [f32; 2] = [142.5, 127.5];
    const H3_CENTER: [f32; 2] = [127.5, 127.5];
    /// Near H3 center, where to move after the floor collapse
    const H3_NEAR_CENTER: [f32; 2] = [117.5, 127.5];
    /// Outside, in front of H3 west door
    const H3_DOOR_OUTSIDE: [f32; 2] = [87.5, 122.5];
    /// Outside, on the ground at H3 east foot
    const H3_FOOT: [f32; 2] = [152.5, 127.5];
    /// Outside, in front of H1 west door
    const H1_DOOR_OUTSIDE: [f32; 2] = [152.5, 87.5];
    const H1_INSIDE: [f32; 2] = [182.5, 92.5];
    /// 4.5m behind the low wall, 37m from H3 window
    const BEHIND_LOW_WALL: [f32; 2] = [327.5, 127.5];
    /// In the open, seen from H3 foot
    const OPEN_CONTROL: [f32; 2] = [227.5, 112.5];
    /// 30m from H3 window, T2 between them
    const BEHIND_T2: [f32; 2] = [247.5, 232.5];
    /// 30m from H3 window, H1 between them
    const BEHIND_H1: [f32; 2] = [247.5, 22.5];
    /// In the open, 20m from H3 window
    const OPEN_NEAR_H3: [f32; 2] = [242.5, 127.5];
    /// On the ground, 25m from H3 window
    const GROUND_SHOOTER: [f32; 2] = [267.5, 127.5];

    const WEAPON: &str = "Weapon3";
    const MAGAZINE: &str = "Magazine1";
    const MAGAZINES: usize = 20;
    /// Last floor of three floors buildings
    const UPPER_FLOOR: Meters = Meters(6.);

    pub fn world_config(w: WorldConfig, case: Case) -> WorldConfig {
        let w = w.with_visibilities_tick(Frequency::each(Duration::from_millis(100)));
        // Precise shots to kill the enemy from H3 window
        #[cfg(feature = "debug")]
        let w = match case {
            Case::UpperFloorOccupantShootsDown => {
                w.with_debug_inaccuracy_spread(Some(oc_root::inaccuracy::Inaccuracy::ZERO))
            }
            _ => w,
        };
        #[cfg(not(feature = "debug"))]
        let _ = case;
        w
    }

    pub fn individuals(w: &WorldConfig, mod_: &Mod, tiles: &[Tile], case: Case) -> Vec<Individual> {
        let at = |position: [f32; 2]| utils::on_ground(w, tiles, WorldVec2::from(position));
        let soldier = |side, position| utils::soldier(w, side, at(position));
        let hiding = |position| {
            TestIndividual::builder()
                .side(Side::B)
                .position(at(position))
                .behavior(Behavior::Hide(Direction::WEST))
                .gesture(Gesture::body(BodyGesture::Prone(Direction::WEST)))
                .build()
                .make(w)
        };
        let shooter = |position| -> Individual {
            let magazine = mod_
                .magazines
                .iter()
                .find(|m| m.name() == MAGAZINE)
                .unwrap()
                .index();
            TestIndividual::builder()
                .side(Side::A)
                .position(at(position))
                .weapons(utils::armed(mod_, WEAPON))
                .magazines(vec![magazine; MAGAZINES])
                .build()
                .make(w)
        };

        match case {
            Case::EnterUpperFloor => vec![soldier(Side::A, H3_DOOR_OUTSIDE)],
            Case::ExitUpperFloor | Case::DeployedUpperFloor | Case::DestroyedFloorFallsToGround => {
                vec![soldier(Side::A, H3_CENTER)]
            }
            Case::SingleFloorUnchanged => vec![soldier(Side::A, H1_DOOR_OUTSIDE)],
            Case::UpperFloorSeesOverWall => {
                vec![soldier(Side::A, H3_WINDOW), hiding(BEHIND_LOW_WALL)]
            }
            Case::GroundSeesNotOverWall => vec![
                soldier(Side::A, H3_FOOT),
                hiding(BEHIND_LOW_WALL),
                soldier(Side::B, OPEN_CONTROL),
            ],
            Case::TallBuildingBlocksSight => vec![
                soldier(Side::A, H3_WINDOW),
                hiding(BEHIND_T2),
                hiding(BEHIND_H1),
            ],
            Case::UpperFloorOccupantShootsDown => {
                vec![shooter(H3_WINDOW), soldier(Side::B, OPEN_NEAR_H3)]
            }
            Case::UpperFloorOccupantCanBeShot => {
                vec![shooter(GROUND_SHOOTER), soldier(Side::B, H3_WINDOW)]
            }
            _ => unreachable!(),
        }
    }

    pub fn squads(individuals: &[Individual], case: Case) -> Vec<Squad> {
        let orders = match case {
            Case::EnterUpperFloor => vec![Order::MoveFastTo(WorldVec2::from(H3_CENTER))],
            Case::ExitUpperFloor => vec![Order::MoveFastTo(WorldVec2::from(H3_DOOR_OUTSIDE))],
            Case::SingleFloorUnchanged => vec![Order::MoveFastTo(WorldVec2::from(H1_INSIDE))],
            Case::UpperFloorOccupantCanBeShot => vec![Order::Suppress(WorldVec2::from(H3_WINDOW))],
            _ => vec![],
        };
        individuals
            .iter()
            .enumerate()
            .map(|(i, individual)| {
                let orders = match (i, &individual.behavior) {
                    (0, _) => orders.clone(),
                    (_, Behavior::Hide(direction)) => vec![Order::Hide(*direction)],
                    _ => vec![],
                };
                TestSquad::builder()
                    .side(individual.side)
                    .position(individual.position.into())
                    .members(vec![IndividualIndex(i as u64)])
                    .orders(orders)
                    .build()
                    .make()
            })
            .collect()
    }

    /// Where the individual 0 must end, and its expected height above the ground there
    fn expected_end(case: Case) -> Option<([f32; 2], Meters)> {
        match case {
            Case::EnterUpperFloor => Some((H3_CENTER, UPPER_FLOOR)),
            Case::ExitUpperFloor => Some((H3_DOOR_OUTSIDE, Meters::ZERO)),
            Case::DeployedUpperFloor => Some((H3_CENTER, UPPER_FLOOR)),
            Case::SingleFloorUnchanged => Some((H1_INSIDE, Meters::ZERO)),
            Case::DestroyedFloorFallsToGround => Some((H3_NEAR_CENTER, Meters::ZERO)),
            _ => None,
        }
    }

    #[allow(unused_variables)]
    pub fn install(app: &mut App, case: Case, test: bool) {
        if matches!(case, Case::DestroyedFloorFallsToGround) {
            #[cfg(feature = "debug")]
            app.add_systems(Update, collapse_then_move);
        }

        #[cfg(feature = "test")]
        if test {
            app.insert_resource(Tracking::default())
                .add_systems(Update, track);
        }
    }

    /// Delay after which collapse explosion is fired, then after which the move order is given
    fn collapse_delay(speed: f32) -> Duration {
        Duration::from_secs(2)
            .div_f32(speed)
            .max(Duration::from_millis(500))
    }

    /// Destroy the floor under individual 0, then order it to move a bit
    #[cfg(feature = "debug")]
    fn collapse_then_move(
        mut commands: Commands,
        mut step: Local<(Option<std::time::Instant>, u8)>,
        world: Res<oc_battle_gui::world::World>,
        g: Res<oc_battle_gui::states::GameConfig>,
    ) {
        use oc_battle_gui::network::output::ToServerEvent;
        use oc_network::{SquadMessage, ToServer};

        let Some(g) = &g.0 else { return };
        if world.individual(IndividualIndex(0)).is_none() {
            return;
        }
        let start = *step.0.get_or_insert_with(std::time::Instant::now);
        let delay = collapse_delay(g.w.speed());
        match step.1 {
            0 if start.elapsed() > delay => {
                commands.trigger(ToServerEvent(ToServer::DebugExplosion(
                    super::DESTRUCTION_SHELL,
                    WorldVec2::from(H3_CENTER),
                )));
                step.1 = 1;
            }
            1 if start.elapsed() > delay * 2 => {
                commands.trigger(ToServerEvent(ToServer::Squad(
                    SquadIndex(0),
                    SquadMessage::SetOrders(vec![Order::MoveFastTo(WorldVec2::from(
                        H3_NEAR_CENTER,
                    ))]),
                )));
                step.1 = 2;
            }
            _ => {}
        }
    }

    #[cfg(feature = "test")]
    #[derive(Debug, Resource, Default)]
    struct Tracking {
        start: Option<Instant>,
        /// Since when the success condition is (continuously) true
        success_since: Option<Instant>,
        /// An individual expected to be invisible was seen
        seen: bool,
        /// Individual 0 was at an unexpected height
        wrong_z: Option<f32>,
    }

    /// Visibility of individual `i` in the gui
    #[cfg(feature = "test")]
    fn visible(
        individuals: &Query<(
            &oc_battle_gui::entity::individual::IndividualIndex,
            &Visibility,
            &oc_battle_gui::ingame::individual::Status,
        )>,
        i: u64,
    ) -> bool {
        individuals
            .iter()
            .any(|(i_, v, _)| i_.0 == IndividualIndex(i) && *v == Visibility::Visible)
    }

    #[cfg(feature = "test")]
    fn dead(
        individuals: &Query<(
            &oc_battle_gui::entity::individual::IndividualIndex,
            &Visibility,
            &oc_battle_gui::ingame::individual::Status,
        )>,
        i: u64,
    ) -> bool {
        individuals.iter().any(|(i_, _, status)| {
            i_.0 == IndividualIndex(i) && matches!(status.0, oc_individual::Status::Dead)
        })
    }

    #[cfg(feature = "test")]
    fn track(
        mut commands: Commands,
        mut tracking: ResMut<Tracking>,
        g: Res<oc_battle_gui::states::GameConfig>,
        world: Res<oc_battle_gui::world::World>,
        individuals: Query<(
            &oc_battle_gui::entity::individual::IndividualIndex,
            &Visibility,
            &oc_battle_gui::ingame::individual::Status,
        )>,
    ) {
        let Some(g) = &g.0 else { return };
        let w = &g.w;
        let speed = w.speed();
        let case = <super::Args as clap::Parser>::parse_from(crate::args()).case;
        let Some(individual) = world.individual(IndividualIndex(0)) else {
            return;
        };
        let start = *tracking.start.get_or_insert_with(Instant::now);
        let elapsed = start.elapsed();
        // Success is detected as soon as it happens: a large minimal timeout does not slow down
        // the test, and let time to (maybe slow) app start and rendering
        let timeout = match case {
            Case::UpperFloorOccupantCanBeShot => Duration::from_secs(120),
            _ => Duration::from_secs(30),
        }
        .div_f32(speed)
        .max(Duration::from_secs(30));
        // Time to observe an expected invisibility (or a stable height)
        let observe = Duration::from_secs(3)
            .div_f32(speed)
            .max(Duration::from_secs(2));

        let position = individual.position;
        let ground = world
            .tile_at(w, WorldVec2::new(position.x, position.y))
            .map(|tile| tile.z_pixels(w));
        let at_height = |height: Meters| {
            ground.is_some_and(|ground| (position.z - (ground + height.pixels(w))).abs() <= 1.0)
        };
        let at = |target: [f32; 2]| {
            WorldVec2::new(position.x, position.y).distance(WorldVec2::from(target))
                // Fast moves can stop some pixels after their destination
                <= 2. * w.geo_pixels_per_tile() as f32
        };

        let success = match case {
            Case::DeployedUpperFloor => {
                if !at_height(UPPER_FLOOR) {
                    tracking.wrong_z = Some(position.z);
                }
                tracking.wrong_z.is_none() && elapsed > observe
            }
            Case::EnterUpperFloor
            | Case::ExitUpperFloor
            | Case::SingleFloorUnchanged
            | Case::DestroyedFloorFallsToGround => {
                let (target, height) = expected_end(case).unwrap();
                let moved = !matches!(case, Case::DestroyedFloorFallsToGround)
                    || elapsed > collapse_delay(speed) * 2;
                moved && !dead(&individuals, 0) && at(target) && at_height(height)
            }
            Case::UpperFloorSeesOverWall => visible(&individuals, 1),
            Case::GroundSeesNotOverWall => {
                tracking.seen |= visible(&individuals, 1);
                visible(&individuals, 0) && visible(&individuals, 2) && elapsed > observe
            }
            Case::TallBuildingBlocksSight => {
                tracking.seen |= visible(&individuals, 1);
                visible(&individuals, 2) && elapsed > observe
            }
            Case::UpperFloorOccupantShootsDown | Case::UpperFloorOccupantCanBeShot => {
                dead(&individuals, 1)
            }
            _ => unreachable!(),
        };

        // Fails as soon as an expectation is broken
        let failure = if tracking.seen {
            Some("an individual expected invisible was seen".to_string())
        } else if dead(&individuals, 0) && matches!(case, Case::DestroyedFloorFallsToGround) {
            Some("individual died".to_string())
        } else {
            tracking
                .wrong_z
                .map(|z| format!("individual at z {z} (ground {ground:?})"))
        };
        if let Some(failure) = failure {
            eprintln!("❌ Test failed ! {failure}");
            commands.write_message(bevy::app::AppExit::from_code(1));
            return;
        }

        if !success {
            tracking.success_since = None;
        } else if tracking
            .success_since
            .get_or_insert_with(Instant::now)
            .elapsed()
            >= Duration::from_millis(500).div_f32(speed)
        {
            println!("✅ Success !");
            commands.write_message(bevy::app::AppExit::from_code(0));
            return;
        }

        if elapsed > timeout {
            eprintln!("❌ Test failed ! Timeout (individual 0 at {position:?}, ground {ground:?})");
            commands.write_message(bevy::app::AppExit::from_code(1));
        }
    }
}
