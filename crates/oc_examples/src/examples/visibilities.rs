#![cfg_attr(not(feature = "test"), allow(dead_code, unused_imports))]
#![allow(clippy::unwrap_used)]

use std::time::Duration;
use std::{
    path::PathBuf,
    sync::atomic::{AtomicBool, Ordering},
};
#[cfg(feature = "test")]
use std::{sync::Mutex, time::Instant};

use bevy::prelude::*;

use crate::{
    logging, run,
    snapshot::SnapshotBuilder,
    utils::{self, Loaded},
};
use clap::{Parser, ValueEnum};
#[cfg(feature = "test")]
use oc_battle_gui::{
    entity::individual::IndividualIndex,
    ingame::individual::{Gesture, SetGestureEvent},
    states::{Game, GameConfig},
};
use oc_individual::order::Order;
#[allow(unused_imports)]
use oc_mod::shell::ShellIndex;
#[cfg(feature = "test")]
use oc_root::Wcfg;
use oc_root::{
    WorldConfig,
    geo::{WorldVec2, WorldVec3},
    side::Side,
    utils::Frequency,
};
use oc_utils::d2::Direction;
#[cfg(any(feature = "test", feature = "debug"))]
use oc_utils::let_some;

#[cfg(feature = "test")]
/// Minimal time to let bevy make "network" exchange with server, whatever the speed. Success is
/// detected as soon as it happens: a large value does not slow down tests, and let time to (maybe
/// slow) rendering
const MIN_TIMEOUT: Duration = Duration::from_secs(30);
const MIN_EXPLOSION_DELAY: Duration = Duration::from_secs(1);
const AFTER_SUCCESS_WAIT: Duration = Duration::from_secs(1);
const MOD: &str = "mods/tests1";

#[derive(Parser, Debug, Clone)]
#[command(version, about, long_about = None)]
struct Args {
    #[arg()]
    case: TestCase,

    #[arg(long, action)]
    test: bool,
}

#[cfg(feature = "test")]
impl Args {
    fn timeout(&self) -> Duration {
        match self.case {
            TestCase::Direct
            | TestCase::Through
            | TestCase::NotVisible
            | TestCase::Hidden
            | TestCase::VisibilityNearWall
            | TestCase::VisibilityNearWall2
            | TestCase::LovNearWall
            | TestCase::LovNearWall2 => Duration::from_secs(10),
            TestCase::Discover | TestCase::AlteredWall => Duration::from_secs(20),
            TestCase::MoveThenEnemyVisible => Duration::from_secs(40),
            TestCase::EnnemyVisibleAfterShot => Duration::from_secs(40),
        }
    }
}

#[derive(Debug, Clone, Copy, ValueEnum)]
enum TestCase {
    Direct,
    Through,
    NotVisible,
    Discover,
    MoveThenEnemyVisible,
    // FIXME BS NOW: implement hiding bonuses:
    //   - visibility when immobile
    //   - visibility when crawling ?
    // FIXME BS NOW 2: when fire on
    // FIXME BS NOW 3: tile nature should sometime (brick wall 90%, trunk 70%, etc) "block" projectile
    Hidden,
    /// Individual hidden behind walls becomes visible once an explosion destroyed them
    AlteredWall,
    EnnemyVisibleAfterShot,
    /// Watcher stands inside the BrickWall square, against its east wall: firsts lov tiles are
    /// ignored (`ignore_firsts_lov_tiles`), so enemies behind the east wall (first ignored tile)
    /// and behind the west wall (last ignored tile) are visible.
    VisibilityNearWall,
    /// Like [`TestCase::VisibilityNearWall`] (same enemies), but watcher stands against the west
    /// wall: east wall is now the last ignored tile, west wall the first one.
    VisibilityNearWall2,
    /// Same individuals than [`TestCase::VisibilityNearWall`]: lov paths (like displayed for a
    /// suppress order) from watcher to both enemies must ignore firsts tiles too (final opacity
    /// is 0.0)
    LovNearWall,
    /// Same individuals than [`TestCase::VisibilityNearWall2`], lov paths like
    /// [`TestCase::LovNearWall`]
    LovNearWall2,
}

