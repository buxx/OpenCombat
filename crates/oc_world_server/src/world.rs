use crate::runner::update::Update;
use derive_more::Constructor;
use oc_individual::Individual;
use oc_root::{
    battle::{BattlePhase, End},
    side::Side,
};
use oc_utils::polygon::Polygon;
use oc_world::{
    World,
    flag::{Flag, Flags, Ownership},
    morale::Morale,
    resume::SquadResume,
};

/// Against AI, cease-fire is accepted after this part of the battle duration if AI lost enough
const CEASE_FIRE_AI_LOSSES_PROGRESS: f32 = 0.5;
/// Against AI, cease-fire is accepted after previous progress when AI lost this percent of soldiers
const CEASE_FIRE_AI_LOSSES: f32 = 15.;
/// Against AI, cease-fire is always accepted after this part of the battle duration
const CEASE_FIRE_PROGRESS: f32 = 0.65;

/// Who plays the side opposite to the one asking to start the fight
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Opponent {
    /// Computer: always ready to fight
    Ai,
    /// Connected player: must ask to fight too
    Human,
    /// Nobody to wait for (no AI, no connected player)
    Absent,
}

#[derive(Constructor)]
pub struct Processor<'a> {
    world: &'a World,
}

impl Processor<'_> {
    pub fn compute(&self) -> Vec<Update> {
        let mut updates = vec![
            Update::UpdateFlags(self.compute_flags()),
            Update::UpdateMorale(self.compute_morale()),
            Update::UpdateSquadsPositions(SquadResume::from_world(self.world)),
        ];

        updates.extend(self.compute_support());

        let (time, ended) = self.time();
        updates.extend(time);

        if !ended {
            updates.extend(self.morale_end());
        }

        updates
    }

    fn compute_flags(&self) -> Flags {
        let mut flags = self.world.flags.clone();

        for (flag, ownership) in flags.iter_mut() {
            if let Some(new) = self.flag_ownership(flag) {
                *ownership = new;
            }
        }

        flags
    }

    fn flag_ownership(&self, flag: &Flag) -> Option<Ownership> {
        let mut side_a = false;
        let mut side_b = false;

        for individual in self.operational_individuals_in(flag) {
            match individual.side {
                Side::A => side_a = true,
                Side::B => side_b = true,
            }
            if side_a && side_b {
                break;
            }
        }

        match Ownership::from_presence(side_a, side_b) {
            Ownership::Nobody => None,
            ownership => Some(ownership),
        }
    }

    fn operational_individuals_in(&self, flag: &Flag) -> impl Iterator<Item = &Individual> {
        self.world
            .individuals()
            .iter()
            .filter(|individual| Self::is_operational(individual))
            .filter(|individual| flag.contains(individual.position.into()))
    }

    fn is_operational(individual: &Individual) -> bool {
        matches!(individual.status, oc_individual::Status::Operational)
    }

    fn compute_morale(&self) -> Morale {
        Morale {
            a: self.side_morale(Side::A),
            b: self.side_morale(Side::B),
        }
    }

    fn side_morale(&self, side: Side) -> f32 {
        let individuals = self
            .world
            .individuals()
            .iter()
            .filter(|individual| individual.side == side);
        let total = individuals.clone().count();
        let operational = individuals
            .filter(|individual| Self::is_operational(individual))
            .count();

        match total {
            0 => 0.,
            _ => operational as f32 / total as f32 * 100.,
        }
    }

    fn compute_support(&self) -> Vec<Update> {
        if self.world.phase != BattlePhase::Fight {
            return vec![];
        }

        let mut updates = vec![];

        for pending in &self.world.pending_supports {
            if !pending.is_started() {
                tracing::trace!(name="world-start-support", pending=?pending);
                updates.push(Update::StartPendingSupport(pending.clone()));
            }

            let Some(support) = self.world.mod_.support(pending.type_.name()) else {
                tracing::warn!(name="world-support-unknown", pending=?pending);
                updates.push(Update::RemovePendingSupport(pending.clone()));
                continue;
            };

            if !pending.is_ready(support, self.world.w.speed()) {
                tracing::trace!(name="world-support-not-ready", pending=?pending);
                continue;
            }

            tracing::debug!(name="world-support-ready", pending=?pending);
            updates.push(Update::RealizeSupport(pending.clone()));
            updates.push(Update::RemovePendingSupport(pending.clone()));
        }

        updates
    }

    /// Time updates, and whether the battle ended by time.
    fn time(&self) -> (Vec<Update>, bool) {
        let Some(elapsed) = self.world.elapsed() else {
            return (vec![], false);
        };
        let mut updates = vec![Update::UpdateElapsed(elapsed, self.world.duration)];

        if elapsed < self.world.duration {
            return (updates, false);
        }

        let result = self.battle_result();
        updates.push(Update::SetBattlePhase(BattlePhase::End(End::Time(result))));
        updates.push(Update::End);

        (updates, true)
    }

    #[cfg(feature = "debug")]
    pub fn force_end(&self) -> Vec<Update> {
        if matches!(self.world.phase, BattlePhase::End(_)) {
            return vec![];
        }

        let result = self.battle_result();
        vec![
            Update::SetBattlePhase(BattlePhase::End(End::Time(result))),
            Update::End,
        ]
    }

    /// `side` asks to end deployment. Fight starts when its opponent asked it too (or is AI, or
    /// absent). `side` is `None` for unidentified clients (fight starts immediately).
    pub fn fight(&self, side: Option<Side>, opponent: Opponent) -> Vec<Update> {
        if self.world.phase != BattlePhase::Deployment {
            return vec![];
        }

        let Some(side) = side else {
            return vec![Update::SetBattlePhase(BattlePhase::Fight)];
        };

        let accepted = match opponent {
            Opponent::Ai | Opponent::Absent => true,
            Opponent::Human => *self.world.fight.get(side.opposite()),
        };

        if accepted {
            tracing::debug!(name="world-fight", side=?side);
            return vec![Update::SetBattlePhase(BattlePhase::Fight)];
        }

        if *self.world.fight.get(side) {
            return vec![];
        }

        tracing::debug!(name="world-fight-requested", side=?side);
        vec![Update::RequestFight(side)]
    }

    pub fn cease_fire(&self, side: Side, ais: &[Side]) -> Vec<Update> {
        if self.world.phase != BattlePhase::Fight {
            return vec![];
        }

        let opposite = side.opposite();
        let accepted = if ais.contains(&opposite) {
            self.ai_accepts_cease_fire(opposite)
        } else {
            *self.world.cease_fire.get(opposite)
        };

        if !accepted {
            tracing::debug!(name="world-cease-fire-not-accepted", side=?side);
            if ais.contains(&opposite) {
                return vec![Update::RefuseCeaseFire(side)];
            }
            if *self.world.cease_fire.get(side) {
                return vec![];
            }
            return vec![Update::RequestCeaseFire(side)];
        }

        tracing::debug!(name="world-cease-fire", side=?side);
        let result = self.battle_result();
        vec![
            Update::SetBattlePhase(BattlePhase::End(End::CeaseFire(result))),
            Update::End,
        ]
    }

    fn ai_accepts_cease_fire(&self, ai: Side) -> bool {
        let Some(elapsed) = self.world.elapsed() else {
            return false;
        };
        let duration = self.world.duration;
        let losses = 100. - self.side_morale(ai);

        elapsed >= duration.mul_f32(CEASE_FIRE_PROGRESS)
            || (elapsed >= duration.mul_f32(CEASE_FIRE_AI_LOSSES_PROGRESS)
                && losses >= CEASE_FIRE_AI_LOSSES)
    }

    fn battle_result(&self) -> oc_root::battle::Result {
        let morale = self.compute_morale();
        oc_root::battle::Result::from_morale(
            morale.a,
            morale.b,
            self.world.w.morale_end_threshold(),
        )
    }

    fn morale_end(&self) -> Vec<Update> {
        if self.world.phase != BattlePhase::Fight {
            return vec![];
        }

        // A side without any individual (even dead) can't be broken: nothing to measure
        let has_individuals = |side| self.world.individuals().iter().any(|i| i.side == side);
        if !has_individuals(Side::A) || !has_individuals(Side::B) {
            return vec![];
        }

        let Some(broken) = self.broken_side() else {
            return vec![];
        };
        let result = self.battle_result();

        vec![
            Update::SetBattlePhase(BattlePhase::End(End::Morale(broken, result))),
            Update::End,
        ]
    }

    fn broken_side(&self) -> Option<Side> {
        let morale = self.compute_morale();
        let threshold = self.world.w.morale_end_threshold();
        match (morale.a < threshold, morale.b < threshold) {
            (false, false) => None,
            (true, false) => Some(Side::A),
            (false, true) => Some(Side::B),
            (true, true) if morale.a <= morale.b => Some(Side::A),
            (true, true) => Some(Side::B),
        }
    }
}

