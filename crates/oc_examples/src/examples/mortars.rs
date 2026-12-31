//! Mortar team end to end cases: setup, fire cycle, reload from assistant, orders, friend guard.
//!
//! Map is meadow1 (100m x 100m, 5 pixels per meter). Mortar team is in the open meadow, south,
//! firing to the north. Enemies are unarmed and all individuals immortal (the battle would end
//! when the enemy dies), except when a case kills one (see `DebugKillIndividual`).
#![allow(clippy::unwrap_used)]

#[cfg(feature = "test")]
use std::{
    collections::HashMap,
    sync::atomic::Ordering,
    time::{Duration, Instant},
};
use std::{path::PathBuf, sync::atomic::AtomicBool};

use bevy::prelude::*;
use clap::{Parser, ValueEnum};

#[cfg(feature = "test")]
use crate::utils::Outcome;
use crate::{
    logging, run,
    snapshot::SnapshotBuilder,
    utils::{self, Loaded, side_squad},
};
#[cfg(feature = "test")]
use oc_battle_gui::{
    fx::FxEvent,
    ingame::{
        individual::{SetMagazinesEvent, SetStatusEvent, SetWeaponsEvent},
        input::projectile::InsertProjectileEvent,
    },
    network::output::ToServerEvent,
    states::{Game, GameConfig},
    world::World,
};
use oc_individual::{Individual, IndividualIndex, order::Order, squad::Squad};
#[cfg(feature = "test")]
use oc_network::ToServer;
#[cfg(feature = "test")]
use oc_root::{Wcfg, physics::Meters};
use oc_root::{
    WorldConfig,
    geo::{WorldVec2, WorldVec3},
    side::Side,
};
#[cfg(feature = "test")]
use oc_utils::let_some;
use tests::{
    individual::TestIndividual,
    weapons::{TestWeapon, TestWeapons},
};

#[cfg(feature = "test")]
const AFTER_SUCCESS_WAIT: Duration = Duration::from_secs(1);

#[derive(Parser, Debug, Clone, Resource)]
#[command(version, about, long_about = None)]
struct Args {
    #[arg()]
    case: TestCase,

