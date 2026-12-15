//! AI squad holding a trench: side A squad (played by the AI) stands in the meadow1 trench
//! (tiles x 65..=72, y 3..=10), side B squad (played by the AI) fires on it from the south.
//! Side A members must stay in the trench while their squad didn't lose
//! [`oc_ai::combat::TRENCH_MAX_LOSSES`] of its members.
//!
//! With `--test`: fails as soon as a living side A member leaves the trench (before too many
//! losses), succeeds after [`HOLD_DURATION`] (game time).
#![allow(clippy::unwrap_used)]

use std::{path::PathBuf, sync::atomic::AtomicBool};
#[cfg(feature = "test")]
use std::{sync::atomic::Ordering, time::Duration};

#[cfg(feature = "test")]
use bevy::prelude::*;
use clap::Parser;
use oc_ai::AiKind;
use oc_individual::{Individual, IndividualIndex, squad::Squad};
#[cfg(feature = "test")]
use oc_root::Wcfg;
use oc_root::{WorldConfig, side::Side};
use oc_world_server::ai::AiConfig;
use tests::squad::TestSquad;

use crate::{
    logging, run,
    snapshot::SnapshotBuilder,
    utils::{self, Loaded},
};

const MOD: &str = "mods/std1";
const MAP: &str = "maps/meadow1";
const A_WEAPON: &str = "Mosin Nagant M1924";
const B_WEAPON: &str = "Mg42";
/// Trench tiles of meadow1 where side A members stand (pixels: 5 per tile)
const A_POSITIONS: [[f32; 2]; 6] = [
    [327.5, 22.5],
    [337.5, 22.5],
    [347.5, 22.5],
    [332.5, 27.5],
    [342.5, 27.5],
    [347.5, 37.5],
];
/// Side B members, in the open meadow, ~70m south of the trench
const B_POSITIONS: [[f32; 2]; 4] = [[320., 370.], [330., 370.], [340., 370.], [350., 370.]];
/// Pixels bounds (min x, min y, max x, max y) of the trench (with a small tolerance)
#[cfg(feature = "test")]
const TRENCH_BOUNDS: [f32; 4] = [322., 12., 363., 58.];
/// Duration (game time) side A must hold the trench
#[cfg(feature = "test")]
const HOLD_DURATION: Duration = Duration::from_secs(120);

static SUCCESS: AtomicBool = AtomicBool::new(false);

#[derive(Parser, Debug, Clone)]
#[command(version, about, long_about = None)]
struct Args {
    /// Behavior of side A AI (in the trench)
    #[arg(long, value_enum, default_value = "offensive")]
    a_ai: AiKind,

    /// Behavior of side B AI
    #[arg(long, value_enum, default_value = "offensive")]
    b_ai: AiKind,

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
    // Battle must not end because of side A morale
    let w = w.with_morale_end_threshold(0.);

    let individuals = individuals(&w, &mod__);
    let squads = squads(&individuals);
    let snapshot = SnapshotBuilder::fight(map_, individuals, squads).build(w, &mod__)?;
    let ais = vec![
        AiConfig {
            side: Side::A,
            kind: args.a_ai,
            placed: vec![],
        },
        AiConfig {
            side: Side::B,
            kind: args.b_ai,
            placed: vec![],
        },
    ];

    let example = run::Example::builder()
        .world(map)
        .mod_(mod_)
        .snapshot(snapshot)
        .ais(ais)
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

fn individuals(w: &WorldConfig, mod_: &oc_mod::Mod) -> Vec<Individual> {
    let a = A_POSITIONS
        .iter()
        .map(|[x, y]| utils::armed_soldier(w, mod_, Side::A, [*x, *y, 0.], A_WEAPON));
    let b = B_POSITIONS
        .iter()
        .map(|[x, y]| utils::armed_soldier(w, mod_, Side::B, [*x, *y, 0.], B_WEAPON));
    a.chain(b).collect()
}

fn squads(individuals: &[Individual]) -> Vec<Squad> {
    let squad = |members: std::ops::Range<usize>| {
        let first = &individuals[members.start];
        TestSquad::builder()
            .side(first.side)
            .position(first.position.into())
            .members(members.map(|i| IndividualIndex(i as u64)).collect())
            .orders(vec![])
            .build()
            .make()
    };
    let a = A_POSITIONS.len();
    vec![squad(0..a), squad(a..a + B_POSITIONS.len())]
}

#[cfg(feature = "test")]
fn install(app: &mut bevy::app::App) {
    let args = Args::parse_from(crate::args());
    if args.test {
        app.add_systems(Update, check);
    }
}

/// Fail as soon as a living side A member leaves the trench while its squad holds it, succeed
/// after [`HOLD_DURATION`]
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

    let members: Vec<&Individual> = (0..A_POSITIONS.len())
        .filter_map(|i| world.individual(IndividualIndex(i as u64)))
        .collect();
    let alive: Vec<&&Individual> = members.iter().filter(|i| i.status.is_target()).collect();
    let lost = A_POSITIONS.len() - alive.len();
    let holds = (lost as f32) < A_POSITIONS.len() as f32 * oc_ai::combat::TRENCH_MAX_LOSSES;
    let [x1, y1, x2, y2] = TRENCH_BOUNDS;
    let out = alive.iter().find(|i| {
        let (x, y) = (i.position.x, i.position.y);
        x < x1 || x > x2 || y < y1 || y > y2
    });

    if holds && let Some(out) = out {
        tracing::error!(name = "ai-trench-left", position = ?out.position, orders = ?out.orders, lost);
        println!(
            "❌ Side A member left the trench at {:?} ({lost} lost)",
            out.position
        );
        *exiting = true;
        commands.write_message(bevy::app::AppExit::from_code(0));
        return;
    }

    if game.started.elapsed() > HOLD_DURATION.div_f32(speed) {
        println!("✅ Side A held the trench ({lost} lost)");
        SUCCESS.store(true, Ordering::Relaxed);
        *exiting = true;
        commands.write_message(bevy::app::AppExit::from_code(0));
    }
}
