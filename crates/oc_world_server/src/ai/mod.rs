// WARNING: ai modue is generated and modified by AI
// To see ai behavior, us ai-fight example:
//     OC_SPEED=100 cargo run -p oc_examples --features debug --bin oc_example -- ai-fight --a-ai offensive --b-ai defensive --map demo2 --see-all-enemies --auto-fight
use oc_ai::{
    AiKind, Command, Commander, Perception,
    perception::{Candidate, EnemyView},
};
use oc_geo::tile::{TileXy, WorldTileIndex};
use oc_individual::{IndividualIndex, squad::SquadIndex};
use oc_root::{
    battle::BattlePhase, geo::WorldVec2, material::MaterialKind, side::Side, uuids::SquadUuid,
};
use oc_world::World;
use std::{collections::HashMap, sync::Arc};

use crate::{
    index::Indexes,
    runner::{
        input::{request_support, set_leader_position},
        update::Update,
    },
};

mod covers;
mod deployment;
mod stalk;

use covers::CoversCache;
use stalk::StalksCache;

/// AI ticks during which a squad stays under fire after a member was shot at (near projectile) or lost
const UNDER_FIRE_TICKS: u64 = 8;
/// AI ticks during which an enemy not seen anymore is remembered (at its last seen position)
const ENEMY_MEMORY_TICKS: u64 = 30;
/// Fight ticks between two battle logs of squads state (see `crate::battle_log`)
#[cfg(feature = "battle_instrument")]
const BATTLE_LOG_TICKS: u64 = 10;

/// AI playing one side
#[derive(Debug, Clone)]
pub struct AiConfig {
    pub side: Side,
    pub kind: AiKind,
    /// Squads placed by scenario: AI must not move them
    pub placed: Vec<SquadUuid>,
}

/// AI playing one side: perceives the world, decides commands and converts them into updates
pub struct Ai {
    side: Side,
    commander: Box<dyn Commander>,
    placed: Vec<SquadUuid>,
    /// Computed once, at first deployment tick (squads and map don't change during deployment)
    deployment: Option<DeploymentKnowledge>,
    /// Interior wall positions (cover candidates during fight), computed at first fight tick
    walls: Option<Arc<Vec<WorldVec2>>>,
    covers: Arc<CoversCache>,
    /// Ways of anti-tank squads, created at first fight tick
    stalks: Option<Arc<StalksCache>>,
    /// Fight ticks counter
    fight_ticks: u64,
    /// For each squad: active members count at last fight tick and last tick it was shot at
    fire: HashMap<SquadIndex, (u8, Option<u64>)>,
    /// Enemies seen during fight: last seen position and tick
    seen: HashMap<IndividualIndex, (WorldVec2, u64)>,
}

/// What AI needs to deploy its squads
struct DeploymentKnowledge {
    /// Squads placed by scenario
    placed: Vec<SquadIndex>,
    /// Positions where squads can be placed
    candidates: Vec<Candidate>,
}

impl Ai {
    pub fn new(side: Side, commander: Box<dyn Commander>) -> Self {
        Self {
            side,
            commander,
            placed: vec![],
            deployment: None,
            walls: None,
            covers: Arc::new(covers::cache()),
            stalks: None,
            fight_ticks: 0,
            fire: HashMap::new(),
            seen: HashMap::new(),
        }
    }

    pub fn from_config(config: AiConfig) -> Self {
        let mut ai = Self::new(config.side, config.kind.commander());
        ai.placed = config.placed;
        ai
    }

    pub fn side(&self) -> Side {
        self.side
    }

    /// What AI side knows about `world` (with deployment knowledge during deployment phase, cover
    /// positions during fight phase)
    pub fn perceive<'w>(&mut self, world: &'w World, indexes: &'w Indexes) -> Perception<'w> {
        let perception = Perception::from_world(world, self.side);
        match world.phase {
            BattlePhase::Deployment => self.deployment_perceive(world, perception),
            BattlePhase::Fight => self.fight_perceive(world, indexes, perception),
            _ => perception,
        }
    }