    #[arg(long, action)]
    test: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
enum TestCase {
    /// Gunner (empty mortar, no bomb) with its assistant 2m behind carrying 5 bombs, enemy 60m
    /// away: at least 3 bombs are taken from the assistant and explode
    ReloadFromAssistant,
    /// Gunner (filled mortar) and a squad mate without bomb: one bomb only is fired
    NoAssistantNoReload,
    /// Gunner (filled mortar) and its assistant, killed as soon as the first bomb is fired: at
    /// most one more bomb (already loaded) is fired, no bomb is taken from the dead assistant
    AssistantDiesMidFire,
    /// M2 mortar team (tests1 copy of std1, minimum range 45m) and an enemy 30m away: no mortar setup nor fire,
    /// the gunner uses its carbine
    UnderMinRange,
    /// Delay between the bomb leaving the mortar and its explosion is the flight time (distance
    /// divided by weapon velocity)
    ImpactDelay,
    /// Suppress order on a position (no visible enemy): bombs land around the position
    SuppressOrderOnPosition,
    /// Engage order on an enemy hidden behind the hedge: bombs are fired anyway, and scattered by
    /// the observer opacity
    EngageHiddenTarget,
    /// Nearest enemy has a friend 3m away: automatic fire chooses the other (farther) enemy
    AutoRefusedNearFriend,
    /// Suppress order on the enemy which has a friend 3m away: the player order is fired anyway
    SuppressIgnoresFriendGuard,
    /// M2 mortar team (std1) with its mortar half set up, ordered to move: the setup is lost as
    /// soon as the gunner moves, then done again at the destination before firing
    MoveUndeploysAndResetsSetup,
    /// Engage order on a running enemy: bombs follow it
    EngageMovingTarget,
    /// Granatwerfer team (std1, 3 men): the first bearer (2 bombs) becomes empty, then the second
    /// one (20m away) joins the gunner and gives its bombs
    Grw34ReserveAssistant,
}

impl TestCase {
    /// Maximum duration of the case, in game time
    #[cfg(feature = "test")]
    fn timeout(&self) -> Duration {
        Duration::from_secs(match self {
            TestCase::ReloadFromAssistant
            | TestCase::NoAssistantNoReload
            | TestCase::AssistantDiesMidFire
            | TestCase::UnderMinRange
            | TestCase::ImpactDelay
            | TestCase::SuppressOrderOnPosition
            | TestCase::AutoRefusedNearFriend
            | TestCase::SuppressIgnoresFriendGuard => 45,
            TestCase::EngageHiddenTarget | TestCase::EngageMovingTarget => 60,
            TestCase::MoveUndeploysAndResetsSetup => 90,
            TestCase::Grw34ReserveAssistant => 120,
        })
    }
}

/// Mortar of tests1 mod (min range 10m, setup 2s, aim 1s, reload 1s, velocity 50m/s)
const T_MORTAR: &str = "Mortar1";
const T_BOMB: &str = "MortarBomb1";
const T_PRIMARY: &str = "Weapon3";
/// M2 mortar (copied from std1 mod) (min range 45m, setup 8s)
const S_MORTAR: &str = "M2 60mm mortar";
const S_BOMB: &str = "M49A2 bomb";
const S_PRIMARY: &str = "M1 Carbine";
const S_PRIMARY_MAGAZINE: &str = "M1Carbine15x";
const S_ASSISTANT_PRIMARY: &str = "M1 Garand";
/// Granatwerfer 34 (copied from std1 mod) (min range 60m, setup 12s)
const G_MORTAR: &str = "8 cm Granatwerfer 34";
const G_BOMB: &str = "Wgr 34 bomb";
const G_PRIMARY: &str = "Karabiner 98k";

/// Gunner, and its assistant 2m behind it (south)
const GUNNER: [f32; 3] = [250., 470., 0.];
const ASSISTANT: [f32; 3] = [250., 480., 0.];
/// Second bomb bearer (Granatwerfer team), 20m east of the gunner
const RESERVE: [f32; 3] = [350., 470., 0.];
/// Enemies in the open meadow, north of the gunner
const ENEMY_30M: [f32; 3] = [250., 320., 0.];
const ENEMY_60M: [f32; 3] = [250., 170., 0.];
const ENEMY_70M: [f32; 3] = [250., 120., 0.];
const ENEMY_80M: [f32; 3] = [250., 70., 0.];
/// Enemy behind the north-south hedge (not visible from the mortar team)
const HIDDEN_ENEMY: [f32; 3] = [470., 60., 0.];
/// Point of the suppress order (70m north), without enemy near it
const SUPPRESS_POINT: [f32; 2] = [250., 120.];
/// Near enemy (48m) with a friend 3m north of it, and a far enemy (92m) without friend near it
const NEAR_ENEMY: [f32; 3] = [350., 250., 0.];
const NEAR_ENEMY_FRIEND: [f32; 3] = [350., 235., 0.];
const FAR_ENEMY: [f32; 3] = [150., 20., 0.];
/// Initial setup progress of the mortar, and destination of the move order (8m away)
const MOVE_INITIAL_SETUP: f32 = 0.9;
const MOVE_DESTINATION: [f32; 2] = [220., 445.];
/// Running enemy, from the west to the north-east
const RUNNING_ENEMY: [f32; 3] = [150., 300., 0.];
const RUNNING_ENEMY_DESTINATION: [f32; 2] = [370., 20.];
/// Bombs carried by the assistant(s)
const ASSISTANT_BOMBS: usize = 5;
const GRW_FIRST_BEARER_BOMBS: usize = 2;
/// Hidden enemy is near the map east edge: scattered bombs can land (and explode) out of the map
const HIDDEN_TARGET_BOMBS: usize = 15;

#[cfg(feature = "test")]
const I_GUNNER: IndividualIndex = IndividualIndex(0);
#[cfg(feature = "test")]
const I_ASSISTANT: IndividualIndex = IndividualIndex(1);
#[cfg(feature = "test")]
const I_RESERVE: IndividualIndex = IndividualIndex(2);

pub fn main() -> Result<(), anyhow::Error> {
    logging::setup_logging()?;

    let args = Args::parse_from(crate::args());
    utils::ensure_test_debug_features(args.test);

    let mod_ = PathBuf::from("mods/tests1");
    let map = PathBuf::from("maps/meadow1");
    let loaded = Loaded::new(&mod_, &map)?;
    let Loaded {
        mod_: mod__,
        map: map_,
        w,
        ..
    } = loaded;

    // Bombs would kill the enemy and end the battle (see `AssistantDiesMidFire` for a death)
    #[cfg(feature = "debug")]
    let w = w.with_debug_immortality(true);
    // A lone enemy stunned by bombs would break its side morale and end the battle
    let w = w.with_morale_end_threshold(0.);
    // std1 bombs shrapnel radius (39m M2, 60m Granatwerfer 34) plus the full observer opacity
    // scatter (cap 3.0 * 10m) exceed the enemy distance: the gunner itself is a friend near the
    // target and automatic fire is refused. Limit the opacity part of the safety radius.
    let w = match args.case {
        TestCase::MoveUndeploysAndResetsSetup | TestCase::Grw34ReserveAssistant => {
            w.with_mortar_opacity_cap(1.0)
        }
        _ => w,
    };
    // A bomb landing near the running enemy would stun it (about 50 seconds) and stop it: bombs
    // can't follow it. Happens when the first bombs explode early enough (scheduler and physics
    // timings vary a lot at high game speed).
    let w = match args.case {
        TestCase::EngageMovingTarget => w.with_explosion_stunned_value(oc_root::behavior::Stun(0.)),
        _ => w,
    };

    let individuals = individuals(&w, &mod__, args.case);
    let squads = squads(&individuals, args.case);
    let snapshot = SnapshotBuilder::fight(map_, individuals, squads).build(w, &mod__)?;

    let example = run::Example::builder()
        .world(map)
        .mod_(mod_)
        .snapshot(snapshot)
        .test_app_exit_code(args.test)
        .mute(args.test);

    #[cfg(feature = "test")]
    let example = example.install(Box::new({
        let args = args.clone();
        move |app| install(app, &args)
    }));

    example.build().run()?;

    if args.test {
        utils::test_result(&SUCCESS)?;
    }

    Ok(())
}

/// Weapons, bombs and primary weapon names of the mortar used by `case`
fn names(case: TestCase) -> (&'static str, &'static str, &'static str) {
    match case {
        TestCase::UnderMinRange | TestCase::MoveUndeploysAndResetsSetup => {
            (S_MORTAR, S_BOMB, S_PRIMARY)
        }
        TestCase::Grw34ReserveAssistant => (G_MORTAR, G_BOMB, G_PRIMARY),
        _ => (T_MORTAR, T_BOMB, T_PRIMARY),
    }
}

fn individuals(w: &WorldConfig, mod_: &oc_mod::Mod, case: TestCase) -> Vec<Individual> {
    let (mortar, bomb, primary) = names(case);
    let bomb = mod_.magazine_from_name(bomb).unwrap().index();
    let filled = !matches!(case, TestCase::ReloadFromAssistant);
    let mut mortar = match filled {
        true => TestWeapon::filled(mod_, mortar).make(),
        false => TestWeapon::not_filled(mod_, mortar).make(),
    };
    if case == TestCase::MoveUndeploysAndResetsSetup {
        mortar.setup = oc_root::utils::Progress(MOVE_INITIAL_SETUP);
    }
    let gunner_magazines = match case {
        TestCase::UnderMinRange | TestCase::MoveUndeploysAndResetsSetup => {
            let magazine = mod_.magazine_from_name(S_PRIMARY_MAGAZINE).unwrap().index();
            vec![magazine; 4]
        }
        _ => vec![],
    };
    let gunner = TestIndividual::builder()
        .side(Side::A)
        .position(WorldVec3::from(GUNNER))
        .weapons(
            TestWeapons::builder()
                .primary(TestWeapon::filled(mod_, primary).make())
                .support(mortar)
                .build()
                .make(),
        )
        .magazines(gunner_magazines)
        .build()
        .make(w);
    let assistant_primary = match case {
        TestCase::UnderMinRange | TestCase::MoveUndeploysAndResetsSetup => S_ASSISTANT_PRIMARY,
        _ => primary,
    };
    let bearer = |position: [f32; 3], bombs: usize| {
        utils::armed_soldier(w, mod_, Side::A, position, assistant_primary)
            .with_magazines(vec![bomb; bombs])
    };
    let enemy = |position: [f32; 3]| utils::soldier(w, Side::B, position);
    let friend = |position: [f32; 3]| utils::soldier(w, Side::A, position);

    match case {
        TestCase::ReloadFromAssistant | TestCase::AssistantDiesMidFire => {
            vec![gunner, bearer(ASSISTANT, ASSISTANT_BOMBS), enemy(ENEMY_60M)]
        }
        TestCase::NoAssistantNoReload => vec![gunner, bearer(ASSISTANT, 0), enemy(ENEMY_60M)],
        TestCase::UnderMinRange => {
            vec![gunner, bearer(ASSISTANT, ASSISTANT_BOMBS), enemy(ENEMY_30M)]
        }
        TestCase::ImpactDelay => vec![gunner, bearer(ASSISTANT, ASSISTANT_BOMBS), enemy(ENEMY_80M)],
        TestCase::SuppressOrderOnPosition => vec![
            gunner,
            bearer(ASSISTANT, ASSISTANT_BOMBS),
            enemy(HIDDEN_ENEMY),
        ],
        TestCase::EngageHiddenTarget => vec![
            gunner,
            bearer(ASSISTANT, HIDDEN_TARGET_BOMBS),
            enemy(HIDDEN_ENEMY),
        ],
        TestCase::AutoRefusedNearFriend | TestCase::SuppressIgnoresFriendGuard => vec![
            gunner,
            bearer(ASSISTANT, ASSISTANT_BOMBS),
            enemy(NEAR_ENEMY),
            friend(NEAR_ENEMY_FRIEND),
            enemy(FAR_ENEMY),
        ],
        TestCase::MoveUndeploysAndResetsSetup => {
            vec![gunner, bearer(ASSISTANT, ASSISTANT_BOMBS), enemy(ENEMY_70M)]
        }
        TestCase::EngageMovingTarget => vec![
            gunner,
            bearer(ASSISTANT, ASSISTANT_BOMBS),
            enemy(RUNNING_ENEMY),
        ],
        TestCase::Grw34ReserveAssistant => vec![
            gunner,
            bearer(ASSISTANT, GRW_FIRST_BEARER_BOMBS),
            bearer(RESERVE, ASSISTANT_BOMBS),
            enemy(ENEMY_80M),
        ],
    }
}

fn squads(individuals: &[Individual], case: TestCase) -> Vec<Squad> {
    let team = |orders| side_squad(individuals, &[0, 1], orders);
    match case {
        TestCase::ReloadFromAssistant
        | TestCase::NoAssistantNoReload
        | TestCase::AssistantDiesMidFire
        | TestCase::UnderMinRange
        | TestCase::ImpactDelay => vec![team(vec![]), side_squad(individuals, &[2], vec![])],
        TestCase::MoveUndeploysAndResetsSetup => vec![
            team(vec![Order::MoveTo(WorldVec2::from(MOVE_DESTINATION))]),
            side_squad(individuals, &[2], vec![]),
        ],
        TestCase::SuppressOrderOnPosition => vec![
            team(vec![Order::Suppress(WorldVec2::from(SUPPRESS_POINT))]),
            side_squad(individuals, &[2], vec![]),
        ],
        TestCase::EngageHiddenTarget => vec![
            team(vec![Order::Engage(IndividualIndex(2))]),
            side_squad(individuals, &[2], vec![]),
        ],
        TestCase::AutoRefusedNearFriend | TestCase::SuppressIgnoresFriendGuard => {
            let orders = match case {
                TestCase::SuppressIgnoresFriendGuard => {
                    vec![Order::Suppress(WorldVec3::from(NEAR_ENEMY).to_vec2())]
                }
                _ => vec![],
            };
            vec![
                team(orders),
                side_squad(individuals, &[2], vec![]),
                side_squad(individuals, &[3], vec![]),
                side_squad(individuals, &[4], vec![]),
            ]
        }
        TestCase::EngageMovingTarget => vec![
            team(vec![Order::Engage(IndividualIndex(2))]),
            side_squad(
                individuals,
                &[2],
                vec![Order::MoveFastTo(WorldVec2::from(
                    RUNNING_ENEMY_DESTINATION,
                ))],
            ),
        ],
        TestCase::Grw34ReserveAssistant => vec![
            side_squad(individuals, &[0, 1, 2], vec![]),
            side_squad(individuals, &[3], vec![]),
        ],
    }
}

static SUCCESS: AtomicBool = AtomicBool::new(false);

#[cfg(feature = "test")]
#[derive(Debug, Resource, Default)]
struct State {
    start: Option<Instant>,
    success: Option<Instant>,
    failure: Option<String>,
    /// Gunner support weapon updates
    mortar: Vec<(Instant, oc_individual::Weapon)>,
    /// Bombs leaving the mortar (gunner mortar emptied while deployed)
    fires: Vec<Instant>,
    /// Explosions (position at screen when it happens)
    explosions: Vec<(Instant, WorldVec2)>,
    /// Shooters of bullets
    bullet_shooters: Vec<IndividualIndex>,
    /// Death of individuals
    deaths: HashMap<IndividualIndex, Instant>,
    /// Magazines count updates by individual
    magazines: HashMap<IndividualIndex, Vec<(Instant, usize)>>,
    /// Case step (see `tracking`)
    step: u8,
    /// Gunner bombs leaving the mortar and explosions, as tracked by the server
    server: ServerEvents,
}

#[cfg(feature = "test")]
impl State {
    fn next_step(&mut self) {
        self.step += 1;
        tracing::debug!(name = "mortars-step", step = self.step);
    }

