use oc_geo::tile::WorldTileIndex;
use oc_individual::{BodyGesture, HandsGesture, Individual, IndividualIndex};
use oc_mod::Mod;
use oc_projectile::ProjectileId;
use oc_root::Client;
use oc_utils::index::AtIndex;
use oc_world::World;

use crate::{individual::death::die, physics::Processor, runner::update::Update};

impl<'x, E: Client> Processor<'x, E> {
    pub fn gunshot(&self, projectile: ProjectileId, i: IndividualIndex) -> Vec<Update> {
        let mut updates = vec![];
        #[cfg(feature = "battle_instrument")]
        let Some(projectile_) = self.ctx.state.world().projectile(&projectile).cloned() else {
            return updates;
        };
        #[cfg(not(feature = "battle_instrument"))]
        let Some(_) = self.ctx.state.world().projectile(&projectile) else {
            return updates;
        };
        let world = self.ctx.state.world();
        let individual = world.individual(i);
        tracing::trace!(name="physics-collision-gunshot", projectile=?projectile, individual=?i);

        if !individual.status.is_dead() {
            // Individual can be saved by the cover of its tile
            if fastrand::f32() < save(&world, self.ctx.state._mod(), individual) {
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

/// Chance for individual to be saved from projectile by the nature of its tile. Uses
/// `hiding_save` when individual is hiding and not aiming (an aiming individual exposes
/// himself), `save` otherwise.
fn save(world: &World, mod_: &Mod, individual: &Individual) -> f32 {
    let prone = matches!(
        individual.gesture.body,
        BodyGesture::Prone(_) | BodyGesture::Crawling(_)
    );
    let aiming = matches!(individual.gesture.hands, HandsGesture::Aiming(_));

    let Some(i) = WorldTileIndex::try_from_pixels(individual.position.into(), &world.w) else {
        return 0.0;
    };
    let Some(tile) = world.tile(i) else {
        return 0.0;
    };
    let nature = match world.altered_tiles.at(i) {
        Some(altered) => altered.nature,
        None => tile.nature,
    };
    let nature = mod_.nature(nature);

    if prone && !aiming {
        nature.hiding_save
    } else if prone {
        nature.prone_save
    } else {
        nature.save
    }
}
