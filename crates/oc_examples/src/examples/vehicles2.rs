//! Vehicles examples on a real map with real tanks (`std1` mod). Visual examples only: they exist
//! for humans to watch (e.g. fire precision), there is no automated expectation.
#![allow(clippy::unwrap_used)]

use std::path::PathBuf;

use bevy::prelude::{Commands, On};
use clap::{Parser, ValueEnum};
use oc_battle_gui::ingame::{GameConfigReceived, camera::move_::CenterCameraOn};
use oc_individual::{Individual, IndividualIndex, squad::Squad};
use oc_mod::Mod;
use oc_root::{WorldConfig, geo::WorldVec2, side::Side};
use oc_utils::d2::Direction;
use oc_vehicle::{Vehicle, VehicleIndex};
use oc_world::tile::Tile;
use tests::squad::TestSquad;

use crate::{
    logging, run,
    snapshot::SnapshotBuilder,
    utils::{self, Loaded},
};

const MOD: &str = "mods/std1";

// Tank vs tank: two enemy tanks facing each other, without orders: they engage each other by
// themselves. Lets watch the fire precision.
const TVT_TANK1: &str = "M4 Sherman";
const TVT_TANK2: &str = "Panzer IV Ausf. H";
// Near (~156m), on demo2
const TVT_TANK1_POSITION: [f32; 2] = [664., 1075.];
const TVT_TANK2_POSITION: [f32; 2] = [692., 1857.];
// Far (480m), on world1
const TVTF_TANK1_POSITION: [f32; 2] = [250., 4650.];
const TVTF_TANK2_POSITION: [f32; 2] = [250., 2250.];
/// Shells count of each tank (its most penetrating compatible shell)
const TVT_SHELLS: u32 = 20;

#[derive(Parser, Debug, Clone)]
#[command(version, about, long_about = None)]
struct Args {
    #[arg()]
    case: TestCase,
}

#[derive(Debug, Clone, Copy, ValueEnum)]
enum TestCase {
    TankVsTank,
    TankVsTankFar,
}

impl TestCase {
    fn map(&self) -> &'static str {
        match self {
            TestCase::TankVsTank => "maps/demo2",
            TestCase::TankVsTankFar => "maps/world1",
        }
    }
}

struct TankSetup {
    type_: &'static str,
    side: Side,
    position: WorldVec2,
    direction: Direction,
    shells: u32,
}

impl TankSetup {
    fn new(type_: &'static str, side: Side, position: [f32; 2], direction: Direction) -> Self {
        Self {
            type_,
            side,
            position: WorldVec2::new(position[0], position[1]),
            direction,
            shells: 0,
        }
    }

    fn with_shells(mut self, value: u32) -> Self {
        self.shells = value;
        self
    }
}

pub fn main() -> Result<(), anyhow::Error> {
    logging::setup_logging()?;

    let args = Args::parse_from(crate::args());

    let mod_ = PathBuf::from(MOD);
    let map = PathBuf::from(args.case.map());
    let loaded = Loaded::new(&mod_, &map)?;
    let w = &loaded.w;
    let mod__ = &loaded.mod_;
    let tiles = loaded.tiles(w)?;

    let tanks = tanks(&args);
    let individuals = crews(w, &tiles, mod__, &tanks);
    let squads = squads(&individuals);
    let vehicles = vehicles(w, &tiles, mod__, &tanks);
    let center = center(&tanks);
    let snapshot = SnapshotBuilder::fight(loaded.map.clone(), individuals, squads)
        .with_vehicles(vehicles)
        .build(w.clone(), mod__)?;

    run::Example::builder()
        .world(map)
        .mod_(mod_)
        .snapshot(snapshot)
        .install(Box::new(move |app: &mut bevy::app::App| {
            app.add_observer(move |_: On<GameConfigReceived>, mut commands: Commands| {
                commands.trigger(CenterCameraOn(center));
            });
        }))
        .build()
        .run()?;

    Ok(())
}