impl TestCase {
    fn near_wall_watcher(&self) -> Option<[f32; 3]> {
        match self {
            TestCase::VisibilityNearWall | TestCase::LovNearWall => Some(VNW_WATCHER),
            TestCase::VisibilityNearWall2 | TestCase::LovNearWall2 => Some(VNW2_WATCHER),
            _ => None,
        }
    }
}

const ENNEMY_SUPPRESS_ORDER_DELAY: Duration = Duration::from_secs(5);
const ENNEMY_SUPPRESS_TARGET: [f32; 2] = [470., 198.];
const WEAPON: &str = "Weapon3";
const ENNEMY_MAGAZINES: usize = 4;

#[allow(unused)]
const DESTRUCTION_SHELL: ShellIndex = ShellIndex(3); // "Destruction Only (10 meters)"
#[allow(unused)]
const ALTERED_WALL_EXPLOSION_POSITION: [f32; 2] = [60., 78.];

// VisibilityNearWall(2): meadow1 BrickWall square (5 pixels tiles) has walls on tiles x=3 (pixels
// 15..20) and x=9 (pixels 45..50), from tile y=12 to y=18, with Concrete inside. The whole square
// is an interior (targets inside it are hidden), so watchers stand inside it and enemies stand
// outside, east and west of it. With 5 ignored firsts lov tiles:
//   - VisibilityNearWall: watcher against the east wall (tile x=8). Toward east, east wall (x=9)
//     is the first ignored tile. Toward west, west wall (x=3) is the last ignored one (x=7..3).
//   - VisibilityNearWall2: watcher against the west wall (tile x=4). Toward west, west wall (x=3)
//     is the first ignored tile. Toward east, east wall (x=9) is the last ignored one (x=5..9).
// Both enemies must be visible in both cases (one ignored tile less and the last one is hidden).
const VNW_WATCHER: [f32; 3] = [42.5, 77.5, 0.];
const VNW2_WATCHER: [f32; 3] = [22.5, 77.5, 0.];
const VNW_EAST_ENEMY: [f32; 3] = [82.5, 77.5, 0.];
const VNW_WEST_ENEMY: [f32; 3] = [7.5, 77.5, 0.];

// FIXME BS NOW: Pour que les soldats qui se cachent soient vraiment mieux protégés que ceux qui tirent:
//   - Ajouter aux tuiles une probabilité d'intercepter projectile quand hide
//   - Cette probabilité disparait lorsque le projectile approche et que le individual est Aiming (car plus hide)
pub fn main() -> Result<(), anyhow::Error> {
    logging::setup_logging()?;

    let args = Args::parse_from(crate::args());
    utils::ensure_test_feature(args.test);

    let mod_ = PathBuf::from(MOD);
    let map = PathBuf::from("maps/meadow1");
    let loaded = Loaded::new(&mod_, &map)?;
    let w = loaded
        .w
        .with_visibilities_tick(Frequency::each(std::time::Duration::from_millis(100)));

    // Precise shots to ensure kills
    #[cfg(feature = "debug")]
    if args.test && matches!(args.case, TestCase::EnnemyVisibleAfterShot) {
        WorldConfig::set_inaccuracy_spread_enabled(true);
        WorldConfig::set_inaccuracy_spread(0.0);
    }

    let individuals = individuals(&w, &loaded.mod_, &args);
    let squads = squads(&individuals, &args);
    let snapshot =
        SnapshotBuilder::fight(loaded.map, individuals, squads).build(w, &loaded.mod_)?;

    let example = run::Example::builder()
        .world(map)
        .mod_(mod_)
        .install(Box::new(install))
        .snapshot(snapshot)
        .test_app_exit_code(args.test)
        .mute(args.test);

    example.build().run()?;

    if args.test {
        utils::test_result(&SUCCESS)?;
    }

    Ok(())
}

