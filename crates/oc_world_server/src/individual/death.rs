use oc_individual::{IndividualIndex, Status, Update as IndividualUpdate, behavior::Intent};
use oc_mod::Mod;
use oc_world::World;

use crate::runner::update::Update;

/// Updates to apply when an individual die (nothing if already dead)
pub fn die(world: &World, mod_: &Mod, i: IndividualIndex) -> Vec<Update> {
    die_(world, mod_, i, !world.w.debug_immortality())
}

/// Updates to apply when an individual die, even when immortality is enabled (debug)
#[cfg(feature = "debug")]
pub fn kill(world: &World, mod_: &Mod, i: IndividualIndex) -> Vec<Update> {
    die_(world, mod_, i, true)
}

fn die_(world: &World, mod_: &Mod, i: IndividualIndex, mortal: bool) -> Vec<Update> {
    let individual = world.individual(i);
    let mut updates = vec![];

    if matches!(individual.status, Status::Dead) {
        return updates;
    }

    if mortal {
        let intent = Intent::Idle(individual.gesture.direction());
        updates.push(Update::UpdateIndividual(
            i,
            IndividualUpdate::SetStatus(Status::Dead),
        ));
        updates.push(Update::UpdateIndividual(
            i,
            IndividualUpdate::SetForces(vec![]),
        ));
        updates.push(Update::UpdateIndividual(
            i,
            IndividualUpdate::SetOrders(vec![]),
        ));
        updates.push(Update::UpdateIndividual(
            i,
            IndividualUpdate::SetIntent(intent),
        ));
    }

    if let Some(sound) = mod_.pick_die_sound() {
        updates.push(Update::PlaySoundWithGeo(
            sound,
            individual.position,
            individual.region(),
            oc_physics::fx::SoundBus::Effects,
        ));
    }

    updates
}