fn tanks(args: &Args) -> Vec<TankSetup> {
    match args.case {
        // Tank 1 at north facing south, tank 2 at south facing north
        TestCase::TankVsTank => vec![
            TankSetup::new(TVT_TANK1, Side::A, TVT_TANK1_POSITION, Direction::SOUTH)
                .with_shells(TVT_SHELLS),
            TankSetup::new(TVT_TANK2, Side::B, TVT_TANK2_POSITION, Direction::NORTH)
                .with_shells(TVT_SHELLS),
        ],
        // Tank 1 at south facing north, tank 2 at north facing south
        TestCase::TankVsTankFar => vec![
            TankSetup::new(TVT_TANK1, Side::A, TVTF_TANK1_POSITION, Direction::NORTH)
                .with_shells(TVT_SHELLS),
            TankSetup::new(TVT_TANK2, Side::B, TVTF_TANK2_POSITION, Direction::SOUTH)
                .with_shells(TVT_SHELLS),
        ],
    }
}

/// Middle of the tanks, to center the camera on
fn center(tanks: &[TankSetup]) -> WorldVec2 {
    let sum = tanks.iter().fold(WorldVec2::new(0., 0.), |sum, tank| {
        WorldVec2::new(sum.x + tank.position.x, sum.y + tank.position.y)
    });
    let count = tanks.len().max(1) as f32;
    WorldVec2::new(sum.x / count, sum.y / count)
}

/// Full crew (all roles of the vehicle type) of each tank
fn crews(w: &WorldConfig, tiles: &[Tile], mod_: &Mod, tanks: &[TankSetup]) -> Vec<Individual> {
    let mut individuals = vec![];

    for (i, tank) in tanks.iter().enumerate() {
        let position = utils::on_ground(w, tiles, tank.position);
        for role in &mod_.vehicle_from_name(tank.type_).unwrap().crew {
            let individual = utils::soldier(w, tank.side, position)
                .with_embarked(Some((VehicleIndex(i as u64), *role)));
            individuals.push(individual);
        }
    }

    individuals
}

fn squads(individuals: &[Individual]) -> Vec<Squad> {
    let mut squads: Vec<(Option<VehicleIndex>, Vec<IndividualIndex>)> = vec![];

    for (i, individual) in individuals.iter().enumerate() {
        let vehicle = individual.embarked.map(|(vehicle, _)| vehicle);
        match squads.last_mut() {
            Some((vehicle_, members)) if vehicle.is_some() && *vehicle_ == vehicle => {
                members.push(IndividualIndex(i as u64));
            }
            _ => squads.push((vehicle, vec![IndividualIndex(i as u64)])),
        }
    }

    squads
        .into_iter()
        .map(|(_, members)| {
            let leader = &individuals[members[0].0 as usize];
            TestSquad::builder()
                .side(leader.side)
                .position(leader.position.into())
                .members(members)
                .orders(vec![])
                .build()
                .make()
        })
        .collect()
}

fn vehicles(w: &WorldConfig, tiles: &[Tile], mod_: &Mod, tanks: &[TankSetup]) -> Vec<Vehicle> {
    tanks
        .iter()
        .map(|tank| {
            let type_ = mod_.vehicle_from_name(tank.type_).unwrap();
            let shell = type_
                .compatible_shell
                .iter()
                .copied()
                .max_by(|a, b| {
                    let a = mod_.shell(*a).penetration_force;
                    let b = mod_.shell(*b).penetration_force;
                    a.total_cmp(&b)
                })
                .unwrap();
            Vehicle::new(
                tank.side,
                type_.index(),
                oc_mod::illustration::IllustrationIndex(0),
                utils::on_ground(w, tiles, tank.position),
                vec![],
                tank.direction,
                Some(tank.direction),
            )
            .with_shells(vec![(shell, tank.shells)])
        })
        .collect()
}
