use oc_individual::{Individual, IndividualIndex, Xp};
use oc_physics::fx::SoundBus;
use oc_root::WorldConfig;

use oc_utils::let_some;

use super::{Processor, situation::Situation};
use crate::runner::update::Update;

/// Melee skill of individual: experience improves it, fatigue degrades it
pub fn skill(w: &WorldConfig, individual: &Individual) -> f32 {
    let xp = 1.0 + (individual.xp.f32() - Xp::AVERAGE.f32()) * w.melee_xp_factor();
    let fatigue = 1.0 - individual.fatigue.0 * w.melee_fatigue_factor();
    (xp * fatigue).max(0.0)
}

/// Chance (0.0..=1.0) that `attacker` kills `defender` during one individual tick:
/// `melee_kill_chance` for equal skills, up to twice it for a much better attacker
pub fn kill_chance(w: &WorldConfig, attacker: &Individual, defender: &Individual) -> f32 {
    let (a, d) = (skill(w, attacker), skill(w, defender));
    if a + d <= 0.0 {
        return 0.0;
    }
    (w.melee_kill_chance() * 2.0 * a / (a + d)).clamp(0.0, 1.0)
}

impl Processor<'_> {
    /// Opponent of a hand to hand combat: nearest visible enemy within `melee_distance`
    fn melee_opponent(&self, situation: &Situation) -> Option<IndividualIndex> {
        let distance = self.world.w.melee_distance();
        // FIXME BS NOW: perf issue with lot of individuals ? Use tiles indexs ?
        situation
            .visibles
            .iter()
            .filter(|v| v.distance <= distance)
            .filter(|v| {
                let enemy = self.world.individual(v.individual);
                enemy.status.is_target() && enemy.embarked.is_none()
            })
            .min_by(|a, b| a.distance.0.total_cmp(&b.distance.0))
            .map(|v| v.individual)
    }

    /// Hand to hand combat updates (shout, hit sound, opponent death) if an enemy is near enough
    pub fn melee(&self, individual: &Individual, situation: &Situation) -> Vec<Update> {
        let_some!(opponent = self.melee_opponent(situation), return vec![]);
        let w = &self.world.w;
        let mod_ = &self.world.mod_;
        let defender = self.world.individual(opponent);
        let chance = kill_chance(w, individual, defender);
        let mut updates = vec![];
        let sound = |sound| {
            Update::PlaySoundWithGeo(
                sound,
                individual.position,
                individual.region,
                SoundBus::Effects,
            )
        };

        // Fighters shout from time to time (not at each tick: it would be a cacophony)
        if fastrand::f32() < 0.5
            && let Some(shout) = mod_.pick_melee_shout_sound()
        {
            updates.push(sound(shout));
        }

        let roll = fastrand::f32();
        tracing::trace!(name="individual-melee", i=?self.i, opponent=?opponent, chance=?chance, roll=?roll);
        if roll >= chance {
            return updates;
        }

        if let Some(hit) = mod_.pick_melee_hit_sound() {
            updates.push(sound(hit));
        }

        #[cfg(feature = "battle_instrument")]
        crate::battle_log::kill(
            self.world,
            opponent,
            crate::battle_log::Cause::Melee(self.i),
        );

        updates.extend(super::death::die(self.world, mod_, opponent));
        updates
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use oc_root::{behavior::Fatigue, geo::WorldVec3, side::Side};

    fn w() -> WorldConfig {
        WorldConfig::new(10, 10)
    }

    fn fresh() -> Individual {
        Individual::fresh(&w(), Side::A, WorldVec3::new(1., 1., 0.))
    }

    #[test]
    fn experience_and_fatigue_change_skill() {
        let w = w();
        let average = |xp: f32, fatigue: f32| {
            let mut individual = fresh();
            individual.xp = Xp(xp);
            individual.fatigue = Fatigue(fatigue);
            skill(&w, &individual)
        };

        assert!(average(Xp::MAX.0, 0.0) > average(Xp::AVERAGE.0, 0.0));
        assert!(average(0.0, 0.0) < average(Xp::AVERAGE.0, 0.0));
        assert!(average(Xp::AVERAGE.0, 1.0) < average(Xp::AVERAGE.0, 0.0));
    }

    #[test]
    fn kill_chance_favors_best_fighter() {
        let w = w();
        let mut veteran = fresh();
        veteran.xp = Xp::MAX;
        let mut tired = fresh();
        tired.xp = Xp(0.0);
        tired.fatigue = Fatigue(1.0);
        let equal = fresh();

        assert!((kill_chance(&w, &equal, &equal) - w.melee_kill_chance()).abs() < 1e-5);
        assert!(kill_chance(&w, &veteran, &tired) > kill_chance(&w, &equal, &equal));
        assert!(kill_chance(&w, &tired, &veteran) < kill_chance(&w, &equal, &equal));
    }
}