#[cfg(test)]
mod tests {
    use std::time::{Duration, Instant};

    use ::tests::{individual::TestIndividual, world::TestWorld};
    use oc_root::{WorldConfig, geo::WorldVec3};
    use oc_world::World;

    use super::*;

    const DURATION: Duration = Duration::from_secs(1000);

    /// Fight started since `progress` of its duration, with 10 individuals by side, `dead` of
    /// side B are dead.
    fn world(progress: f32, dead: usize) -> World {
        let w = WorldConfig::new(100, 100);
        let individuals = [Side::A, Side::B]
            .into_iter()
            .flat_map(|side| (0..10).map(move |_| side))
            .map(|side| {
                TestIndividual::builder()
                    .side(side)
                    .position(WorldVec3::new(10., 10., 0.))
                    .build()
                    .make(&w)
            })
            .collect();
        let elapsed = DURATION.mul_f32(progress).div_f32(w.speed());
        let mut world = TestWorld::builder()
            .duration(DURATION)
            .start(Instant::now() - elapsed)
            .individuals(individuals)
            .build()
            .make(&w);
        world
            .individuals
            .iter_mut()
            .filter(|i| i.side == Side::B)
            .take(dead)
            .for_each(|i| i.status = oc_individual::Status::Dead);
        world
    }

