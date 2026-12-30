use gungraun::prelude::*;
use oc_geo::tile::{TileXy, WorldTileIndex};
use oc_individual::behavior::MovePath;
use oc_mod::Mod;
use oc_root::{WcfgInto, WorldConfig, geo::WorldVec2};
use oc_utils::d2::Xy;
use oc_world::{World, meta::Meta, route::RouteProfile, snapshot::Snapshot, tile::Tile};
use std::{hint::black_box, path::PathBuf};

const SIZE: u64 = 100;

fn mod_() -> Mod {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../mods/tests1");
    Mod::load(&path, None).unwrap()
}

/// World of ShortGrass, with the nature returned by `nature(x, y)` where it is `Some`
fn world(nature: impl Fn(u64, u64) -> Option<&'static str>) -> World {
    let mod_ = mod_();
    let w = WorldConfig::new(SIZE, SIZE).with_geo_pixels_per_tile(5);
    let tiles = (0..w.tiles_count())
        .map(|i| {
            let TileXy(Xy(x, y)) = WorldTileIndex(i).into_(&w);
            let name = nature(x, y).unwrap_or("ShortGrass");
            let index = mod_.nature_index(name).unwrap();
            let allow = mod_.nature(index).traversability.clone();
            Tile::new(WorldTileIndex(i), index, 0, allow)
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

type Input = (World, WorldVec2, WorldVec2, RouteProfile);

/// Open field, straight across the world
fn open(profile: RouteProfile) -> Input {
    (world(|_, _| None), at(5, 50), at(95, 50), profile)
}

/// Hedges and high grass patches along the move: cover is worth detours
fn bocage(profile: RouteProfile) -> Input {
    let world = world(|x, y| match (x % 20, y % 12) {
        (_, 0) if x % 40 < 30 => Some("Hedge"),
        (0..6, 4..8) => Some("HighGrass"),
        _ => None,
    });
    (world, at(5, 50), at(95, 54), profile)
}

/// Rock blocks (5x5 every 10 tiles), crossed diagonally: navmesh skeleton has many turns
fn blocks(profile: RouteProfile) -> Input {
    let world =
        world(|x, y| (x % 10 < 5 && y % 10 < 5 && (5..95).contains(&x)).then_some("BigRock"));
    (world, at(2, 2), at(97, 97), profile)
}

#[library_benchmark]
#[bench::open_walk(setup = open, args = (RouteProfile::WALK,))]
#[bench::open_crawl(setup = open, args = (RouteProfile::CRAWL,))]
#[bench::bocage_run(setup = bocage, args = (RouteProfile::RUN,))]
#[bench::bocage_crawl(setup = bocage, args = (RouteProfile::CRAWL,))]
#[bench::blocks_walk(setup = blocks, args = (RouteProfile::WALK,))]
#[bench::blocks_crawl(setup = blocks, args = (RouteProfile::CRAWL,))]
fn bench_route((world, from, to, profile): Input) -> (World, Option<MovePath>) {
    let path = world.route(black_box(from), black_box(to), black_box(&profile));
    (world, black_box(path))
}

library_benchmark_group!(name = bench_route_group, benchmarks = [bench_route]);

main!(library_benchmark_groups = bench_route_group);
