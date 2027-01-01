#![allow(clippy::unwrap_used)]

use std::{
    path::PathBuf,
    sync::atomic::{AtomicBool, Ordering},
    time::{Duration, Instant},
};

use bevy::prelude::*;

use crate::{
    logging, run,
    snapshot::SnapshotBuilder,
    utils::{self, Firing, Loaded, direction},
};
use clap::{Parser, ValueEnum};
use oc_battle_gui::{
    ingame::{
        FirstIngameEnter,
        camera::GoToPoint,
        individual::ForgotIndividual,
        input::{individual::InsertIndividualEvent, projectile::InsertProjectileEvent},
        projectile::ForgotProjectile,
    },
    states::Game,
};
use oc_individual::{IndividualIndex, order::Order};
use oc_mod::Mod;
use oc_network::ToServer;
use oc_projectile::ProjectileId;
use oc_root::{Wcfg, WorldConfig, geo::WorldVec2, side::Side};

const AFTER_SUCCESS_WAIT: Duration = Duration::from_secs(1);
const MOD: &str = "mods/tests1";
/// Map of 4 regions in a row. Camera is in region 0, so listened regions are 0 and 1: tests happen
/// at the border of regions 1 and 2
const MAP: &str = "maps/regions";
/// Border of listened (left) and not listened (right) regions, in pixels (map tiles are 5 pixels)
const BORDER: f32 = 2. * oc_root::REGION_SIZE as f32 * 5.;

#[derive(Parser, Debug, Clone)]
#[command(version, about, long_about = None)]
struct Args {
    #[arg()]
    case: TestCase,

    #[arg(long, action)]
    test: bool,
}
impl Args {
    fn timeout(&self) -> Duration {
        match self.case {
            TestCase::ProjectileMoveIn => Duration::from_secs(5),
            TestCase::ProjectileMoveOut => Duration::from_secs(5),
            TestCase::IndividualMoveIn => Duration::from_secs(10),
            TestCase::IndividualMoveOut => Duration::from_secs(10),
            TestCase::IndividualAtCross => Duration::from_secs(5),
        }
    }
}

#[derive(Debug, Clone, Copy, ValueEnum)]
enum TestCase {
    ProjectileMoveIn,
    ProjectileMoveOut,
    IndividualMoveIn,
    IndividualMoveOut,
    IndividualAtCross,
}

pub fn main() -> Result<(), anyhow::Error> {
    logging::setup_logging()?;

    let args = Args::parse_from(crate::args());
    let mod_ = PathBuf::from(MOD);
    let map = PathBuf::from(MAP);
    let Loaded {
        mod_: mod__,
        map: map_,
        w,
        ..
    } = Loaded::new(&mod_, &map)?;

    let individuals = individuals(&w, &args);
    let squads = squads(&individuals, &args);
    let projectiles = projectiles(args.case, &mod__);
    let snapshot = SnapshotBuilder::fight(map_, individuals, squads).build(w, &mod__)?;

    let example = run::Example::builder()
        .world(map)
        .mod_(mod_)
        .regions_width(2)
        .regions_height(2)
        .install(Box::new({
            let args = args.clone();
            move |app| install(app, &args, projectiles.clone())
        }))
        .snapshot(snapshot)
        .test_app_exit_code(args.test)
        .mute(args.test);

    example.build().run()?;

    if args.test {
        utils::test_result(&SUCCESS)?;
    }

    Ok(())
}

fn individuals(w: &WorldConfig, args: &Args) -> Vec<oc_individual::Individual> {
    let position = match args.case {
        TestCase::ProjectileMoveIn | TestCase::ProjectileMoveOut => return vec![],
        TestCase::IndividualMoveIn => [BORDER + 125., 248., 0.],
        TestCase::IndividualMoveOut => [BORDER - 40., 248., 0.],
        TestCase::IndividualAtCross => [BORDER, 250., 0.],
    };
    vec![utils::soldier(w, Side::A, position)]
}

