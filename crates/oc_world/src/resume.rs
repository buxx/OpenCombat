use oc_individual::squad::{Squad, SquadIndex};
use oc_individual::{IndividualIndex, Status};
use oc_root::{
    battle::BattlePhase,
    geo::WorldVec2,
    side::{BySide, Side},
};

use crate::{World, spawn::SpawnZoneName, support::SupportType};

#[oc_derive::archivable(serde, no_compare)]
#[derive(Debug, Clone)]
pub struct WorldResume {
    pub squads: Vec<(SquadIndex, Squad)>,
    #[serde(flatten)]
    pub spawns: BySide<Vec<SpawnZoneName>>,
    pub phase: BattlePhase,
    pub support: Vec<(SupportType, u8)>,
}

/// Squad leader position and operational members, sent to all clients, even those not listening its region (minimap display)
#[oc_derive::archivable]
#[derive(Debug, Clone, PartialEq)]
pub struct SquadResume {
    pub squad: SquadIndex,
    /// Leader position
    pub position: WorldVec2,
    /// Operational members
    pub operational: Vec<IndividualIndex>,
}

impl SquadResume {
    /// Positions of squads having at least one operational member
    pub fn from_world(world: &World) -> Vec<Self> {
        world
            .squads()
            .iter()
            .enumerate()
            .filter_map(|(i, squad)| {
                let operational: Vec<IndividualIndex> = squad
                    .members
                    .iter()
                    .copied()
                    // FIXME BS NOW: stunned, etc should be considered (eg. for minimap)
                    .filter(|i| matches!(world.individual(*i).status, Status::Operational))
                    .collect();
                (!operational.is_empty()).then(|| Self {
                    squad: SquadIndex::from(i),
                    position: world.individual(squad.leader()).position.into(),
                    operational,
                })
            })
            .collect()
    }
}

/// Battle end summary of one side
#[oc_derive::archivable(serde, no_compare)]
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct EndResume {
    /// Individuals engaged in the battle
    pub engaged: u32,
    /// Engaged individuals dead in the battle
    pub dead: u32,
}

impl EndResume {
    pub fn from_world(world: &World, side: Side) -> Self {
        let individuals = || world.individuals.iter().filter(|i| i.side == side);
        let engaged = individuals().count() as u32;
        let dead = individuals()
            .filter(|i| matches!(i.status, Status::Dead))
            .count() as u32;

        Self { engaged, dead }
    }
}