    /// Lowest magazines count seen for `i` (`initial` if never updated)
    fn min_magazines(&self, i: IndividualIndex, initial: usize) -> usize {
        self.magazines
            .get(&i)
            .and_then(|counts| counts.iter().map(|(_, c)| *c).min())
            .unwrap_or(initial)
    }
}

#[cfg(feature = "test")]
fn install(app: &mut bevy::app::App, args: &Args) {
    app.insert_resource(args.clone());
    if !args.test {
        return;
    }

    app.init_resource::<State>()
        .add_systems(Startup, setup)
        .add_systems(Update, (tracking, test_tracker).chain())
        .add_observer(on_set_weapons)
        .add_observer(on_set_magazines)
        .add_observer(on_set_status)
        .add_observer(on_spawn_projectile)
        .add_observer(on_fx);
}

#[cfg(feature = "test")]
fn setup(mut state: ResMut<State>) {
    state.start = Some(Instant::now());
}

#[cfg(feature = "test")]
fn on_set_weapons(event: On<SetWeaponsEvent>, mut state: ResMut<State>) {
    oc_utils::true_!(event.0 == I_GUNNER, return);
    let_some!(mortar = event.1.support.clone(), return);
    let was_filled = state.mortar.last().map(|(_, w)| w.filled.is_some());
    if bomb_fired(was_filled, &mortar) {
        tracing::debug!(name = "mortars-fire", count = state.fires.len() + 1);
        state.fires.push(Instant::now());
    }
    state.mortar.push((Instant::now(), mortar));
}

#[cfg(feature = "test")]
fn on_set_magazines(event: On<SetMagazinesEvent>, mut state: ResMut<State>) {
    tracing::debug!(name = "mortars-magazines", i = ?event.0, count = event.1.len());
    state
        .magazines
        .entry(event.0)
        .or_default()
        .push((Instant::now(), event.1.len()));
}

#[cfg(feature = "test")]
fn on_set_status(event: On<SetStatusEvent>, mut state: ResMut<State>) {
    if event.1.is_dead() {
        state.deaths.entry(event.0).or_insert_with(Instant::now);
    }
}

#[cfg(feature = "test")]
fn on_spawn_projectile(projectile: On<InsertProjectileEvent>, mut state: ResMut<State>) {
    if let (Some(shooter), oc_projectile::Projectile::Bullet(_)) =
        (projectile.1.shooter(), &projectile.1)
    {
        state.bullet_shooters.push(shooter);
    }
}

#[cfg(feature = "test")]
fn on_fx(fx: On<FxEvent>, mut state: ResMut<State>) {
    if let oc_physics::fx::Fx::Visual(oc_physics::fx::Visual::Explosion(position, _, _)) = &fx.0 {
        tracing::debug!(name = "mortars-explosion", position = ?position);
        state.explosions.push((Instant::now(), *position));
    }
}

#[cfg(feature = "test")]
fn test_tracker(
    mut commands: Commands,
    game: Res<Game>,
    state: Res<State>,
    w: Res<Wcfg>,
    mut exiting: Local<bool>,
    args: Res<Args>,
) {
    oc_utils::true_!(!*exiting, return);
    let speed = w.0.as_ref().map(|w| w.speed()).unwrap_or(1.0);
    // Large minimal timeout: success is detected as soon as it happens
    let timeout = utils::real(args.case.timeout(), speed, Duration::from_secs(30));
    let timed_out = game.started.elapsed() > timeout;
    let succeeded = state
        .success
        .is_some_and(|success| success.elapsed() > AFTER_SUCCESS_WAIT);
    if timed_out || succeeded || state.failure.is_some() {
        if timed_out && state.success.is_none() {
            tracing::error!(name = "mortars-timeout", state = ?Summary::from(&*state));
        }
        *exiting = true;
        commands.write_message(bevy::app::AppExit::from_code(0));
    }
}

/// Short state description, for failure logs
#[cfg(feature = "test")]
#[allow(dead_code, reason = "used by Debug")]
#[derive(Debug)]
struct Summary {
    step: u8,
    fires: usize,
    explosions: Vec<WorldVec2>,
    bullet_shooters: usize,
    deaths: Vec<IndividualIndex>,
    magazines: Vec<(IndividualIndex, Vec<usize>)>,
}

#[cfg(feature = "test")]
impl From<&State> for Summary {
    fn from(state: &State) -> Self {
        Self {
            step: state.step,
            fires: state.fires.len(),
            explosions: state.explosions.iter().map(|(_, p)| *p).collect(),
            bullet_shooters: state.bullet_shooters.len(),
            deaths: state.deaths.keys().copied().collect(),
            magazines: state
                .magazines
                .iter()
                .map(|(i, c)| (*i, c.iter().map(|(_, c)| *c).collect()))
                .collect(),
        }
    }
}

/// A gunner bomb left the mortar: mortar emptied while deployed. `was_filled` is whether the mortar
/// was filled at its previous update (`None` if no previous update).
#[cfg(feature = "test")]
fn bomb_fired(was_filled: Option<bool>, mortar: &oc_individual::Weapon) -> bool {
    was_filled.unwrap_or(true) && mortar.filled.is_none() && mortar.deployed
}

/// Server (real) instants of the gunner bombs leaving the mortar and of explosions, read from the
/// server tracker
#[cfg(feature = "test")]
#[derive(Debug, Default)]
struct ServerEvents {
    fires: Vec<Instant>,
    explosions: Vec<Instant>,
    /// Whether the gunner mortar was filled at its last read update
    was_filled: Option<bool>,
    /// Count of tracker weapons and explosions entries already read
    weapons_read: usize,
    explosions_read: usize,
}

#[cfg(feature = "test")]
impl ServerEvents {
    /// Read tracker entries added since the previous read
    fn update(&mut self, tracker: &oc_world_server::tracker::Tracker) {
        let tracker = tracker.take();
        for (at, i, weapons) in &tracker.weapons[self.weapons_read..] {
            oc_utils::true_!(*i == I_GUNNER, continue);
            let_some!(mortar = &weapons.support, continue);
            if bomb_fired(self.was_filled, mortar) {
                self.fires.push(*at);
            }
            self.was_filled = Some(mortar.filled.is_some());
        }
        self.weapons_read = tracker.weapons.len();
        self.explosions
            .extend_from_slice(&tracker.explosions_at[self.explosions_read..]);
        self.explosions_read = tracker.explosions_at.len();
    }
}

/// Values needed by cases checks
#[cfg(feature = "test")]
struct Context<'a> {
    w: &'a WorldConfig,
    mod_: &'a oc_mod::Mod,
    world: &'a World,
    case: TestCase,
}

