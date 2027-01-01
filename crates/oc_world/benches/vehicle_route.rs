use gungraun::prelude::*;
use oc_geo::tile::{TileXy, WorldTileIndex};
use oc_individual::behavior::MovePath;
use oc_mod::Mod;
use oc_root::{WcfgInto, WorldConfig, geo::WorldVec2};
use oc_utils::d2::Xy;
use oc_world::{World, meta::Meta, snapshot::Snapshot, tile::Tile};
use std::{hint::black_box, path::PathBuf};

const SIZE: u64 = 100;
/// Chassis (width, length in pixels) of a tank
const CHASSIS: (f32, f32) = (13.5, 32.5);

fn mod_() -> Mod {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../mods/tests1");
    Mod::load(&path, None).unwrap()
}

/// World of ShortGrass, with BigRock (denies vehicles) where `rock(x, y)`
fn world(rock: impl Fn(u64, u64) -> bool) -> World {
    sized_world(SIZE, rock)
}

/// World of `size` x `size` tiles of ShortGrass, with BigRock (denies vehicles) where `rock(x, y)`
fn sized_world(size: u64, rock: impl Fn(u64, u64) -> bool) -> World {
    let mod_ = mod_();
    let w = WorldConfig::new(size, size).with_geo_pixels_per_tile(5);
    let grass = mod_.nature_index("ShortGrass").unwrap();
    let big_rock = mod_.nature_index("BigRock").unwrap();
    let tiles = (0..w.tiles_count())
        .map(|i| {
            let TileXy(Xy(x, y)) = WorldTileIndex(i).into_(&w);
            let nature = if rock(x, y) { big_rock } else { grass };
            let allow = mod_.nature(nature).traversability.clone();
            Tile::new(WorldTileIndex(i), nature, 0, allow)
        })
        .collect();
    let meta = Meta::new("Bench".to_string(), 0, w.geo_meters_per_z().0, None);
    let snapshot = Snapshot::empty(w).with_tiles(tiles);
    World::from_snapshot(mod_, meta, &Default::default(), snapshot)
}

/// Center (pixels) of tile
fn at(x: u64, y: u64) -> WorldVec2 {
    WorldVec2::new(x as f32 * 5. + 2.5, y as f32 * 5. + 2.5)
}

type Input = (World, WorldVec2, WorldVec2);

fn open() -> Input {
    (world(|_, _| false), at(5, 50), at(95, 60))
}

/// Wall across the world with a gap far from the straight line
fn wall_gap() -> Input {
    let world = world(|x, y| x == 50 && !(8..=16).contains(&y));
    (world, at(10, 85), at(90, 85))
}

/// Rock blocks (5x5 every 12 tiles), crossed diagonally: narrow lanes for the chassis
fn blocks() -> Input {
    let world = world(|x, y| x % 12 < 5 && y % 12 < 5 && (8..92).contains(&x));
    (world, at(2, 2), at(97, 97))
}

/// Closed wall: the move window, then the whole world, are searched before giving up
fn unreachable() -> Input {
    (world(|x, _| x == 50), at(10, 50), at(90, 50))
}

/// Target in a closed yard (rocks ring): unreachable, detected around the target
fn pocket() -> Input {
    let world = world(|x, y| {
        let ring = |v: u64| v == 70 || v == 90;
        (ring(x) && (70..=90).contains(&y)) || (ring(y) && (70..=90).contains(&x))
    });
    (world, at(10, 10), at(80, 80))
}

/// Target in a closed yard of a big world (like huge maps): the move window doesn't cover the
/// whole world
fn pocket_big() -> Input {
    let world = sized_world(400, |x, y| {
        let ring = |v: u64| v == 270 || v == 290;
        (ring(x) && (270..=290).contains(&y)) || (ring(y) && (270..=290).contains(&x))
    });
    (world, at(100, 100), at(280, 280))
}

#[library_benchmark]
#[bench::open(setup = open)]
#[bench::wall_gap(setup = wall_gap)]
#[bench::blocks(setup = blocks)]
#[bench::unreachable(setup = unreachable)]
#[bench::pocket(setup = pocket)]
#[bench::pocket_big(setup = pocket_big)]
fn bench_vehicle_route((world, from, to): Input) -> (World, Option<MovePath>) {
    let path = world.vehicle_route(black_box(from), black_box(to), black_box(CHASSIS));
    (world, black_box(path))
}

library_benchmark_group!(
    name = bench_vehicle_route_group,
    benchmarks = [bench_vehicle_route]
);

main!(library_benchmark_groups = bench_vehicle_route_group);