fn magazine(mod_: &oc_mod::Mod) -> oc_mod::magazine::MagazineIndex {
    mod_.magazines
        .iter()
        .find(|m| m.name() == "Magazine1")
        .unwrap()
        .index()
}

/// One individual by side
fn individuals(w: &WorldConfig, mod_: &oc_mod::Mod, args: &Args) -> Vec<oc_individual::Individual> {
    let (a, b) = match args.case {
        TestCase::Direct => ([250., 250., 0.], [250., 150., 0.]),
        TestCase::Through => ([250., 250., 0.], [450., 250., 0.]),
        TestCase::NotVisible => ([250., 250., 0.], [450., 150., 0.]),
        TestCase::Discover | TestCase::MoveThenEnemyVisible => ([250., 225., 0.], [450., 140., 0.]),
        TestCase::Hidden => ([25., 224., 0.], [387., 198., 0.]),
        TestCase::AlteredWall => ([130., 75., 0.], [33., 78., 0.]),
        TestCase::VisibilityNearWall
        | TestCase::VisibilityNearWall2
        | TestCase::LovNearWall
        | TestCase::LovNearWall2 => {
            let watcher = args.case.near_wall_watcher().unwrap();
            return vec![
                utils::soldier(w, Side::A, watcher),
                utils::soldier(w, Side::B, VNW_EAST_ENEMY),
                utils::soldier(w, Side::B, VNW_WEST_ENEMY),
            ];
        }
        TestCase::EnnemyVisibleAfterShot => {
            return vec![
                utils::armed_soldier(w, mod_, Side::A, [120., 224., 0.], WEAPON),
                tests::individual::TestIndividual::builder()
                    .side(Side::B)
                    .position(WorldVec3::new(387., 198., 0.))
                    .weapons(utils::armed(mod_, WEAPON))
                    .magazines(vec![magazine(mod_); ENNEMY_MAGAZINES])
                    .build()
                    .make(w),
            ];
        }
    };

    vec![utils::soldier(w, Side::A, a), utils::soldier(w, Side::B, b)]
}

fn squads(
    individuals: &[oc_individual::Individual],
    args: &Args,
) -> Vec<oc_individual::squad::Squad> {
    let orders = match args.case {
        TestCase::Direct
        | TestCase::Through
        | TestCase::NotVisible
        | TestCase::Hidden
        | TestCase::AlteredWall => vec![],
        TestCase::Discover => vec![Order::MoveFastTo(WorldVec2::new(250., 110.))],
        // Enemy is visible from about y=124 to y=152 (whatever gestures). Destination is in the
        // middle of it, because when fast, individual can stop some pixels after destination.
        TestCase::MoveThenEnemyVisible => vec![Order::MoveTo(WorldVec2::new(250., 140.))],
        TestCase::EnnemyVisibleAfterShot
        | TestCase::VisibilityNearWall
        | TestCase::VisibilityNearWall2
        | TestCase::LovNearWall
        | TestCase::LovNearWall2 => vec![],
    };
    let ennemy_orders = match args.case {
        TestCase::EnnemyVisibleAfterShot => vec![Order::Hide(Direction::WEST)],
        _ => vec![],
    };
    let mut squads = vec![
        utils::squad(individuals, &[0], orders),
        utils::squad(individuals, &[1], ennemy_orders),
    ];
    if args.case.near_wall_watcher().is_some() {
        squads.push(utils::squad(individuals, &[2], vec![]));
    }
    squads
}

static SUCCESS: AtomicBool = AtomicBool::new(false);
#[allow(unused)]
static EXPLOSION_FIRED: AtomicBool = AtomicBool::new(false);
#[allow(unused)]
static SUPPRESS_ORDERED: AtomicBool = AtomicBool::new(false);