    fn ended(updates: &[Update]) -> bool {
        matches!(
            updates,
            [
                Update::SetBattlePhase(BattlePhase::End(End::CeaseFire(_))),
                Update::End
            ]
        )
    }

    #[test]
    fn test_ai_refuses_cease_fire_before_half_duration() {
        // Given: AI (B) lost half of its soldiers, but battle is at 40%
        let world = world(0.4, 5);

        // When
        let updates = Processor::new(&world).cease_fire(Side::A, &[Side::B]);

        // Then
        assert_eq!(updates, vec![Update::RefuseCeaseFire(Side::A)]);
    }

    #[test]
    fn test_ai_refuses_cease_fire_after_half_duration_without_enough_losses() {
        // Given: battle at 60%, AI lost 10% of its soldiers
        let world = world(0.6, 1);

        // When
        let updates = Processor::new(&world).cease_fire(Side::A, &[Side::B]);

        // Then
        assert_eq!(updates, vec![Update::RefuseCeaseFire(Side::A)]);
    }

    #[test]
    fn test_ai_accepts_cease_fire_after_half_duration_with_enough_losses() {
        // Given: battle at 60%, AI lost 20% of its soldiers
        let world = world(0.6, 2);

        // When
        let updates = Processor::new(&world).cease_fire(Side::A, &[Side::B]);

        // Then
        assert!(ended(&updates), "{updates:?}");
    }

    #[test]
    fn test_ai_accepts_cease_fire_after_three_quarters_duration() {
        // Given: battle at 80%, AI didn't lost anyone
        let world = world(0.8, 0);

        // When
        let updates = Processor::new(&world).cease_fire(Side::A, &[Side::B]);

        // Then
        assert!(ended(&updates), "{updates:?}");
    }

