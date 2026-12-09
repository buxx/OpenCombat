use oc_geo::tile::WorldTileIndex;
use oc_individual::behavior::Behavior;
use oc_individual::{HandsGesture, Individual, IndividualIndex};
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
            // Hiding (and not aiming) individual can be saved by its cover
            if fastrand::f32() < hiding_save(&world, self.ctx.state._mod(), individual) {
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

/// Chance for individual to be saved from projectile by the nature of its tile. Only applies
/// when individual is hiding and not aiming (an aiming individual exposes himself).
fn hiding_save(world: &World, mod_: &Mod, individual: &Individual) -> f32 {
    if !matches!(individual.behavior, Behavior::Hide(_))
        || matches!(individual.gesture.hands, HandsGesture::Aiming(_))
    {
        return 0.0;
    }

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

    mod_.nature(nature).hiding_save
}