    /// Add squads under fire, enemies seen recently, cover positions of squads in contact, under
    /// fire or near a known enemy, and ways of anti-tank squads to known tanks to perception
    fn fight_perceive<'w>(
        &mut self,
        world: &'w World,
        indexes: &'w Indexes,
        perception: Perception<'w>,
    ) -> Perception<'w> {
        let tick = self.fight_ticks;
        self.fight_ticks += 1;
        #[cfg(feature = "battle_instrument")]
        crate::battle_log::members(world, self.side);
        #[cfg(feature = "battle_instrument")]
        if tick.is_multiple_of(BATTLE_LOG_TICKS) {
            crate::battle_log::squads(world, self.side);
            if self.side == Side::A {
                crate::battle_log::summary(world, "periodic");
            }
        }
        let under_fire = self.under_fire(world, &perception, tick);
        let remembered = self.remember(world, &perception, tick);
        let perception = perception
            .with_under_fire(&under_fire)
            .with_remembered(remembered);
        let walls = self
            .walls
            .get_or_insert_with(|| Arc::new(deployment::wall_positions(world)))
            .clone();
        let covers = covers::lazy(
            world,
            indexes,
            &perception,
            walls,
            self.covers.clone(),
            tick,
        );
        let stalks = self
            .stalks
            .get_or_insert_with(|| Arc::new(stalk::cache(&world.w)))
            .clone();
        let stalks = stalk::lazy(world, indexes, &perception, stalks);
        perception.with_lazy_covers(covers).with_stalks(stalks)
    }

    /// Squads which had a member shot at (suppressed) or lost during last [`UNDER_FIRE_TICKS`]
    fn under_fire(&mut self, world: &World, perception: &Perception, tick: u64) -> Vec<SquadIndex> {
        perception
            .squads
            .iter()
            .filter(|squad| {
                let (actives, last) = self
                    .fire
                    .entry(squad.index)
                    .or_insert((squad.actives, None));
                if squad.actives < *actives || suppressed(world, squad.index) {
                    *last = Some(tick);
                }
                *actives = squad.actives;
                last.is_some_and(|last| tick - last < UNDER_FIRE_TICKS)
            })
            .map(|squad| squad.index)
            .collect()
    }

    /// Remember currently seen enemies, and return enemies not seen anymore but seen during last
    /// [`ENEMY_MEMORY_TICKS`] (and still operational), at their last seen position
    fn remember(&mut self, world: &World, perception: &Perception, tick: u64) -> Vec<EnemyView> {
        for enemy in &perception.enemies {
            self.seen.insert(enemy.index, (enemy.position, tick));
        }
        self.seen.retain(|i, (_, last)| {
            tick - *last < ENEMY_MEMORY_TICKS && world.individual(*i).status.is_target()
        });

        self.seen
            .iter()
            .filter(|(_, (_, last))| *last < tick)
            .map(|(index, (position, _))| EnemyView {
                index: *index,
                position: *position,
                seen_by: vec![],
                vehicle: world.individual(*index).embarked.map(|(i, _)| i),
            })
            .collect()
    }

    /// Add deployment knowledge (computed at first call) to perception
    fn deployment_perceive<'w>(
        &mut self,
        world: &World,
        perception: Perception<'w>,
    ) -> Perception<'w> {
        let (side, placed) = (self.side, &self.placed);
        let deployment = self.deployment.get_or_insert_with(|| DeploymentKnowledge {
            placed: deployment::placed_squads(world, side, placed),
            candidates: deployment::candidates(world, side),
        });
        perception
            .with_placed(&deployment.placed)
            .with_candidates(deployment.candidates.clone())
    }

    /// Commands decided by the AI commander
    pub fn decide(&mut self, perception: &Perception) -> Vec<Command> {
        self.commander.tick(perception)
    }

    /// World updates of given commands
    pub fn updates(&self, world: &World, indexes: &Indexes, commands: Vec<Command>) -> Vec<Update> {
        commands
            .into_iter()
            .flat_map(|command| self.command_updates(world, indexes, command))
            .collect()
    }

    /// World updates of one command. Commands not allowed for this AI (foreign squad, leader
    /// position out of deployment phase) produce no update.
    fn command_updates(&self, world: &World, indexes: &Indexes, command: Command) -> Vec<Update> {
        tracing::debug!(name="ai-command", side=?self.side, command=?command);

        match command {
            Command::SetOrders(squad, orders) if self.owns(world, squad) => {
                vec![Update::UpdateSquad(
                    squad,
                    oc_individual::squad::Update::SetOrders(orders),
                )]
            }
            Command::SetLeaderPosition(squad, position, angle)
                if self.owns(world, squad) && matches!(world.phase, BattlePhase::Deployment) =>
            {
                set_leader_position(world, indexes, squad, position, angle)
            }
            Command::RequestSupport(type_, position) => {
                request_support(world, self.side, type_, position)
            }
            Command::SetOrders(..) | Command::SetLeaderPosition(..) => vec![],
        }
    }

    /// True if `squad` is of AI side (warn if not)
    fn owns(&self, world: &World, squad: SquadIndex) -> bool {
        let own = world.squads().get(squad.0 as usize).map(|s| s.side) == Some(self.side);
        if !own {
            tracing::warn!(name="ai-command-foreign-squad", side=?self.side, squad=?squad);
        }
        own
    }
}

