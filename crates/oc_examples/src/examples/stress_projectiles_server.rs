#![allow(clippy::unwrap_used)]

use std::{path::PathBuf, time::Duration};

use crate::{
    logging, run,
    snapshot::SnapshotBuilder,
    utils::{Firing, Loaded, direction},
};
use oc_network::ToServer;
use oc_root::{side::Side, static_::StaticSource};
use oc_world_server::{bridge::Event, config::ServerConfig};

pub fn main() -> anyhow::Result<()> {
    logging::setup_logging()?;

    let world = PathBuf::from("maps/world1");
    let mod_ = PathBuf::from("mods/tests1");
    let loaded = Loaded::new(&mod_, &world)?;
    let tiles = loaded.tiles(&loaded.w)?;
    let Loaded {
        mod_: mod__,
        map,
        w,
        ..
    } = loaded;
    let roots = oc_root::files::Roots::in_place(
        &PathBuf::from("mods"),
        &PathBuf::from("examples"),
        &PathBuf::from(".cache"),
    )?;
    roots.ensure_server_dirs()?;
    let static_ = StaticSource::Remote(32000);
    let snapshot = SnapshotBuilder::fight(tiles, vec![], vec![]).build(w.clone(), &mod__)?;
    let config = ServerConfig::builder()
        .world(world.clone())
        .mod_(mod_.clone())
        .roots(roots)
        .static_(static_)
        .snapshot(snapshot.clone())
        .region_width(100)
        .region_height(100)
        .build();
    let to_server_tx = run::start_server(config, &map, vec![], None)?.to_server;

    let firing = Firing::weapon1(&mod__);

    let right = w.world_width_pixels() as f32;
    let bottom = w.world_height_pixels() as f32;

    let mut counter = 0;
    loop {
        if counter < 100_000 {
            for _ in 0..100 {
                let from = [0., 0., 500.];
                let directions = vec![direction(from, [right, bottom, 500.])];
                to_server_tx
                    .send(Event::Message(
                        (),
                        ToServer::ExplodeProjectile(firing.spawn(1, from, directions, Side::A)),
                    ))
                    .unwrap();
                counter += 1;
            }
        }
        std::thread::sleep(Duration::from_millis(100));
    }
}
