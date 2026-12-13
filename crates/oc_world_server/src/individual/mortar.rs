//! Mortars (support weapons): setup, indirect fire and reload from an assistant
use oc_individual::behavior::MortarTarget;
use oc_root::geo::WorldVec2;

use super::Processor;

impl Processor<'_> {
    /// Current position of a mortar target (an individual target position is read each time)
    pub fn mortar_target_position(&self, target: &MortarTarget) -> WorldVec2 {
        match target {
            MortarTarget::Individual(i) => self.world.individual(*i).position.into(),
            MortarTarget::Position(position) => *position,
        }
    }
}
