use bevy::prelude::*;
use oc_utils::let_some;

use crate::ingame::input::vehicle::{ForgotVehicleEvent, InsertVehicleEvent, UpdateVehicleEvent};
use crate::ingame::region::ForgottenRegion;
use crate::states::GameConfig;

// TODO: these functions (on_insert, on_forgot, on_forgotten_region) can be refactored accross other things like invididuals, projectiles, etc
pub fn on_insert_vehicle(
    insert: On<InsertVehicleEvent>,
    g: Res<GameConfig>,
    mut index: ResMut<super::World>,
) {
    let_some!(g = &g.0, return);
    tracing::trace!(name="world-vehicle-insert", i=?insert.0);
    index.insert_vehicle(&g.w, &g.mod_, insert.0, insert.1.clone());
}

pub fn on_update_vehicle(
    update: On<UpdateVehicleEvent>,
    g: Res<GameConfig>,
    mut index: ResMut<super::World>,
) {
    let_some!(g = &g.0, return);
    let (i, update) = (update.0, &update.1);
    tracing::trace!(name="world-vehicle-update", i=?i, update=?update);
    let_some!(vehicle = index.vehicle_mut(i), return);
    vehicle.apply(update);

    // Vehicle may have changed of region or covered tiles
    if let oc_vehicle::Update::SetPosition(_) | oc_vehicle::Update::SetChassisOrientation(_) =
        update
    {
        let vehicle = vehicle.clone();
        index.insert_vehicle(&g.w, &g.mod_, i, vehicle);
    }
}

pub fn on_forgot_vehicle(forgot: On<ForgotVehicleEvent>, mut index: ResMut<super::World>) {
    tracing::trace!(name="world-vehicle-forgot", i=?forgot.0);
    index.remove_vehicle(forgot.0);
}

pub fn on_forgotten_region(region: On<ForgottenRegion>, mut index: ResMut<super::World>) {
    tracing::trace!(name = "world-vehicle-forgotten-region", region=?region.0);
    index.remove_vehicles(region.0);
}