fn squads(
    individuals: &[oc_individual::Individual],
    args: &Args,
) -> Vec<oc_individual::squad::Squad> {
    let orders = match args.case {
        TestCase::ProjectileMoveIn | TestCase::ProjectileMoveOut => return vec![],
        TestCase::IndividualMoveIn => vec![Order::MoveTo(WorldVec2::new(BORDER - 50., 250.))],
        TestCase::IndividualMoveOut => vec![Order::MoveTo(WorldVec2::new(BORDER + 150., 250.))],
        TestCase::IndividualAtCross => vec![],
    };
    vec![utils::squad(individuals, &[0], orders)]
}

static SUCCESS: AtomicBool = AtomicBool::new(false);

#[derive(Debug, Resource, Default)]
struct State {
    timeout: Duration,
    success: Option<Instant>,
    individuals: Vec<IndividualIndex>,
    projectiles: Vec<ProjectileId>,
}

fn install(app: &mut bevy::app::App, args: &Args, projectiles: Vec<ToServer>) {
    if args.test {
        app.add_systems(Update, test_tracker);
    }

    app.insert_resource(State {
        timeout: args.timeout(),
        ..default()
    })
    .add_observer(|_: On<FirstIngameEnter>, mut commands: Commands| {
        commands.trigger(GoToPoint(WorldVec2::new(250., 250.)));
    });
    utils::send_on_first_ingame(app, projectiles);

    match args.case {
        TestCase::ProjectileMoveIn => {
            app.add_observer(on_insert_projectile);
        }
        TestCase::ProjectileMoveOut => {
            app.add_observer(on_remove_projectile);
        }
        TestCase::IndividualMoveIn => {
            app.add_observer(on_insert_individual);
        }
        TestCase::IndividualMoveOut => {
            app.add_observer(on_remove_individual);
        }
        TestCase::IndividualAtCross => {}
    }
}

fn test_tracker(mut commands: Commands, game: Res<Game>, state: ResMut<State>, w: Res<Wcfg>) {
    let speed = w.0.as_ref().map(|w| w.speed()).unwrap_or(1.0);
    let timeout = state.timeout.div_f32(speed);
    if game.started.elapsed() > timeout
        || state
            .success
            .map(|success| success.elapsed() > AFTER_SUCCESS_WAIT)
            .unwrap_or_default()
    {
        commands.write_message(bevy::app::AppExit::from_code(0));
    }
}

/// Projectile fired at game start
fn projectiles(case: TestCase, mod_: &Mod) -> Vec<ToServer> {
    let (from, to) = match case {
        TestCase::ProjectileMoveIn => ([BORDER + 250., 248., 8.5], [BORDER - 350., 248., 8.5]),
        TestCase::ProjectileMoveOut => ([BORDER - 50., 248., 8.5], [BORDER + 300., 248., 8.5]),
        TestCase::IndividualMoveIn | TestCase::IndividualMoveOut | TestCase::IndividualAtCross => {
            return vec![];
        }
    };
    let directions = vec![direction(from, to)];
    vec![ToServer::ExplodeProjectile(
        Firing::weapon1(mod_).spawn(1, from, directions, Side::A),
    )]
}

fn on_insert_projectile(event: On<InsertProjectileEvent>, mut state: ResMut<State>) {
    state.projectiles.push(event.0);
    SUCCESS.store(true, Ordering::Relaxed);
}

fn on_remove_projectile(event: On<ForgotProjectile>, mut state: ResMut<State>) {
    state.projectiles.push(event.0);
    SUCCESS.store(true, Ordering::Relaxed);
}

fn on_insert_individual(event: On<InsertIndividualEvent>, mut state: ResMut<State>) {
    state.individuals.push(event.0);
    SUCCESS.store(true, Ordering::Relaxed);
}

fn on_remove_individual(event: On<ForgotIndividual>, mut state: ResMut<State>) {
    state.individuals.push(event.0);
    SUCCESS.store(true, Ordering::Relaxed);
}
