//! Hand to hand combat: two unarmed soldiers of opposite sides stand nearer than
//! `melee_distance` (see `WorldConfig`). With `--test`: succeeds when one of them is killed.
#![allow(clippy::unwrap_used)]

use std::{path::PathBuf, sync::atomic::AtomicBool};
#[cfg(feature = "test")]
use std::{sync::atomic::Ordering, time::Duration};

#[cfg(feature = "test")]
use bevy::prelude::*;
use clap::Parser;
use oc_individual::{Individual, IndividualIndex, squad::Squad};
#[cfg(feature = "test")]
use oc_root::Wcfg;
use oc_root::side::Side;
use tests::squad::TestSquad;

use crate::{
    logging, run,
    snapshot::SnapshotBuilder,
    utils::{self, Loaded},
};

const MOD: &str = "mods/std1";
const MAP: &str = "maps/meadow1";
/// Duration (game time) after which no death is a failure
#[cfg(feature = "test")]
const TIMEOUT: Duration = Duration::from_secs(60);

static SUCCESS: AtomicBool = AtomicBool::new(false);

#[derive(Parser, Debug, Clone)]
#[command(version, about, long_about = None)]
struct Args {
    #[arg(long, action)]
    test: bool,
}

pub fn main() -> Result<(), anyhow::Error> {
    logging::setup_logging()?;

    let args = Args::parse_from(crate::args());
    utils::ensure_test_feature(args.test);

    let mod_ = PathBuf::from(MOD);
    let map = PathBuf::from(MAP);
    let Loaded {
        mod_: mod__,
        map: map_,
        w,
        ..
    } = Loaded::new(&mod_, &map)?;
    // A side losing its only soldier must not end the battle before the check
    let w = w.with_morale_end_threshold(0.);
    let distance = w.melee_distance().pixels(&w) * 0.8;

    let individuals = vec![
        utils::soldier(&w, Side::A, [250., 250., 0.]),
        utils::soldier(&w, Side::B, [250., 250. + distance, 0.]),
    ];
    let squads = squads(&individuals);
    let snapshot = SnapshotBuilder::fight(map_, individuals, squads).build(w, &mod__)?;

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

fn squads(individuals: &[Individual]) -> Vec<Squad> {
    individuals
        .iter()
        .enumerate()
        .map(|(i, individual)| {
            TestSquad::builder()
                .side(individual.side)
                .position(individual.position.into())
                .members(vec![IndividualIndex(i as u64)])
                .orders(vec![])
                .build()
                .make()
        })
        .collect()
}

#[cfg(feature = "test")]
fn install(app: &mut bevy::app::App) {
    let args = Args::parse_from(crate::args());
    if args.test {
        app.add_systems(Update, check);
    }
}

/// Succeed when one of the fighters is dead, fail after [`TIMEOUT`]
#[cfg(feature = "test")]
fn check(
    mut commands: Commands,
    game: Res<oc_battle_gui::states::Game>,
    world: Res<oc_battle_gui::world::World>,
    w: Res<Wcfg>,
    mut exiting: Local<bool>,
) {
    oc_utils::true_!(!*exiting, return);
    let speed = w.0.as_ref().map(|w| w.speed()).unwrap_or(1.0);

    let dead = (0..2)
        .filter_map(|i| world.individual(IndividualIndex(i)))
        .any(|i| i.status.is_dead());
    if dead {
        println!("✅ A fighter was killed in hand to hand combat");
        SUCCESS.store(true, Ordering::Relaxed);
    }
    if dead || game.started.elapsed() > TIMEOUT.div_f32(speed).max(Duration::from_secs(10)) {
        *exiting = true;
        commands.write_message(bevy::app::AppExit::from_code(0));
    }
}
