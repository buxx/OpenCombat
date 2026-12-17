use oc_individual::{Individual, IndividualIndex, order::Order};
use oc_root::{geo::WorldVec2, physics::Meters};

use super::{Processor, Updates};
use crate::runner;

/// Maximum distance between the gunner and its assistant to reload from the assistant bombs
pub const MORTAR_ASSISTANT_DISTANCE: Meters = Meters(3.0);
/// Distance behind the gunner where its assistant takes place
pub const MORTAR_ASSISTANT_BEHIND: Meters = Meters(2.0);
/// Assistant moving to a target nearer than this of its place keeps its order
pub const MORTAR_ASSISTANT_PLACE_TOLERANCE: Meters = Meters(1.0);

impl Processor<'_> {
    /// Assistant of `gunner` (see `mortar_assistant_candidate`) if near enough to give it a
    /// bomb, with the position of the bomb in its magazines
    pub fn mortar_assistant(&self, gunner: &Individual) -> Option<(IndividualIndex, usize)> {
        let max = MORTAR_ASSISTANT_DISTANCE.pixels(&self.world.w);
        let weapon = self.world.mod_.weapon(gunner.weapons.support.as_ref()?.i);
        let (assistant, distance) = self.mortar_assistant_candidate(self.i, gunner)?;
        if distance > max {
            return None;
        }
        let (position, _) = self
            .world
            .individual(assistant)
            .compatible_magazine(weapon)?;
        Some((assistant, position))
    }

    /// True if mortar `weapon` is filled or can be filled (from own bombs or an assistant)
    pub fn can_reload_mortar(&self, gunner: &Individual, weapon: &oc_individual::Weapon) -> bool {
        weapon.filled.is_some()
            || self.can_reload(gunner, weapon)
            || self.mortar_assistant(gunner).is_some()
    }

    // FIXME BS NOW: refactor / split into functions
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

    /// Assistant of `gunner` among its squad mates (see [`Individual::mortar_assistant`]),
    /// whatever its distance
    pub fn mortar_assistant_candidate(
        &self,
        gunner_i: IndividualIndex,
        gunner: &Individual,
    ) -> Option<(IndividualIndex, f32)> {
        let squad = self.world.squad(self.index.individual_squad(gunner_i));
        let mates = squad
            .members
            .iter()
            .map(|i| (*i, self.world.individual(*i)));
        gunner.mortar_assistant(&self.world.mod_, gunner_i, mates)
    }

    /// Place of the assistant: behind the gunner, opposite to its fire direction
    pub fn mortar_assistant_place(&self, gunner: &Individual) -> WorldVec2 {
        let direction = gunner.gesture.direction();
        let behind = MORTAR_ASSISTANT_BEHIND.pixels(&self.world.w);
        WorldVec2::new(
            gunner.position.x - direction.x * behind,
            gunner.position.y - direction.y * behind,
        )
    }

    // FIXME BS NOW: refactor / split into functions
    /// Orders of squad members assisting a gunner serving its mortar: join it (crawling if
    /// `threatened`) then defend in its fire direction. Overrides formation orders.
    pub fn mortar_assistants_distribution(
        &self,
        members: &[IndividualIndex],
        threatened: impl Fn(IndividualIndex) -> bool,
    ) -> Vec<(IndividualIndex, Vec<Order>)> {
        let max = MORTAR_ASSISTANT_DISTANCE.pixels(&self.world.w);
        let tolerance = MORTAR_ASSISTANT_PLACE_TOLERANCE.pixels(&self.world.w);
        members
            .iter()
            .filter_map(|gunner_i| {
                let gunner = self.world.individual(*gunner_i);
                if !gunner.can_act() || !gunner.serves_mortar() {
                    return None;
                }
                let (assistant, distance) = self.mortar_assistant_candidate(*gunner_i, gunner)?;
                let place = self.mortar_assistant_place(gunner);
                // Already moving near enough of its place: keep the order (no new path each
                // time the gunner direction slightly changes)
                let assistant_ = self.world.individual(assistant);
                if distance > max
                    && let Some(Order::MoveTo(target) | Order::SneakTo(target)) =
                        assistant_.orders.first()
                    && target.distance(place) <= tolerance
                {
                    return Some((assistant, assistant_.orders.clone()));
                }
                let order = match (distance <= max, threatened(assistant)) {
                    (true, _) => Order::Defend(gunner.gesture.direction()),
                    (false, true) => Order::SneakTo(place),
                    (false, false) => Order::MoveTo(place),
                };
                Some((assistant, vec![order]))
            })
            .collect()
    }
}
