use bevy::prelude::*;
use oc_utils::let_some;

use crate::ingame::region::ForgottenRegion;
use crate::states::GameConfig;
use crate::world::InsertWrecks;

/// Server sends all wrecks of a region at once
pub fn on_insert_wrecks(
    insert: On<InsertWrecks>,
    g: Res<GameConfig>,
    mut index: ResMut<super::World>,
) {
    let_some!(g = &g.0, return);
    tracing::trace!(name="world-wrecks-insert", region=?insert.0);
    index.insert_wrecks(&g.w, &g.mod_, insert.0, insert.1.clone());
}

pub fn on_forgotten_region(region: On<ForgottenRegion>, mut index: ResMut<super::World>) {
    tracing::trace!(name = "world-wrecks-forgotten-region", region=?region.0);
    index.remove_wrecks(region.0);
}