#[cfg(feature = "test")]
impl Context<'_> {
    /// Real duration of `seconds` of game time
    fn game(&self, seconds: f32) -> Duration {
        utils::real(
            Duration::from_secs_f32(seconds),
            self.w.speed(),
            Duration::ZERO,
        )
    }

    fn mortar(&self) -> &oc_mod::weapons::IndexedWeapon {
        self.mod_.weapon_from_name(names(self.case).0).unwrap()
    }

    /// Maximum distance (pixels) between the bomb impact and the aimed point at `distance`
    /// (pixels) of the gunner: worst experience and observer opacity, plus a margin
    fn max_scatter(&self, distance: f32, opacity: f32) -> f32 {
        let radius = oc_world_server::individual::mortar::mortar_scatter_radius(
            self.w,
            self.mortar().inaccuracy(self.w),
            Meters::from_pixels(distance, self.w),
            0.0,
            opacity,
        );
        (radius.0 + 1.0) * self.w.geo_pixels_per_meters()
    }

    /// Current position of `i` (initial `default` if not known by the client)
    fn position(&self, i: IndividualIndex, default: [f32; 3]) -> WorldVec2 {
        self.world
            .individual(i)
            .map(|i| i.position.to_vec2())
            .unwrap_or(WorldVec3::from(default).to_vec2())
    }

    /// Failure if one explosion is farther than the maximum scatter of `target`
    fn explosions_around(&self, state: &State, target: WorldVec2) -> Option<String> {
        let gunner = WorldVec3::from(GUNNER).to_vec2();
        let max = self.max_scatter(gunner.distance(target), self.w.mortar_opacity_cap());
        state.explosions.iter().find_map(|(_, position)| {
            let distance = position.distance(target);
            (distance > max).then(|| {
                format!("explosion {position:?} at {distance}px of {target:?} (max {max}px)")
            })
        })
    }
}

