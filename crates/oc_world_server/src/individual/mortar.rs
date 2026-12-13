//! Mortars (support weapons): setup, indirect fire and reload from an assistant
use oc_individual::{Individual, IndividualIndex, behavior::MortarTarget};
use oc_root::{geo::WorldVec2, physics::Meters};

use super::Processor;
use crate::runner;

/// Maximum distance between the gunner and its assistant to reload from the assistant bombs
pub const MORTAR_ASSISTANT_DISTANCE: Meters = Meters(3.0);

type Updates = Vec<runner::update::Update>;

impl Processor<'_> {
    // TODO: when mortar assistant die, another soldier could take is munitions to become new assistant
    /// Squad mates of `gunner` able to assist it: alive and able to act, carrying a magazine
    /// compatible with its support weapon. With their distance (pixels) and magazine position.
    fn mortar_assistants(&self, gunner: &Individual) -> Vec<(IndividualIndex, f32, usize)> {
        let Some(weapon) = gunner.weapons.support.as_ref() else {
            return vec![];
        };
        let weapon = self.world.mod_.weapon(weapon.i);
        let squad = self.world.squad(self.index.individual_squad(self.i));

        squad
            .members
            .iter()
            .filter(|member| **member != self.i)
            .filter_map(|member| {
                let mate = self.world.individual(*member);
                if !mate.can_act() {
                    return None;
                }
                let (position, _) = self.compatible_magazine(mate, weapon)?;
                let distance = mate.position.distance(gunner.position);
                Some((*member, distance, position))
            })
            .collect()
    }

    /// Nearest assistant of `gunner` (see `mortar_assistants`) near enough to give it a bomb,
    /// with the position of the bomb in its magazines
    pub fn mortar_assistant(&self, gunner: &Individual) -> Option<(IndividualIndex, usize)> {
        let max = MORTAR_ASSISTANT_DISTANCE.pixels(&self.world.w);
        self.mortar_assistants(gunner)
            .into_iter()
            .filter(|(_, distance, _)| *distance <= max)
            .min_by(|a, b| a.1.total_cmp(&b.1))
            .map(|(i, _, position)| (i, position))
    }

    /// True if mortar `weapon` is filled or can be filled (from own bombs or an assistant)
    pub fn can_reload_mortar(&self, gunner: &Individual, weapon: &oc_individual::Weapon) -> bool {
        weapon.filled.is_some()
            || self.can_reload(gunner, weapon)
            || self.mortar_assistant(gunner).is_some()
    }

    /// Fill the mortar with a bomb from the assistant (or from own bombs if none)
    pub fn mortar_reloaded(&self, gunner: &Individual) -> Updates {
        let mut weapons = gunner.weapons.clone();
        let Some(weapon) = weapons.support.as_mut() else {
            return vec![];
        };
        if weapon.filled.is_some() {
            return vec![];
        }
        let type_ = self.world.mod_.weapon(weapon.i);
        let Some(ammunition) = type_.ammunitions().first() else {
            return vec![];
        };

        let (owner, mut magazines, position) = match self.mortar_assistant(gunner) {
            Some((assistant, position)) => {
                let assistant_ = self.world.individual(assistant);
                (assistant, assistant_.magazines.clone(), position)
            }
            None => {
                let Some((position, _)) = self.compatible_magazine(gunner, type_) else {
                    return vec![];
                };
                (self.i, gunner.magazines.clone(), position)
            }
        };
        let magazine = magazines.remove(position);
        weapon.filled = Some((magazine, ammunition.index()));
        weapon.filled_count = self.world.mod_.magazine(magazine).capacity();

        vec![
            runner::update::Update::UpdateIndividual(
                self.i,
                oc_individual::Update::SetWeapons(weapons),
            ),
            runner::update::Update::UpdateIndividual(
                owner,
                oc_individual::Update::SetMagazines(magazines),
            ),
        ]
    }

    /// Current position of a mortar target (an individual target position is read each time)
    pub fn mortar_target_position(&self, target: &MortarTarget) -> WorldVec2 {
        match target {
            MortarTarget::Individual(i) => self.world.individual(*i).position.into(),
            MortarTarget::Position(position) => *position,
        }
    }
}

#[cfg(test)]
pub(super) mod tests {
    use oc_individual::{Individual, IndividualIndex, Status, Weapon};
    use oc_mod::{Mod, magazine::MagazineIndex};
    use oc_root::{WorldConfig, geo::WorldVec3, physics::Meters, side::Side};
    use oc_world::World;
    use tests::{
        individual::TestIndividual, squad::TestSquad, weapons::TestWeapons, world::TestWorld,
    };

    use crate::{index::Indexes, individual::Processor, runner::update::Update};

    pub const GUNNER: IndividualIndex = IndividualIndex(0);
    pub const ASSISTANT: IndividualIndex = IndividualIndex(1);

    pub fn mod_() -> Mod {
        tests::world::mod_()
    }

