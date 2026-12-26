use oc_root::{
    DEFAULT_INTERIOR_FLOOR_HEIGHT, DEFAULT_INTERIOR_FLOORS, geo::WorldVec2, physics::Meters,
};
use oc_utils::polygon::Polygon;

#[cfg_attr(feature = "bevy", derive(bevy::prelude::Component))]
#[derive(Clone, Debug)]
pub struct Interior {
    pub id: u32,
    pub start: WorldVec2,
    pub points: Vec<WorldVec2>,
    pub penetration_protect: f32,
    pub destruction_resistance: f32,
    pub destruction_alter_natures: Option<Vec<String>>,
    pub floors: u8,
    pub floor_height: Meters,
}

impl Interior {
    /// Interior with one floor (see [`Interior::with_floors`])
    pub fn new(
        id: u32,
        start: WorldVec2,
        points: Vec<WorldVec2>,
        penetration_protect: f32,
        destruction_resistance: f32,
        destruction_alter_natures: Option<Vec<String>>,
    ) -> Self {
        Self {
            id,
            start,
            points,
            penetration_protect,
            destruction_resistance,
            destruction_alter_natures,
            floors: DEFAULT_INTERIOR_FLOORS,
            floor_height: DEFAULT_INTERIOR_FLOOR_HEIGHT,
        }
    }

    pub fn with_floors(mut self, floors: u8, floor_height: Meters) -> Self {
        self.floors = floors;
        self.floor_height = floor_height;
        self
    }

    pub fn penetrated(&self, position: WorldVec2, penetration_force: f32) -> bool {
        self.contains(position) && self.penetration_protect < penetration_force
    }

    /// Height of the last floor (where occupants are) above the ground
    pub fn floor_z(&self) -> Meters {
        Meters(self.floors.saturating_sub(1) as f32 * self.floor_height.0)
    }
}

pub fn in_interior(interiors: &[Interior], position: WorldVec2) -> bool {
    interiors.iter().any(|interior| interior.contains(position))
}

impl Polygon for Interior {
    fn points(&self) -> &[WorldVec2] {
        &self.points
    }
}
