//! Placement of squad members around their squad position
use std::collections::HashSet;

use glam::Vec2;
use oc_geo::tile::{TileXy, WorldTileIndex};
use oc_individual::squad::SquadFormation;
use oc_mod::Mod;
use oc_root::{WcfgFrom, WorldConfig, geo::WorldVec2, material::MaterialKind, y::V};
use oc_utils::{
    d2::{Angle, Xy},
    index::AtIndex,
    polygon::Polygon,
};
use oc_world::{spawn::SpawnZone, tile::Tile};

use super::place::PlacementPolicy;

/// With `PlacementPolicy::Squad`, members are placed on the best opacity tile near their
/// formation place. Formation is a line along `angle` (0.0 for horizontal), leader at
/// `position`. With `PlacementPolicy::Vehicle`, members are embarked at `position`.
#[allow(clippy::too_many_arguments)]
pub fn members_positions(
    w: &WorldConfig,
    mod_: &Mod,
    tiles: &[Tile],
    spawns: &[SpawnZone],
    position: WorldVec2,
    angle: Angle,
    count: usize,
    policy: &PlacementPolicy,
) -> Vec<WorldVec2> {
    if matches!(policy, PlacementPolicy::Vehicle { .. }) {
        return vec![position; count];
    }

    let reference = Vec2::new(position.x, position.y);
    let places = SquadFormation::Line.positions(w, V::Server, reference, angle, count);
    let mut taken: HashSet<WorldTileIndex> = HashSet::new();

    places
        .into_iter()
        .map(|slot| {
            let slot = WorldVec2::new(slot.x, slot.y);
            best_tile_position(w, mod_, tiles, spawns, slot, position, &mut taken)
        })
        .collect()
}

// Warning: AI generated
/// Take the free tile with the best opacity within `formation_tiles_radius_placement`
/// tiles of `slot`, and mark it as taken. Returns the tile center.
fn best_tile_position(
    w: &WorldConfig,
    mod_: &Mod,
    tiles: &[Tile],
    spawns: &[SpawnZone],
    place: WorldVec2,
    fallback: WorldVec2,
    taken: &mut HashSet<WorldTileIndex>,
) -> WorldVec2 {
    let radius = w.formation_tiles_radius_placement() as i64;
    let TileXy(Xy(cx, cy)) = TileXy::from_(place, w);
    let mut best: Option<(f32, WorldTileIndex, TileXy)> = None;

    for y in (cy as i64 - radius)..=(cy as i64 + radius) {
        for x in (cx as i64 - radius)..=(cx as i64 + radius) {
            if x < 0 || y < 0 || x >= w.world_width() as i64 || y >= w.world_height() as i64 {
                continue;
            }
            let xy = TileXy(Xy(x as u64, y as u64));
            let index = WorldTileIndex::from_(xy, w);
            let tile = tiles.at(index);
            if taken.contains(&index) || tile.allow.deny(MaterialKind::Individual) {
                continue;
            }
            // Members must stay in owned spawn zones
            let [px, py] = xy.point(w);
            let half = w.geo_pixels_per_tile() as f32 / 2.;
            let center = WorldVec2::new(px + half, py + half);
            if !spawns.iter().any(|s| s.contains(center)) {
                continue;
            }

            let opacity = mod_.nature(tile.nature).opacity;
            if best.is_none_or(|(best_opacity, _, _)| opacity > best_opacity) {
                best = Some((opacity, index, xy));
            }
        }
    }

    // No free walkable tile around in spawn zones: stay on squad position
    let Some((_, index, xy)) = best else {
        return fallback;
    };
    taken.insert(index);
    let [x, y] = xy.point(w);
    let half = w.geo_pixels_per_tile() as f32 / 2.;
    WorldVec2::new(x + half, y + half)
}
