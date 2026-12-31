use bevy::prelude::*;
use oc_root::geo::WorldVec2;
use oc_utils::let_some;
use std::time::Instant;

use crate::{
    entity::individual::{IndividualIndex, Side},
    ingame::individual,
    world::{UpdateVisibilities, VisibilitiesUpdated},
};

#[derive(Debug, Clone, Default)]
pub struct Visibilities {
    pub individuals: Vec<oc_individual::IndividualIndex>,
    /// `individuals` sorted and deduplicated, for [`Visibilities::individual_visible`] lookups
    sorted_individuals: Vec<oc_individual::IndividualIndex>,
    /// Visible opposite vehicles
    pub vehicles: Vec<oc_vehicle::VehicleIndex>,
    #[cfg(feature = "debug")]
    pub all: Vec<(
        oc_individual::IndividualIndex,
        oc_individual::IndividualIndex,
        oc_world::visibility::Visibility,
    )>,
}

impl Visibilities {
    pub fn from_visibilities(
        visibilities: &[(
            oc_individual::IndividualIndex,
            oc_individual::IndividualIndex,
            oc_world::visibility::Visibility,
        )],
        vehicles: &[(
            oc_individual::IndividualIndex,
            oc_vehicle::VehicleIndex,
            oc_world::visibility::Visibility,
        )],
    ) -> Self {
        let individuals = visibilities
            .iter()
            .filter_map(|(_, i2, v)| v.visible.then_some(*i2))
            .collect::<Vec<_>>();
        let mut sorted_individuals = individuals.clone();
        sorted_individuals.sort_unstable();
        sorted_individuals.dedup();
        let vehicles = vehicles
            .iter()
            .filter_map(|(_, i2, v)| v.visible.then_some(*i2))
            .collect::<Vec<_>>();

        #[cfg(not(feature = "debug"))]
        return Self {
            individuals,
            sorted_individuals,
            vehicles,
        };

        #[cfg(feature = "debug")]
        return Self {
            individuals,
            sorted_individuals,
            vehicles,
            all: visibilities.to_vec(),
        };
    }

    pub fn individual_visible(&self, i: oc_individual::IndividualIndex) -> bool {
        self.sorted_individuals.binary_search(&i).is_ok()
    }
}

pub fn on_update_visibilities(
    event: On<UpdateVisibilities>,
    mut commands: Commands,
    mut world: ResMut<crate::world::World>,
) {
    world.visibilities = Visibilities::from_visibilities(&event.0, &event.1);
    update_traces(&mut world);
    commands.trigger(VisibilitiesUpdated);
}

/// Seen (and targetable) opposite individuals lose their trace, lost ones become traces
fn update_traces(world: &mut crate::world::World) {
    let seen: Vec<(oc_individual::IndividualIndex, WorldVec2)> = world
        .visibilities
        .individuals
        .iter()
        .filter_map(|i| match world.individual(*i) {
            Some(individual) => individual
                .status
                .is_target()
                .then(|| (*i, individual.position.into())),
            // Individual is not known here (not listened region): keep its last seen position
            None => world
                .traces
                .seen_position(*i)
                .map(|position| (*i, position)),
        })
        .collect();

    // Traces of individuals known as not targetable anymore (like dead ones) are useless
    let mut traces = std::mem::take(&mut world.traces);
    traces.refresh(
        seen,
        |i| {
            world
                .individual(i)
                .map(|individual| individual.status.is_target())
        },
        Instant::now(),
    );
    world.traces = traces;
}

pub fn on_visibilities_updated(
    _: On<VisibilitiesUpdated>,
    mut query: Query<(&IndividualIndex, &mut Visibility, &Side)>,
    world: Res<crate::world::World>,
    network: Res<crate::network::state::State>,
    config: Res<crate::config::Config>,
) {
    let_some!(identity = &network.identity, return);

    for (i, mut visibility, side) in query.iter_mut() {
        // Change visibility only on other side individuals
        if side.0 != identity.side {
            let_some!(individual = world.individual(i.0), continue);
            let all = config.see_all_enemies;
            *visibility = individual::visibility(identity, i.0, individual, &world, all);
        }
    }
}
