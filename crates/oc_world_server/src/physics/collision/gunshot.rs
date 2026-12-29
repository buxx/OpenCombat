use line_drawing::Bresenham;
use oc_geo::tile::{TileXy, WorldTileIndex};
use oc_individual::{BodyGesture, HandsGesture, Individual, IndividualIndex};
use oc_mod::{Mod, nature::Nature};
use oc_projectile::ProjectileId;
use oc_root::{Client, WcfgFrom, geo::WorldVec2};
use oc_utils::{d2::Xy, index::AtIndex};
use oc_world::World;

use crate::{individual::death::die, physics::Processor, runner::update::Update};

impl<'x, E: Client> Processor<'x, E> {
    pub fn gunshot(&self, projectile: ProjectileId, i: IndividualIndex) -> Vec<Update> {
        let mut updates = vec![];
        let Some(projectile_) = self.ctx.state.world().projectile(&projectile).cloned() else {
            return updates;
        };
        let world = self.ctx.state.world();
        let individual = world.individual(i);
        tracing::trace!(name="physics-collision-gunshot", projectile=?projectile, individual=?i);

        if !individual.status.is_dead() {
            // Individual can be saved by the cover of tiles near it, on the projectile path
            let origin = projectile_.origin().into();
            if fastrand::f32() < save(&world, self.ctx.state._mod(), individual, origin) {
                tracing::trace!(name="physics-collision-gunshot-saved", projectile=?projectile, individual=?i);
                updates.push(Update::RemoveProjectile(projectile));
                return updates;
            }

            #[cfg(feature = "tracker")]
            {
                self.ctx.tracker.take().push_individual(
                    i,
                    &oc_individual::Update::SetStatus(oc_individual::Status::Dead),
                );
            }
            #[cfg(feature = "battle_instrument")]
            {
                crate::battle_log::kill(
                    &world,
                    i,
                    crate::battle_log::Cause::Gunshot(
                        projectile_.shooter(),
                        projectile_.origin().into(),
                    ),
                );
            }
            updates.extend(die(&world, self.ctx.state._mod(), i));
            updates.push(Update::RemoveProjectile(projectile));
        }

        updates
    }
}

/// Chance for individual to be saved from projectile (or explosion, from its position) by the
/// nature of tiles on the projectile path: its own tile and the `tiles_radius_save` next tiles toward the projectile `origin` (the
/// origin tile excluded). Only the best save is kept. For each tile, uses `hiding_save` when
/// individual is hiding and not aiming (an aiming individual exposes himself), `prone_save`
/// when proning and aiming, `save` otherwise.
pub fn save(world: &World, mod_: &Mod, individual: &Individual, origin: WorldVec2) -> f32 {
    let prone = matches!(
        individual.gesture.body,
        BodyGesture::Prone(_) | BodyGesture::Crawling(_)
    );
    let aiming = matches!(individual.gesture.hands, HandsGesture::Aiming(_));
    let pick = |nature: &Nature| match (prone, aiming) {
        (true, false) => nature.hiding_save,
        (true, true) => nature.prone_save,
        (false, _) => nature.save,
    };

    let w = &world.w;
    let Some(from) = TileXy::try_from_pixels(individual.position.into(), w) else {
        return 0.0;
    };
    // Origin outside the world: walk toward it anyway (tiles outside are just ignored)
    let to = (
        (origin.x / w.geo_pixels_per_tile() as f32).floor() as i64,
        (origin.y / w.geo_pixels_per_tile() as f32).floor() as i64,
    );
    let from = (from.0.0 as i64, from.0.1 as i64);

    path_tiles(from, to, w.tiles_radius_save())
        .filter_map(|xy| nature_at(world, mod_, xy))
        .map(pick)
        .fold(0.0, f32::max)
}

/// Tiles from `from` (included) toward `to` (excluded, unless it is `from`), at most `radius`
/// tiles after `from`.
fn path_tiles(from: (i64, i64), to: (i64, i64), radius: u64) -> impl Iterator<Item = (i64, i64)> {
    let first = std::iter::once(from);
    let next = Bresenham::new(from, to)
        .skip(1)
        .take_while(move |xy| *xy != to)
        .take(radius as usize);
    first.chain(next)
}

/// Nature (altered one if any) of the tile at `xy`, if in the world
fn nature_at<'a>(world: &World, mod_: &'a Mod, (x, y): (i64, i64)) -> Option<&'a Nature> {
    if x < 0 || y < 0 {
        return None;
    }
    let xy = TileXy(Xy(x as u64, y as u64));
    if !xy.in_world(&world.w) {
        return None;
    }
    let i = WorldTileIndex::from_(xy, &world.w);
    let nature = match world.altered_tiles.at(i) {
        Some(altered) => altered.nature,
        None => world.tile(i)?.nature,
    };
    Some(mod_.nature(nature))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_path_tiles_radius() {
        let tiles: Vec<_> = path_tiles((0, 0), (10, 0), 2).collect();
        assert_eq!(tiles, vec![(0, 0), (1, 0), (2, 0)]);
    }

    #[test]
    fn test_path_tiles_excludes_origin_tile() {
        let tiles: Vec<_> = path_tiles((0, 0), (2, 0), 5).collect();
        assert_eq!(tiles, vec![(0, 0), (1, 0)]);
    }

    #[test]
    fn test_path_tiles_same_tile() {
        let tiles: Vec<_> = path_tiles((3, 3), (3, 3), 2).collect();
        assert_eq!(tiles, vec![(3, 3)]);
    }

    #[test]
    fn test_path_tiles_radius_zero() {
        let tiles: Vec<_> = path_tiles((0, 0), (10, 10), 0).collect();
        assert_eq!(tiles, vec![(0, 0)]);
    }

    #[test]
    fn test_path_tiles_diagonal() {
        let tiles: Vec<_> = path_tiles((5, 5), (0, 0), 2).collect();
        assert_eq!(tiles, vec![(5, 5), (4, 4), (3, 3)]);
    }
}