#[cfg(feature = "test")]
#[allow(clippy::too_many_arguments)]
fn tracking(
    mut commands: Commands,
    mut state: ResMut<State>,
    w: Res<Wcfg>,
    g: Res<GameConfig>,
    world: Res<World>,
    args: Res<Args>,
    tracker: Res<crate::run::TrackerRes>,
) {
    let_some!(w = &w.0, return);
    let_some!(g = &g.0, return);
    oc_utils::true_!(state.success.is_none() && state.failure.is_none(), return);
    let ctx = Context {
        w,
        mod_: &g.mod_,
        world: &world,
        case: args.case,
    };
    let elapsed =
        |at: Option<Instant>, seconds: f32| at.is_some_and(|at| at.elapsed() >= ctx.game(seconds));

    let outcome = match args.case {
        TestCase::ReloadFromAssistant => {
            let taken = ASSISTANT_BOMBS - state.min_magazines(I_ASSISTANT, ASSISTANT_BOMBS);
            match state.explosions.len() >= 3 && taken >= 3 {
                true => Outcome::Success,
                false => Outcome::Pending,
            }
        }
        TestCase::NoAssistantNoReload => {
            if state.fires.len() > 1 {
                Outcome::Failure(format!("{} bombs fired", state.fires.len()))
            } else if state.explosions.len() == 1
                && elapsed(state.explosions.first().map(|e| e.0), 10.)
            {
                Outcome::Success
            } else {
                Outcome::Pending
            }
        }
        TestCase::AssistantDiesMidFire => {
            // Kill the assistant as soon as the first bomb leaves the mortar
            if state.step == 0 && !state.fires.is_empty() {
                commands.trigger(ToServerEvent(ToServer::DebugKillIndividual(I_ASSISTANT)));
                state.next_step();
            }
            match state.deaths.get(&I_ASSISTANT).copied() {
                None => Outcome::Pending,
                Some(death) => {
                    let after = state.fires.iter().filter(|f| **f > death).count();
                    let given = state
                        .magazines
                        .get(&I_ASSISTANT)
                        .is_some_and(|c| c.iter().any(|(at, _)| *at > death));
                    let last = state.fires.last().copied().unwrap_or(death).max(death);
                    if after > 1 {
                        Outcome::Failure(format!("{after} bombs fired after assistant death"))
                    } else if given {
                        Outcome::Failure("bomb taken from the dead assistant".to_string())
                    } else if state.deaths.contains_key(&I_GUNNER) {
                        Outcome::Failure("gunner is dead".to_string())
                    } else if elapsed(Some(last), 10.) {
                        Outcome::Success
                    } else {
                        Outcome::Pending
                    }
                }
            }
        }
        TestCase::UnderMinRange => {
            let mortar_used = state
                .mortar
                .iter()
                .any(|(_, m)| m.deployed || m.setup.0 > 0.0);
            if !state.explosions.is_empty() || mortar_used {
                Outcome::Failure("mortar used under its minimum range".to_string())
            } else if state.bullet_shooters.contains(&I_GUNNER) && elapsed(state.start, 15.) {
                Outcome::Success
            } else {
                Outcome::Pending
            }
        }
        TestCase::ImpactDelay => {
            let distance = WorldVec3::from(GUNNER).distance(WorldVec3::from(ENEMY_80M));
            let distance = Meters::from_pixels(distance, w);
            let expected = ctx.game(distance.0 / ctx.mortar().velocity().0);
            // Fires and explosions instants are taken in the server (tracker): client receives
            // them by bursts (one frame can hold several fires and explosions), with a frame lag
            // far above the flight duration at high speed (OC_SPEED).
            // Explosion is scheduled from the end of the aim, which happened up to one individual
            // tick before the fire is applied. Margin is for the scheduler tick and thread wakes.
            let margin = ctx.game(0.25);
            let min = expected.saturating_sub(w.individual_tick().interval() + margin);
            let max = expected + margin;
            state.server.update(&tracker.0);
            let (fires, explosions) = (&state.server.fires, &state.server.explosions);
            let failure = fires.iter().zip(explosions.iter()).find_map(|(fire, explosion)| {
                let measured = explosion.saturating_duration_since(*fire);
                tracing::debug!(name = "mortars-flight", measured = ?measured, expected = ?expected);
                (measured < min || measured > max).then(|| {
                    format!("flight of {measured:?} instead of {expected:?} ({min:?}..{max:?})")
                })
            });
            match failure {
                Some(failure) => Outcome::Failure(failure),
                None if explosions.len() >= 3 => Outcome::Success,
                None => Outcome::Pending,
            }
        }
        TestCase::SuppressOrderOnPosition | TestCase::SuppressIgnoresFriendGuard => {
            let target = match args.case {
                TestCase::SuppressOrderOnPosition => WorldVec2::from(SUPPRESS_POINT),
                _ => WorldVec3::from(NEAR_ENEMY).to_vec2(),
            };
            match ctx.explosions_around(&state, target) {
                Some(failure) => Outcome::Failure(failure),
                None if state.explosions.len() >= 3 => Outcome::Success,
                None => Outcome::Pending,
            }
        }
        TestCase::EngageHiddenTarget => {
            let target = ctx.position(IndividualIndex(2), HIDDEN_ENEMY);
            let gunner = WorldVec3::from(GUNNER).to_vec2();
            // Without observer opacity, bombs would land in this radius
            let clear = ctx.max_scatter(gunner.distance(target), 0.0);
            let scattered = state
                .explosions
                .iter()
                .any(|(_, p)| p.distance(target) > clear);
            match ctx.explosions_around(&state, target) {
                Some(failure) => Outcome::Failure(failure),
                None if state.explosions.len() >= 5 && scattered => Outcome::Success,
                None => Outcome::Pending,
            }
        }
        TestCase::AutoRefusedNearFriend => {
            let target = ctx.position(IndividualIndex(4), FAR_ENEMY);
            match ctx.explosions_around(&state, target) {
                Some(failure) => Outcome::Failure(failure),
                None if state.explosions.len() >= 3 => Outcome::Success,
                None => Outcome::Pending,
            }
        }
        TestCase::MoveUndeploysAndResetsSetup => move_undeploys(&state, &ctx),
        TestCase::EngageMovingTarget => {
            // Each bomb lands near the enemy (position read before each fire, enemy moved during
            // the bomb flight), and bombs follow it
            let target = ctx.position(IndividualIndex(2), RUNNING_ENEMY);
            let start = WorldVec3::from(RUNNING_ENEMY).to_vec2();
            let followed = match (state.explosions.first(), state.explosions.last()) {
                (Some((_, first)), Some((_, last))) => {
                    first.distance(*last) >= 10. * w.geo_pixels_per_meters()
                        && last.distance(target) < last.distance(start)
                }
                _ => false,
            };
            match state.explosions.len() >= 3 && followed {
                true => Outcome::Success,
                false => Outcome::Pending,
            }
        }
        TestCase::Grw34ReserveAssistant => {
            let first = state.min_magazines(I_ASSISTANT, GRW_FIRST_BEARER_BOMBS);
            let reserve = state.min_magazines(I_RESERVE, ASSISTANT_BOMBS);
            match first == 0 && reserve < ASSISTANT_BOMBS && state.explosions.len() >= 4 {
                true => Outcome::Success,
                false => Outcome::Pending,
            }
        }
    };

    match outcome {
        Outcome::Pending => {}
        Outcome::Success => {
            tracing::info!(name = "mortars-success", state = ?Summary::from(&*state));
            state.success = Some(Instant::now());
            SUCCESS.store(true, Ordering::Relaxed);
        }
        Outcome::Failure(failure) => {
            tracing::error!(name = "mortars-failure", failure, state = ?Summary::from(&*state));
            state.failure = Some(failure);
            SUCCESS.store(false, Ordering::Relaxed);
        }
    }
}

