//! Manual examples around terrain natures (cover, hiding, visibility...).
#![allow(clippy::unwrap_used)]

use std::path::PathBuf;

use crate::{
    logging, run,
    snapshot::SnapshotBuilder,
    utils::{self, Loaded},
};
use clap::{Parser, ValueEnum};
use oc_individual::{Individual, IndividualIndex, order::Order, squad::Squad};
use oc_mod::Mod;
use oc_root::{WorldConfig, geo::WorldVec2, side::Side};
use oc_utils::d2::Direction;
use tests::{
    individual::TestIndividual,
    squad::TestSquad,
    weapons::{TestWeapon, TestWeapons},
};

const MOD: &str = "mods/std1";
const MAP: &str = "maps/meadow1";
const WEAPON: &str = "Mosin Nagant M1924";

/// MiddleStoneWall tiles are at x=24..35, y=91..92 of meadow1 (pixels x=120..180,
/// y=455..465). Side A squad hides just south of the wall, facing north. Its leader is the first
/// position, target of the side B suppress order.
const A_POSITIONS: [[f32; 3]; 1] = [[150., 475., 0.]];
/// 50 meters (250 pixels at 5 pixels per meter) north of side A, on the other side of the wall.
const B_DISTANCE_METERS: f32 = 50.;
/// Side B squad (first position is its leader) in a line facing the wall
const B_X_OFFSETS: [f32; 4] = [0., -10., 10., -20.];
/// Side B spare magazines by individual (enough to keep shooting all along the test)
const B_SPARE_MAGAZINES: usize = 100;

#[derive(Parser, Debug, Clone)]
#[command(version, about, long_about = None)]
struct Args {
    #[arg()]
    case: TestCase,
}

#[derive(Debug, Clone, Copy, ValueEnum)]
enum TestCase {
    /// Side A squad (no ammunition) hides behind a MiddleStoneWall, opponent squad 50m away
    MiddleStoneWallCover,
}

pub fn main() -> Result<(), Box<dyn std::error::Error>> {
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

    let individuals = individuals(&w, &mod__, &args);
    let squads = squads(&individuals, &args);
    let snapshot = SnapshotBuilder::fight(map_, individuals, squads).build(w, &mod__)?;

    run::Example::builder()
        .world(map)
        .mod_(mod_)
        .snapshot(snapshot)
        .build()
        .run()?;

    Ok(())
}

fn individuals(w: &WorldConfig, mod_: &Mod, args: &Args) -> Vec<Individual> {
    match args.case {
        TestCase::MiddleStoneWallCover => {
            let distance = B_DISTANCE_METERS * w.geo_pixels_per_meters();
            let b_y = A_POSITIONS[0][1] - distance;
            let magazine = mod_
                .weapons
                .iter()
                .find(|w| w.name() == WEAPON)
                .unwrap()
                .magazines()
                .first()
                .unwrap()
                .index();
            A_POSITIONS
                .into_iter()
                .map(|position| {
                    TestIndividual::builder()
                        .side(Side::A)
                        .position(position.into())
                        .weapons(
                            TestWeapons::builder()
                                .primary(TestWeapon::not_filled(mod_, WEAPON).make())
                                .build()
                                .make(),
                        )
                        .build()
                        .make(w)
                })
                .chain(B_X_OFFSETS.into_iter().map(|offset| {
                    TestIndividual::builder()
                        .side(Side::B)
                        .position([A_POSITIONS[0][0] + offset, b_y, 0.].into())
                        .weapons(utils::armed(mod_, WEAPON))
                        .magazines(vec![magazine; B_SPARE_MAGAZINES])
                        .build()
                        .make(w)
                }))
                .collect()
        }
    }
}

fn squads(individuals: &[Individual], args: &Args) -> Vec<Squad> {
    match args.case {
        TestCase::MiddleStoneWallCover => vec![
            TestSquad::builder()
                .side(Side::A)
                .position(individuals[0].position.into())
                .members((0..A_POSITIONS.len() as u64).map(IndividualIndex).collect())
                .orders(vec![Order::Hide(Direction::NORTH)])
                .build()
                .make(),
            TestSquad::builder()
                .side(Side::B)
                .position(individuals[A_POSITIONS.len()].position.into())
                .members(
                    (A_POSITIONS.len() as u64..individuals.len() as u64)
                        .map(IndividualIndex)
                        .collect(),
                )
                .orders(vec![Order::Suppress(WorldVec2::new(
                    A_POSITIONS[0][0],
                    A_POSITIONS[0][1],
                ))])
                .build()
                .make(),
        ],
    }
}
