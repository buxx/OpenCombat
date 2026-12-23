#![allow(clippy::unwrap_used)]

use std::{path::PathBuf, sync::atomic::AtomicBool};
#[cfg(feature = "test")]
use std::{sync::atomic::Ordering, time::Duration};

#[cfg(feature = "test")]
use bevy::prelude::*;
use clap::Parser;
use oc_ai::AiKind;
use oc_individual::{Individual, IndividualIndex, squad::Squad};
use oc_mod::{Mod, illustration::IllustrationIndex};
#[cfg(feature = "test")]
use oc_root::Wcfg;
use oc_root::{WorldConfig, geo::WorldVec2, side::Side};
use oc_utils::d2::Direction;
use oc_vehicle::{Vehicle, VehicleIndex};
use oc_world::tile::Tile;
use oc_world_server::ai::AiConfig;
use tests::{
    individual::TestIndividual,
    squad::TestSquad,
    weapons::{TestWeapon, TestWeapons},
};

use crate::{
    logging, run,
    snapshot::SnapshotBuilder,
    utils::{self, Loaded},
};

const MOD: &str = "mods/std1";
const MAP: &str = "maps/demo2";
const RIFLE: &str = "M1 Garand";
const BAZOOKA: &str = "M1A1 Bazooka";
const ROCKET: &str = "M6A3 rocket";
const TANK_TYPE: &str = "M4 Sherman";
/// Positions (pixels: 5 per meter)
const GUNNER: [f32; 2] = [632.5, 457.5];
const ASSISTANT: [f32; 2] = [622.5, 457.5];
const SPOTTER: [f32; 2] = [1797.5, 1232.5];
const TANK: [f32; 2] = [1607.5, 427.5];
/// Duration (game time) to destroy the tank
#[cfg(feature = "test")]
const HUNT_DURATION: Duration = Duration::from_secs(420);

static SUCCESS: AtomicBool = AtomicBool::new(false);

#[derive(Parser, Debug, Clone)]
#[command(version, about, long_about = None)]
struct Args {
    /// Behavior of side A AI
    #[arg(long, value_enum, default_value = "offensive")]
    a_ai: AiKind,

    #[arg(long, action)]
    test: bool,
}

pub fn main() -> Result<(), anyhow::Error> {
    logging::setup_logging()?;

    let args = Args::parse_from(crate::args());
    utils::ensure_test_feature(args.test);

    let mod_ = PathBuf::from(MOD);
    let map = PathBuf::from(MAP);
    let loaded = Loaded::new(&mod_, &map)?;
    let tiles = loaded.tiles(&loaded.w)?;
    let Loaded {
        mod_: mod__,
        w,
        ..
    } = loaded;

    let individuals = individuals(&w, &mod__, &tiles);
    let squads = squads(&individuals);
    let tank = tank(&w, &mod__, &tiles);
    let snapshot = SnapshotBuilder::fight(tiles, individuals, squads)
        .with_vehicles(vec![tank])
        .build(w, &mod__)?;

    let example = run::Example::builder()
        .world(map)
        .mod_(mod_)
        .snapshot(snapshot)
        .ais(vec![AiConfig {
            side: Side::A,
            kind: args.a_ai,
            placed: vec![],
        }])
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

/// Bazooka gunner and his assistant, spotter, then tank crew
fn individuals(w: &WorldConfig, mod_: &Mod, tiles: &[Tile]) -> Vec<Individual> {
    let ground = |position: [f32; 2]| utils::on_ground(w, tiles, WorldVec2::from(position));
    let rocket = mod_.magazine_from_name(ROCKET).unwrap().index();
    let gunner = TestIndividual::builder()
        .side(Side::A)
        .position(ground(GUNNER))
        .weapons(
            TestWeapons::builder()
                .primary(TestWeapon::filled(mod_, RIFLE).make())
                .anti_tank(TestWeapon::filled(mod_, BAZOOKA).make())
                .build()
                .make(),
        )
        .magazines(vec![rocket; 6])
        .build()
        .make(w);
    let rifleman =
        |position: [f32; 2]| utils::armed_soldier(w, mod_, Side::A, ground(position), RIFLE);
    let crew = &mod_.vehicle_from_name(TANK_TYPE).unwrap().crew;
    let crew = crew.iter().map(|role| {
        TestIndividual::builder()
            .side(Side::B)
            .position(ground(TANK))
            .build()
            .make(w)
            .with_embarked(Some((VehicleIndex(0), *role)))
    });

    [gunner, rifleman(ASSISTANT), rifleman(SPOTTER)]
        .into_iter()
        .chain(crew)
        .collect()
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
    vec![squad(0..2), squad(2..3), squad(3..individuals.len())]
}

fn tank(w: &WorldConfig, mod_: &Mod, tiles: &[Tile]) -> Vehicle {
    Vehicle::new(
        mod_,
        Side::B,
        mod_.vehicle_from_name(TANK_TYPE).unwrap().index(),
        IllustrationIndex(0),
        utils::on_ground(w, tiles, WorldVec2::from(TANK)),
        vec![],
        Direction::WEST,
        Some(Direction::WEST),
    )
}

#[cfg(feature = "test")]
fn install(app: &mut bevy::app::App) {
    let args = Args::parse_from(crate::args());
    if args.test {
        app.add_systems(Update, check);
    }
}

/// Succeed when the tank is destroyed, fail when the gunner is dead or after [`HUNT_DURATION`]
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
    let gunner = world.individual(IndividualIndex(0));
    let destroyed = world.vehicle(VehicleIndex(0)).is_some_and(|v| v.destroyed);
    let dead = gunner.is_some_and(|i| i.status.is_dead());
    let late = game.started.elapsed() > HUNT_DURATION.div_f32(speed);

    let message = match (destroyed, dead, late) {
        (true, _, _) => "✅ Tank destroyed",
        (_, true, _) => "❌ Bazooka gunner is dead",
        (_, _, true) => "❌ Tank not destroyed in time",
        _ => return,
    };
    println!(
        "{message} (gunner: {:?})",
        gunner.map(|i| (i.position, &i.orders))
    );
    SUCCESS.store(destroyed, Ordering::Relaxed);
    *exiting = true;
    commands.write_message(bevy::app::AppExit::from_code(0));
}
