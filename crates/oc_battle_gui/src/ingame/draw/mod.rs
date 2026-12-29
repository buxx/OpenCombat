use oc_individual::squad::SquadIndex;

pub mod individual;
pub mod world;

pub const Z_REGION_BACKGROUND: f32 = 0.0;
pub const Z_INTERIOR: f32 = 0.05;
pub const Z_FLAG: f32 = 0.07;
#[cfg(feature = "debug")]
pub const Z_TERRAIN_TILE: f32 = 0.1;
pub const Z_CRATER: f32 = 0.2;
pub const Z_ALTERED_TILE: f32 = 0.25;
pub const Z_INDIVIDUAL: f32 = 2.0;
pub const Z_WRECK: f32 = 2.59;
pub const Z_VEHICLE: f32 = 2.6;
pub const Z_TRACE: f32 = 2.7;
pub const Z_PROJECTILE: f32 = 3.0;
pub const Z_DECOR: f32 = 3.5;
pub const Z_EXPLOSION: f32 = 3.5;
pub const Z_SPAWN_ZONE: f32 = 4.0;
pub const Z_SELECT_WIRES: f32 = 5.0;
#[cfg(feature = "debug")]
pub const Z_REGION_WIREFRAME: f32 = 1.0;
pub const Z_LOV: f32 = 10.0;
pub const Z_PATH: f32 = 9.0;
pub const Z_INDIV_ORDER: f32 = 9.1;
pub const Z_SQUAD_ORDER: f32 = 9.2;
pub const Z_SQUAD_ORDER_CURSOR: f32 = 9.9;
const SQUAD_ORDER_SQUADS: u64 = 80;
#[cfg(feature = "debug")]
pub const Z_WORLD_CURSOR: f32 = 1.0;
pub const Z_WORLD_MAP_BACKGROUND: f32 = 0.0;
pub const Z_WORLD_MAP_MINIMAP: f32 = 0.1;
pub const Z_WORLD_MAP_SPAWN_ZONE: f32 = 0.5;
pub const Z_WORLD_MAP_SQUAD: f32 = 1.0;
pub const Z_WORLD_MAP_BATTLE_SQUARE: f32 = 2.0;

pub const UI_FILE: &str = "ui/ui.png";

/// Squad order marker z, distinct by squad so markers of different squads at same position don't
/// blink by alternating their draw order
pub fn squad_order_z(squad: SquadIndex) -> f32 {
    Z_SQUAD_ORDER + (squad.0 % SQUAD_ORDER_SQUADS) as f32 * 0.001
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn squad_order_markers_have_distinct_z_under_cursor_marker() {
        let mut zs: Vec<f32> = (0..SQUAD_ORDER_SQUADS)
            .map(|squad| squad_order_z(SquadIndex(squad)))
            .collect();

        for z in &zs {
            assert!(*z >= Z_SQUAD_ORDER && *z < Z_SQUAD_ORDER_CURSOR, "{z}");
        }
        zs.sort_by(f32::total_cmp);
        zs.dedup();
        assert_eq!(zs.len(), SQUAD_ORDER_SQUADS as usize);
    }
}