/// True if an operational member of squad is suppressed (projectiles flew near it)
fn suppressed(world: &World, squad: SquadIndex) -> bool {
    world.squad(squad).members.iter().any(|member| {
        let individual = world.individual(*member);
        individual.status.is_target() && individual.suppress.0 > 0.0
    })
}

/// True if individuals can stand on tile at `position`
fn is_walkable(world: &World, position: WorldVec2) -> bool {
    WorldTileIndex::try_from_pixels(position, &world.w)
        .and_then(|i| world.tile(i))
        .is_some_and(|tile| !tile.allow.deny(MaterialKind::Individual))
}

/// Center of the tile at `position` (None if outside the map)
fn tile_center(world: &World, position: WorldVec2) -> Option<WorldVec2> {
    let w = &world.w;
    TileXy::try_from_pixels(position, w).map(|tile| tile.center(w))
}

#[cfg(test)]
mod tests {
    use oc_root::geo::WorldVec3;

    use super::*;

    #[test]
    fn test_covers_not_computed_when_unused() {
        // Given: side A individual sees a near side B individual (squads in contact)
        let w = oc_root::WorldConfig::new(100, 100);
        let individuals = [(Side::A, 50.), (Side::B, 80.)]
            .map(|(side, x)| {
                ::tests::individual::TestIndividual::builder()
                    .side(side)
                    .position(WorldVec3::new(x, 50., 0.))
                    .build()
                    .make(&w)
            })
            .to_vec();
        let mut world = ::tests::world::TestWorld::builder()
            .individuals(individuals)
            .build()
            .make(&w);
        world.visibilities = oc_world::visibility::Visibilities::empty(2);
        world.visibilities.values_mut()[0][1].visible = true;
        let indexes = Indexes::new(&world, &w);
        let mut ai = Ai::new(Side::A, oc_ai::AiKind::Defensive.commander());
        let before = covers::computations();

        // When: perception made, but covers not asked
        let perception = ai.perceive(&world, &indexes);

        // Then
        assert!(perception.in_contact(SquadIndex(0)));
        assert_eq!(covers::computations(), before);

        // When / Then: computed once when asked
        let _ = perception.covers_of(SquadIndex(0)).count();
        let _ = perception.covers_of(SquadIndex(0)).count();
        assert_eq!(covers::computations(), before + 1);
    }
}