    pub fn bomb(mod_: &Mod) -> MagazineIndex {
        mod_.magazines
            .iter()
            .find(|m| m.name() == "MortarBomb1")
            .unwrap()
            .index()
    }

    pub fn mortar(mod_: &Mod, filled: bool) -> Weapon {
        let builder = match filled {
            true => tests::weapons::TestWeapon::filled(mod_, "Mortar1"),
            false => tests::weapons::TestWeapon::not_filled(mod_, "Mortar1"),
        };
        builder.make()
    }

    /// Position `meters` east of the gunner (at 100, 100 pixels)
    pub fn at(w: &WorldConfig, meters: f32) -> WorldVec3 {
        WorldVec3::new(100. + Meters(meters).pixels(w), 100., 0.)
    }

    /// Squad 0: gunner (with Mortar1) and assistant `assistant_meters` east of it, carrying
    /// `assistant_bombs`. Extra individuals (other squads) can be appended by `extra`.
    pub fn mortar_world(
        w: &WorldConfig,
        filled: bool,
        gunner_bombs: usize,
        assistant_meters: f32,
        assistant_bombs: usize,
        extra: Vec<Individual>,
    ) -> World {
        let mod_ = mod_();
        let gunner = TestIndividual::builder()
            .position(at(w, 0.))
            .weapons(
                TestWeapons::builder()
                    .support(mortar(&mod_, filled))
                    .build()
                    .make(),
            )
            .magazines(vec![bomb(&mod_); gunner_bombs])
            .build()
            .make(w);
        let assistant = TestIndividual::builder()
            .position(at(w, assistant_meters))
            .magazines(vec![bomb(&mod_); assistant_bombs])
            .build()
            .make(w);
        let others: Vec<IndividualIndex> = (2..2 + extra.len())
            .map(|i| IndividualIndex(i as u64))
            .collect();
        let mut squads = vec![
            TestSquad::builder()
                .position(at(w, 0.).to_vec2())
                .members(vec![GUNNER, ASSISTANT])
                .build()
                .make(),
        ];
        for other in &others {
            squads.push(
                TestSquad::builder()
                    .position(at(w, 0.).to_vec2())
                    .members(vec![*other])
                    .build()
                    .make(),
            );
        }
        let individuals = [vec![gunner, assistant], extra].concat();
        TestWorld::builder()
            .individuals(individuals)
            .squads(squads)
            .build()
            .make(w)
    }

    pub fn enemy(w: &WorldConfig, meters: f32) -> Individual {
        TestIndividual::builder()
            .side(Side::B)
            .position(at(w, meters))
            .build()
            .make(w)
    }

    fn can_reload(world: &World, w: &WorldConfig) -> bool {
        let index = Indexes::new(world, w);
        let processor = Processor::new(world, &index, GUNNER);
        let gunner = world.individual(GUNNER);
        processor.can_reload_mortar(gunner, gunner.weapons.support.as_ref().unwrap())
    }

    #[test]
    fn test_mortar_reload_takes_bomb_from_assistant() {
        let w = WorldConfig::new(100, 100);
        let world = mortar_world(&w, false, 0, 2.0, 1, vec![]);
        let index = Indexes::new(&world, &w);
        let processor = Processor::new(&world, &index, GUNNER);
        let mod_ = mod_();

        let updates = processor.mortar_reloaded(world.individual(GUNNER));

        let mut weapons = world.individual(GUNNER).weapons.clone();
        weapons.support = Some(mortar(&mod_, true));
        assert_eq!(
            updates,
            vec![
                Update::UpdateIndividual(GUNNER, oc_individual::Update::SetWeapons(weapons)),
                Update::UpdateIndividual(ASSISTANT, oc_individual::Update::SetMagazines(vec![])),
            ]
        );
    }

    #[test]
    fn test_mortar_no_reload_when_assistant_too_far() {
        let w = WorldConfig::new(100, 100);
        let world = mortar_world(&w, false, 0, 4.0, 1, vec![]);
        assert!(!can_reload(&world, &w));
    }

    #[test]
    fn test_mortar_no_reload_when_assistant_dead() {
        let w = WorldConfig::new(100, 100);
        let mut world = mortar_world(&w, false, 0, 2.0, 1, vec![]);
        world.individual_mut(ASSISTANT).status = Status::Dead;
        assert!(!can_reload(&world, &w));
    }

    #[test]
    fn test_mortar_reload_from_own_bombs_without_assistant() {
        let w = WorldConfig::new(100, 100);
        let world = mortar_world(&w, false, 1, 50.0, 0, vec![]);
        assert!(can_reload(&world, &w));
    }

    #[test]
    fn test_mortar_filled_can_fire_without_assistant() {
        let w = WorldConfig::new(100, 100);
        let world = mortar_world(&w, true, 0, 50.0, 0, vec![]);
        assert!(can_reload(&world, &w));
    }
}