    #[test]
    fn test_human_cease_fire_is_recorded_when_opposite_did_not_request() {
        // Given
        let world = world(0.1, 0);

        // When
        let updates = Processor::new(&world).cease_fire(Side::A, &[]);

        // Then
        assert_eq!(updates, vec![Update::RequestCeaseFire(Side::A)]);
    }

    #[test]
    fn test_human_cease_fire_is_not_recorded_twice() {
        // Given
        let mut world = world(0.1, 0);
        world.cease_fire.a = true;

        // When
        let updates = Processor::new(&world).cease_fire(Side::A, &[]);

        // Then
        assert!(updates.is_empty());
    }

    #[test]
    fn test_human_cease_fire_ends_battle_when_opposite_requested() {
        // Given
        let mut world = world(0.1, 0);
        world.cease_fire.b = true;

        // When
        let updates = Processor::new(&world).cease_fire(Side::A, &[]);

        // Then
        assert!(ended(&updates), "{updates:?}");
    }

    #[test]
    fn test_cease_fire_ignored_out_of_fight() {
        // Given
        let mut world = world(0.9, 0);
        world.phase = BattlePhase::Deployment;
        world.cease_fire.b = true;

        // When / Then
        assert!(Processor::new(&world).cease_fire(Side::A, &[]).is_empty());
        assert!(
            Processor::new(&world)
                .cease_fire(Side::A, &[Side::B])
                .is_empty()
        );
    }

    fn deployment() -> World {
        let mut world = world(0., 0);
        world.phase = BattlePhase::Deployment;
        world.start = None;
        world
    }

    const FIGHT: Update = Update::SetBattlePhase(BattlePhase::Fight);

    #[test]
    fn test_fight_immediately_against_ai() {
        let world = deployment();
        let updates = Processor::new(&world).fight(Some(Side::A), Opponent::Ai);
        assert_eq!(updates, vec![FIGHT]);
    }

    #[test]
    fn test_fight_immediately_without_opponent() {
        let world = deployment();
        let updates = Processor::new(&world).fight(Some(Side::A), Opponent::Absent);
        assert_eq!(updates, vec![FIGHT]);
    }

    #[test]
    fn test_fight_immediately_for_unidentified_client() {
        let world = deployment();
        let updates = Processor::new(&world).fight(None, Opponent::Human);
        assert_eq!(updates, vec![FIGHT]);
    }

    #[test]
    fn test_fight_against_human_waits_for_opponent() {
        let world = deployment();
        let updates = Processor::new(&world).fight(Some(Side::A), Opponent::Human);
        assert_eq!(updates, vec![Update::RequestFight(Side::A)]);
    }

    #[test]
    fn test_fight_request_not_repeated() {
        let mut world = deployment();
        world.fight.a = true;
        let updates = Processor::new(&world).fight(Some(Side::A), Opponent::Human);
        assert!(updates.is_empty(), "{updates:?}");
    }

    #[test]
    fn test_fight_starts_when_both_humans_want_it() {
        let mut world = deployment();
        world.fight.a = true;
        let updates = Processor::new(&world).fight(Some(Side::B), Opponent::Human);
        assert_eq!(updates, vec![FIGHT]);
    }

    #[test]
    fn test_fight_starts_when_waiting_opponent_left() {
        let mut world = deployment();
        world.fight.a = true;
        let updates = Processor::new(&world).fight(Some(Side::A), Opponent::Absent);
        assert_eq!(updates, vec![FIGHT]);
    }

    #[test]
    fn test_fight_ignored_out_of_deployment() {
        let mut world = deployment();
        world.phase = BattlePhase::Fight;
        world.fight.b = true;
        assert!(
            Processor::new(&world)
                .fight(Some(Side::A), Opponent::Human)
                .is_empty()
        );
        assert!(
            Processor::new(&world)
                .fight(Some(Side::A), Opponent::Ai)
                .is_empty()
        );
    }
}