#[cfg(feature = "test")]
#[derive(Debug, Resource, Default)]
struct State {
    success: Option<Instant>,
    gestures: Vec<(oc_individual::IndividualIndex, oc_individual::Gesture)>,
    statuses: Vec<(oc_individual::IndividualIndex, oc_individual::Status)>,
}

#[allow(unused)]
fn install(app: &mut bevy::app::App) {
    let args = Args::parse_from(crate::args());

    #[cfg(feature = "test")]
    if args.test {
        app.add_systems(Update, test_tracker);
    }

    #[cfg(feature = "test")]
    app.init_resource::<State>();

    match args.case {
        TestCase::Direct
        | TestCase::Through
        | TestCase::NotVisible
        | TestCase::Discover
        | TestCase::MoveThenEnemyVisible
        | TestCase::Hidden
        | TestCase::VisibilityNearWall
        | TestCase::VisibilityNearWall2 => {
            #[cfg(feature = "test")]
            app.add_systems(Update, tracking)
                .add_observer(on_set_gesture);
        }
        TestCase::AlteredWall => {
            #[cfg(feature = "test")]
            app.add_systems(Update, tracking)
                .add_observer(on_set_gesture);
            #[cfg(feature = "debug")]
            app.add_systems(Update, fire_explosion);
        }
        TestCase::LovNearWall | TestCase::LovNearWall2 => {
            app.add_systems(Update, spawn_near_wall_lovs);
            #[cfg(feature = "test")]
            app.add_systems(Update, lov_tracking);
        }
        TestCase::EnnemyVisibleAfterShot => {
            #[cfg(feature = "test")]
            app.add_systems(Update, tracking)
                .add_observer(on_set_gesture)
                .add_observer(on_set_status);
            app.add_systems(Update, order_suppress);
        }
    }
}

/// Spawn lovs from watcher to both enemies, like suppress order does (from watcher weapon height
/// to a prone target height)
fn spawn_near_wall_lovs(
    mut commands: Commands,
    mut spawned: Local<bool>,
    g: Res<oc_battle_gui::states::GameConfig>,
    world: Res<oc_battle_gui::world::World>,
) {
    use oc_battle_gui::ingame::lov::{Lov, UpdateLovFor};

    if *spawned {
        return;
    }
    let Some(g) = &g.0 else { return };
    let Some(watcher) = world.individual(oc_individual::IndividualIndex(0)) else {
        return;
    };
    let position = WorldVec2::from(watcher.position);
    let Some(tile) = world.tile_at(&g.w, position) else {
        return;
    };
    let z = tile.z_pixels(&g.w) + watcher.gesture.body.weapon_z().pixels(&g.w);
    let start = position.extend(z);

    for target in [VNW_EAST_ENEMY, VNW_WEST_ENEMY] {
        let lov = Lov {
            start,
            stop: start,
            stop_plus_z: oc_individual::BodyGesture::Prone(Direction::NORTH).target_z(),
            sections: vec![],
            max: None,
            fade: false,
            opacity: None,
        };
        let entity = commands.spawn(lov).id();
        commands.trigger(UpdateLovFor(entity, WorldVec2::new(target[0], target[1])));
    }
    *spawned = true;
}

/// Both lovs (to east and west enemies) must be fully transparent
#[cfg(feature = "test")]
fn lov_tracking(mut state: ResMut<State>, lovs: Query<&oc_battle_gui::ingame::lov::Lov>) {
    let opacities: Vec<_> = lovs.iter().filter_map(|lov| lov.opacity).collect();
    if state.success.is_none() && opacities.len() == 2 && opacities.iter().all(|o| o.0 == 0.0) {
        state.success = Some(Instant::now());
        SUCCESS.store(true, Ordering::Relaxed);
    }
}