/// Client doesn't see the first server events (setup lost when the gunner starts to move), and
/// may receive the next ones by bursts (mostly with high game speed): setup is known to be lost
/// when its progress is seen under the initial one. Bombs must not be fired before the mortar is
/// set up again. Gunner position (on client) can be late of these events.
#[cfg(feature = "test")]
fn move_undeploys(state: &State, ctx: &Context) -> Outcome {
    let deployed = state.mortar.iter().position(|(_, m)| m.deployed);
    let restarted = state
        .mortar
        .iter()
        .take(deployed.unwrap_or(state.mortar.len()))
        .any(|(_, m)| m.setup.0 > 0.0 && m.setup.0 < MOVE_INITIAL_SETUP);
    let Some(deployed) = deployed else {
        return match state.fires.is_empty() {
            true => Outcome::Pending,
            false => Outcome::Failure("bomb fired before the mortar is deployed".to_string()),
        };
    };
    let deployed_at = state.mortar[deployed].0;
    let gunner = ctx.position(I_GUNNER, GUNNER);
    let arrived =
        gunner.distance(WorldVec2::from(MOVE_DESTINATION)) <= 3. * ctx.w.geo_pixels_per_meters();
    if state.fires.iter().any(|f| *f < deployed_at) {
        Outcome::Failure("bomb fired before the mortar is set up again".to_string())
    } else if !restarted {
        Outcome::Failure("mortar deployed without a new setup".to_string())
    } else if arrived && state.fires.iter().any(|f| *f >= deployed_at) {
        Outcome::Success
    } else {
        Outcome::Pending
    }
}
