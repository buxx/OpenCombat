use std::{
    sync::{
        Mutex,
        mpsc::{Receiver, TryRecvError, channel},
    },
    time::Instant,
};

use bevy::prelude::*;
use oc_geo::tile::WorldTileIndex;
use oc_mod::Mod;
use oc_root::{WorldConfig, material::MaterialKind};
use oc_utils::let_some;
use oc_world::tile::Tile;

use crate::states::GameConfig;

/// Walls grid (whole world) of known tiles, unknown tiles are not walls
fn walls<'a>(
    w: &WorldConfig,
    mod_: &Mod,
    tiles: impl Iterator<Item = (&'a WorldTileIndex, &'a Tile)>,
) -> Vec<bool> {
    let mut walls = vec![false; (w.world_width() * w.world_height()) as usize];
    for (i, tile) in tiles {
        // FIXME: wrote for individual only for now
        let wall = mod_
            .nature(tile.nature)
            .traversability
            .deny(MaterialKind::Individual);
        if let Some(wall_) = walls.get_mut(i.0 as usize) {
            *wall_ = wall;
        }
    }
    walls
}

/// Rebuild navmesh when tiles changed (see [`super::World::invalidate_navmesh`]). Triangulation
/// runs in background: known navmesh stays used meanwhile.
pub fn rebuild_navmesh(
    mut world: ResMut<super::World>,
    g: Res<GameConfig>,
    mut pending: Local<Option<Mutex<Receiver<polyanya::Mesh>>>>,
) {
    if let Some(rx) = &*pending {
        let received = rx.lock().ok().map(|rx| rx.try_recv());
        match received {
            Some(Ok(navmesh)) => {
                world.navmesh = navmesh;
                *pending = None;
            }
            Some(Err(TryRecvError::Empty)) => return,
            _ => *pending = None,
        }
    }

    if !world.navmesh_outdated {
        return;
    }
    let_some!(g = &g.0, return);
    world.navmesh_outdated = false;

    let started = Instant::now();
    let walls = walls(
        &g.w,
        &g.mod_,
        world.tiles.values().flat_map(|tiles| tiles.iter()),
    );
    tracing::debug!(name="navmesh-walls", elapsed=?started.elapsed());

    let w = g.w.clone();
    let (tx, rx) = channel();
    std::thread::spawn(move || {
        let started = Instant::now();
        let navmesh = oc_world::navmesh::navmesh(&w, &walls);
        tracing::debug!(name="navmesh-rebuilt", elapsed=?started.elapsed());
        let _ = tx.send(navmesh);
    });
    *pending = Some(Mutex::new(rx));
}