/// Suppress order for EnnemyVisibleAfterShot case
fn order_suppress(
    mut commands: Commands,
    mut since: Local<Option<std::time::Instant>>,
    w: Res<oc_root::Wcfg>,
) {
    use oc_battle_gui::network::output::ToServerEvent;
    use oc_individual::squad::SquadIndex;
    use oc_network::{SquadMessage, ToServer};

    let Some(w) = &w.0 else { return };
    if SUPPRESS_ORDERED.load(Ordering::Relaxed) {
        return;
    }

    let first = *since.get_or_insert_with(std::time::Instant::now);
    if first.elapsed() < ENNEMY_SUPPRESS_ORDER_DELAY.div_f32(w.speed()) {
        return;
    }

    SUPPRESS_ORDERED.store(true, Ordering::Relaxed);
    commands.trigger(ToServerEvent(ToServer::Squad(
        SquadIndex(1),
        SquadMessage::SetOrders(vec![Order::Suppress(ENNEMY_SUPPRESS_TARGET.into())]),
    )));
}

fn explosion_delay(speed: f32) -> Duration {
    Duration::from_secs(2)
        .div_f32(speed)
        .max(MIN_EXPLOSION_DELAY)
}

/// Destroy the walls
#[cfg(feature = "debug")]
fn fire_explosion(
    mut commands: Commands,
    mut fired: Local<Option<std::time::Instant>>,
    individuals: Query<&oc_battle_gui::entity::individual::IndividualIndex>,
    g: Res<oc_battle_gui::states::GameConfig>,
) {
    use oc_battle_gui::network::output::ToServerEvent;
    use oc_network::ToServer;

    let_some!(g = &g.0, return);
    if individuals.iter().count() < 2 {
        return;
    }

    // Let some time to observe the initial (hidden) state
    let first = *fired.get_or_insert_with(std::time::Instant::now);
    if first.elapsed() < explosion_delay(g.w.speed())
        || EXPLOSION_FIRED.swap(true, Ordering::Relaxed)
    {
        return;
    }

    commands.trigger(ToServerEvent(ToServer::DebugExplosion(
        DESTRUCTION_SHELL,
        WorldVec2::from(ALTERED_WALL_EXPLOSION_POSITION),
    )));
}

#[cfg(feature = "test")]
fn on_set_gesture(event: On<SetGestureEvent>, mut state: ResMut<State>) {
    state.gestures.push((event.0, event.1.clone()));
}

#[cfg(feature = "test")]
fn on_set_status(
    event: On<oc_battle_gui::ingame::individual::SetStatusEvent>,
    mut state: ResMut<State>,
) {
    state.statuses.push((event.0, event.1));
}

#[cfg(feature = "test")]
fn test_tracker(mut commands: Commands, game: Res<Game>, state: ResMut<State>, w: Res<Wcfg>) {
    let_some!(w = &w.0, return);
    let args = Args::parse_from(crate::args());
    let speed = w.speed();
    // Ensure a minimal timeout to let time to bevy to make "network" exchange with server
    let mut timeout = args.timeout().div_f32(speed).max(MIN_TIMEOUT);
    if matches!(args.case, TestCase::AlteredWall) {
        // Let time to see the effect of the explosion
        timeout = timeout.max(explosion_delay(speed) + Duration::from_secs(2));
    }
    if game.started.elapsed() > timeout
        || state
            .success
            .map(|success| success.elapsed() >= AFTER_SUCCESS_WAIT.div_f32(speed))
            .unwrap_or_default()
    {
        commands.write_message(bevy::app::AppExit::from_code(0));
    }
}

#[cfg(feature = "test")]
fn tracking(
    mut state: ResMut<State>,
    query: Query<(&IndividualIndex, &Visibility, &Gesture)>,
    g: Res<GameConfig>,
) {
    let_some!(g = &g.0, return);
    let args = Args::parse_from(crate::args());

    static I2_INVISIBLE_SINCE: Mutex<Option<Instant>> = Mutex::new(None);
    static I2_HIDDEN_BEFORE_EXPLOSION: AtomicBool = AtomicBool::new(false);
    static I2_VISIBLE_BEFORE_SUPPRESS: AtomicBool = AtomicBool::new(false);

    let i1_visible = query
        .iter()
        .any(|(i, v, _)| i.0 == oc_individual::IndividualIndex(0) && v == Visibility::Visible);
    let i1_gesture = query
        .iter()
        .filter_map(|(i, _, g)| (i.0 == oc_individual::IndividualIndex(0)).then_some(&g.0.body))
        .next();
    let i2_visible = query
        .iter()
        .any(|(i, v, _)| i.0 == oc_individual::IndividualIndex(1) && v == Visibility::Visible);
    let i2_gesture = query
        .iter()
        .filter_map(|(i, _, g)| (i.0 == oc_individual::IndividualIndex(1)).then_some(&g.0.body))
        .next();
    let i3_visible = query
        .iter()
        .any(|(i, v, _)| i.0 == oc_individual::IndividualIndex(2) && v == Visibility::Visible);

    if !i2_visible && I2_INVISIBLE_SINCE.lock().unwrap().is_none() {
        *I2_INVISIBLE_SINCE.lock().unwrap() = Some(Instant::now());
    }

    if i2_visible && !SUPPRESS_ORDERED.load(Ordering::Relaxed) {
        I2_VISIBLE_BEFORE_SUPPRESS.store(true, Ordering::Relaxed);
    }

    if !i2_visible && !EXPLOSION_FIRED.load(Ordering::Relaxed) {
        I2_HIDDEN_BEFORE_EXPLOSION.store(true, Ordering::Relaxed);
    }

    if match args.case {
        TestCase::Direct | TestCase::Through => {
            i1_visible
                && i2_visible
                && matches!(i1_gesture, Some(&oc_individual::BodyGesture::Prone(_)))
                && matches!(i2_gesture, Some(&oc_individual::BodyGesture::Prone(_)))
        }
        TestCase::NotVisible => {
            i1_visible
                && !i2_visible
                && matches!(i1_gesture, Some(&oc_individual::BodyGesture::StandUp(_)))
                && matches!(i2_gesture, Some(&oc_individual::BodyGesture::StandUp(_)))
        }
        TestCase::Discover => {
            i1_visible
                && i2_visible
                && matches!(i1_gesture, Some(&oc_individual::BodyGesture::Prone(_)))
                && matches!(i2_gesture, Some(&oc_individual::BodyGesture::Prone(_)))
        }
        TestCase::MoveThenEnemyVisible => state.gestures.iter().any(|(i, gesture)| {
            *i == oc_individual::IndividualIndex(0)
                && matches!(gesture.body, oc_individual::BodyGesture::Prone(_))
        }),
        TestCase::AlteredWall => {
            i1_visible
                && i2_visible
                && I2_HIDDEN_BEFORE_EXPLOSION.load(Ordering::Relaxed)
                && EXPLOSION_FIRED.load(Ordering::Relaxed)
        }
        TestCase::Hidden => {
            i1_visible
                && !i2_visible
                // FIXME BS NOW: add never been seen (must modify source code to begin in correct gesture)
                && I2_INVISIBLE_SINCE
                    .lock()
                    .unwrap()
                    .is_some_and(|s| s.elapsed().as_secs_f32() >= 1. / g.w.speed())
        }
        // Tracked by `lov_tracking`
        TestCase::LovNearWall | TestCase::LovNearWall2 => false,
        TestCase::VisibilityNearWall | TestCase::VisibilityNearWall2 => {
            i1_visible && i2_visible && i3_visible
        }
        TestCase::EnnemyVisibleAfterShot => {
            !I2_VISIBLE_BEFORE_SUPPRESS.load(Ordering::Relaxed)
                && SUPPRESS_ORDERED.load(Ordering::Relaxed)
                && state.statuses.iter().any(|(i, status)| {
                    *i == oc_individual::IndividualIndex(1)
                        && *status == oc_individual::Status::Dead
                })
        }
    } {
        // FIXME: must test individuals behavior/gesture too (hide)
        state.success = Some(Instant::now());
        SUCCESS.store(true, Ordering::Relaxed);
    }
}
