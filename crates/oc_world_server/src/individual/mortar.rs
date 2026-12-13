//! Mortars (support weapons): setup, indirect fire and reload from an assistant
use std::time::{Duration, Instant};

use oc_individual::{
    BodyGesture, Gesture, HandsGesture, Individual, IndividualIndex,
    behavior::{Intent, MortarTarget},
    order::Order,
};
use oc_mod::{PickSound, armament::ShotModeIndex};
use oc_root::{WcfgInto, geo::WorldVec2, inaccuracy::Inaccuracy, physics::Meters, utils::Progress};
use oc_utils::d2::Direction;

use super::{Processor, gesture::progress_};
use crate::{
    runner::{self, update::ExplosionOrigin},
    visibility::visibility,
};

/// Maximum distance between the gunner and its assistant to reload from the assistant bombs
pub const MORTAR_ASSISTANT_DISTANCE: Meters = Meters(3.0);
/// Distance behind the gunner where its assistant takes place
pub const MORTAR_ASSISTANT_BEHIND: Meters = Meters(2.0);
/// Assistant moving to a target nearer than this of its place keeps its order
pub const MORTAR_ASSISTANT_PLACE_TOLERANCE: Meters = Meters(1.0);
/// Scatter radius added by 1.0 of opacity between the observer (squad leader) and the target
pub const MORTAR_SCATTER_OPACITY_METERS: Meters = Meters(10.0);
/// Duration of the incoming whistle sound (see `scripts/generate_mortar_sounds.py`)
pub const MORTAR_INCOMING_SECONDS: f32 = 1.2;
/// Observer opacity above this value doesn't increase scatter anymore
pub const MORTAR_OPACITY_CAP: f32 = 2.0;

/// Radius around the target where a mortar bomb lands: weapon inaccuracy at `distance`, divided
/// by 1 (no experience) up to 10 (max experience), plus the observer `opacity` on the target.
pub fn mortar_scatter_radius(
    inaccuracy: Inaccuracy,
    distance: Meters,
    xp: f32,
    opacity: f32,
) -> Meters {
    let divisor = 1.0 + 9.0 * xp.clamp(0.0, 1.0);
    let opacity = opacity.clamp(0.0, MORTAR_OPACITY_CAP);
    Meters(inaccuracy.0 * distance.0 / divisor + MORTAR_SCATTER_OPACITY_METERS.0 * opacity)
}

type Updates = Vec<runner::update::Update>;

impl Processor<'_> {
    // TODO: when mortar assistant die, another soldier could take is munitions to become new assistant
    /// Squad mates of `gunner` able to assist it: alive and able to act, carrying a magazine
    /// compatible with its support weapon. With their distance (pixels) and magazine position.
    fn mortar_assistants(
        &self,
        gunner_i: IndividualIndex,
        gunner: &Individual,
    ) -> Vec<(IndividualIndex, f32, usize)> {
        let Some(weapon) = gunner.weapons.support.as_ref() else {
            return vec![];
        };
        let weapon = self.world.mod_.weapon(weapon.i);
        let squad = self.world.squad(self.index.individual_squad(gunner_i));

        squad
            .members
            .iter()
            .filter(|member| **member != gunner_i)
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
        self.mortar_assistants(self.i, gunner)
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

impl Processor<'_> {
    // FIXME BS NOW: refactor for more readability
    /// Serve the mortar on `target`: set it up (when not deployed), then aim, fire and reload
    pub fn mortar_gesture(
        &self,
        individual: &Individual,
        target: &MortarTarget,
    ) -> (Gesture, Updates) {
        let w = &self.world.w;
        let tick = w.individual_tick();
        let position = self.mortar_target_position(target);
        let direction =
            Direction::from_points2d(individual.position.to_vec2().into(), position.into());
        let body = BodyGesture::Prone(direction);
        let gesture = |hands| Gesture::body(body.clone()).with_hands(hands);

        let Some(weapon) = individual.weapons.support.as_ref() else {
            return (gesture(HandsGesture::Idle), vec![]);
        };
        let type_ = self.world.mod_.weapon(weapon.i);

        if !weapon.deployed {
            let Some(setup) = type_.setup(w) else {
                return (
                    gesture(HandsGesture::Idle),
                    self.set_setup(individual, true, Progress::ZERO),
                );
            };
            let (progress, _) = progress_(tick, weapon.setup, setup);
            return match progress.is_done() {
                true => {
                    let hands = match weapon.filled {
                        Some(_) => HandsGesture::Aiming(Progress::ZERO),
                        None => HandsGesture::Reloading(Progress::ZERO),
                    };
                    (
                        gesture(hands),
                        self.set_setup(individual, true, Progress::ZERO),
                    )
                }
                false => (
                    gesture(HandsGesture::SettingUp(progress)),
                    self.set_setup(individual, false, progress),
                ),
            };
        }

        match (weapon.filled, individual.gesture.hands.clone()) {
            (
                Some(_),
                HandsGesture::Idle | HandsGesture::Reloading(_) | HandsGesture::SettingUp(_),
            ) => (gesture(HandsGesture::Aiming(Progress::ZERO)), vec![]),
            (Some(_), HandsGesture::Aiming(progress)) => {
                let total = type_.aim(w)
                    * individual.aim_factor()
                    * individual.fatigue_aim_factor(w)
                    * body.aim_factor(w);
                let (progress, lag) = progress_(tick, progress, total);
                match progress.is_done() {
                    true => (
                        gesture(HandsGesture::Idle),
                        self.mortar_fire(individual, position, lag),
                    ),
                    false => (gesture(HandsGesture::Aiming(progress)), vec![]),
                }
            }
            (None, HandsGesture::Idle | HandsGesture::Aiming(_) | HandsGesture::SettingUp(_)) => {
                match self.can_reload_mortar(individual, weapon) {
                    true => (
                        gesture(HandsGesture::Reloading(Progress::ZERO)),
                        self.reload_sound(individual, weapon),
                    ),
                    false => (gesture(HandsGesture::Idle), vec![]),
                }
            }
            (None, HandsGesture::Reloading(progress)) => {
                let total = type_.reload(w)
                    * individual.reload_factor()
                    * individual.fatigue_reload_factor(w)
                    * body.reload_factor(w);
                let (progress, _) = progress_(tick, progress, total);
                match progress.is_done() {
                    true => (
                        gesture(HandsGesture::Aiming(Progress::ZERO)),
                        self.mortar_reloaded(individual),
                    ),
                    false => (gesture(HandsGesture::Reloading(progress)), vec![]),
                }
            }
        }
    }

    fn set_setup(&self, individual: &Individual, deployed: bool, setup: Progress) -> Updates {
        let mut weapons = individual.weapons.clone();
        let Some(weapon) = weapons.support.as_mut() else {
            return vec![];
        };
        weapon.deployed = deployed;
        weapon.setup = setup;
        vec![runner::update::Update::UpdateIndividual(
            self.i,
            oc_individual::Update::SetWeapons(weapons),
        )]
    }

    /// Updates undeploying the support weapon, and losing its setup progress (when the
    /// individual moves)
    pub fn undeploy_updates(&self, individual: &Individual) -> Updates {
        match individual
            .weapons
            .support
            .as_ref()
            .is_some_and(|w| w.deployed || w.setup != Progress::ZERO)
        {
            true => self.set_setup(individual, false, Progress::ZERO),
            false => vec![],
        }
    }

    // FIXME BS NOW: refactor for more readability
    /// Bomb leaves the mortar: consume it and schedule its explosion around `target`
    pub fn mortar_fire(
        &self,
        individual: &Individual,
        target: WorldVec2,
        lag: Duration,
    ) -> Updates {
        let w = &self.world.w;
        let mod_ = &self.world.mod_;
        let mut weapons = individual.weapons.clone();
        let Some(weapon) = weapons.support.as_mut() else {
            return vec![];
        };
        let Some((_, ammunition)) = weapon.filled else {
            return vec![];
        };
        let Some(shell) = mod_.ammunition(ammunition).shell() else {
            tracing::error!(name="individual-processor-mortar-fire-no-shell", i=?self.i);
            return vec![];
        };
        weapon.consume(1);
        let type_ = mod_.weapon(weapon.i);

        let impact = self.mortar_impact(individual, target);
        let distance = Meters::from_pixels(individual.position.to_vec2().distance(target), w);
        let flight = Duration::from_secs_f32(distance.0 / type_.velocity().0.max(1.0) / w.speed());
        let at = Instant::now().checked_sub(lag).unwrap_or_else(Instant::now) + flight;
        let shell_ = mod_.shell(shell);
        let explosion = runner::update::Update::SpawnExplosion(
            shell_.inner().clone().into(),
            impact,
            ExplosionOrigin::Shell(shell),
        );
        tracing::debug!(name="individual-processor-mortar-fire", i=?self.i, target=?target, impact=?impact);

        let mut updates = vec![
            runner::update::Update::UpdateIndividual(
                self.i,
                oc_individual::Update::SetWeapons(weapons.clone()),
            ),
            runner::update::Update::Schedule(at, Box::new(explosion)),
        ];
        // Incoming whistle, ending when the bomb lands
        if let Some(sound) = mod_.pick_incoming_sound() {
            let whistle = Duration::from_secs_f32(MORTAR_INCOMING_SECONDS);
            let start = at.checked_sub(whistle).unwrap_or(at).max(Instant::now());
            let geo = impact.extend(self.ground_z(impact));
            let tile: oc_geo::tile::TileXy = geo.into_(w);
            let tile: oc_geo::tile::WorldTileIndex = tile.into_(w);
            let region: oc_geo::region::WorldRegionIndex = tile.into_(w);
            let play = runner::update::Update::PlaySoundWithGeo(
                sound,
                geo,
                region,
                oc_physics::fx::SoundBus::Effects,
            );
            updates.push(runner::update::Update::Schedule(start, Box::new(play)));
        }
        let weapon_index = weapons.support.as_ref().map(|w| w.i);
        if let Some(sound) = weapon_index.and_then(|i| mod_.pick_sound((i, ShotModeIndex(0)))) {
            updates.push(runner::update::Update::PlaySoundWithGeo(
                sound,
                individual.position,
                individual.region(),
                oc_physics::fx::SoundBus::Effects,
            ));
        }
        updates
    }

    /// Random landing position around `target` (see [`mortar_scatter_radius`])
    pub fn mortar_impact(&self, individual: &Individual, target: WorldVec2) -> WorldVec2 {
        let w = &self.world.w;
        let Some(weapon) = individual.weapons.support.as_ref() else {
            return target;
        };
        let type_ = self.world.mod_.weapon(weapon.i);
        let distance = Meters::from_pixels(individual.position.to_vec2().distance(target), w);
        let radius = mortar_scatter_radius(
            type_.inaccuracy(w),
            distance,
            individual.xp.f32(),
            self.observer_opacity(target),
        );
        let (dx, dy) =
            oc_utils::random::in_disc(radius.pixels(w), fastrand::f32(), fastrand::f32());
        WorldVec2::new(target.x + dx, target.y + dy)
    }

    /// Opacity of the squad leader (observer) line of view on `target` ground
    fn observer_opacity(&self, target: WorldVec2) -> f32 {
        let w = &self.world.w;
        let squad = self.world.squad(self.index.individual_squad(self.i));
        let leader = self.world.individual(squad.leader());
        let ignore = [leader.embarked.map(|(v, _)| v)];
        let at = self.path_objects(&ignore);
        let target = target.extend(
            self.ground_z(target) + BodyGesture::Prone(Direction::NORTH).target_z().pixels(w),
        );
        let from = leader.weapon_point(w);
        visibility(w, &at, from, target, oc_lov::Modifier::Point)
            .opacity
            .0
    }
}

impl Processor<'_> {
    /// Individual mortar, if it can fire: filled, or reloadable from own bombs or from a squad
    /// mate carrying bombs (whatever its distance: it joins the gunner, see
    /// `mortar_assistants_distribution`, and reload waits for it)
    pub fn usable_mortar<'w>(
        &self,
        individual: &'w Individual,
    ) -> Option<&'w oc_individual::Weapon> {
        let weapon = individual.weapons.support.as_ref()?;
        let type_ = self.world.mod_.weapon(weapon.i);
        let usable = weapon.filled.is_some()
            || self.can_reload(individual, weapon)
            || self
                .mortar_assistant_candidate(self.i, individual)
                .is_some();
        (type_.is_mortar() && usable).then_some(weapon)
    }

    /// True if `target` is in the range of `individual` mortar (between minimum and maximum)
    pub fn mortar_in_range(&self, individual: &Individual, target: WorldVec2) -> bool {
        let Some(weapon) = individual.weapons.support.as_ref() else {
            return false;
        };
        let distance = individual.position.to_vec2().distance(target);
        let distance = Meters::from_pixels(distance, &self.world.w);
        self.world.mod_.weapon(weapon.i).in_range(distance)
    }

    /// True if an individual of `individual` side (alive) is near enough of `target` to be hit by
    /// a mortar bomb fired on it (maximum scatter plus shell shrapnel radius)
    fn friend_near(&self, individual: &Individual, target: WorldVec2) -> bool {
        let w = &self.world.w;
        let mod_ = &self.world.mod_;
        let Some(weapon) = individual.weapons.support.as_ref() else {
            return false;
        };
        let type_ = mod_.weapon(weapon.i);
        let distance = individual.position.to_vec2().distance(target);
        let distance = Meters::from_pixels(distance, w);
        let scatter = mortar_scatter_radius(
            type_.inaccuracy(w),
            distance,
            individual.xp.f32(),
            MORTAR_OPACITY_CAP,
        );
        let shrapnel = type_
            .ammunitions()
            .first()
            .and_then(|a| a.shell())
            .map(|shell| mod_.shell(shell).shrapnel_rayon)
            .unwrap_or(Meters(0.0));
        let safety = (scatter.0 + shrapnel.0) * w.geo_pixels_per_meters();

        // FIXME BS NOW: test if we can have better perfs by using indexes
        self.world.individuals.iter().any(|other| {
            other.side == individual.side
                && !other.status.is_dead()
                && other.position.to_vec2().distance(target) <= safety
        })
    }

    /// Nearest enemy visible by the squad which can be fired with the mortar automatically: not
    /// embarked, in range and without friend near it
    pub fn auto_mortar_target(&self, individual: &Individual) -> Option<IndividualIndex> {
        self.usable_mortar(individual)?;
        self.squad_visibles(individual)
            .into_iter()
            .map(|(target, _)| target)
            .find(|target| {
                let target_ = self.world.individual(*target);
                let position = target_.position.to_vec2();
                !target_.is_embarked()
                    && self.mortar_in_range(individual, position)
                    && !self.friend_near(individual, position)
            })
    }

    /// Automatic mortar fire intent (see [`Processor::auto_mortar_target`])
    pub fn auto_mortar_intent(&self, individual: &Individual) -> Option<Intent> {
        self.auto_mortar_target(individual)
            .map(|target| Intent::Mortar(MortarTarget::Individual(target)))
    }

    /// Mortar fire intent for a player order on `target` (no visibility or friend check)
    pub fn ordered_mortar_intent(
        &self,
        individual: &Individual,
        target: MortarTarget,
    ) -> Option<Intent> {
        self.usable_mortar(individual)?;
        if let MortarTarget::Individual(i) = target {
            let target_ = self.world.individual(i);
            if !target_.status.is_target() || target_.is_embarked() {
                return None;
            }
        }
        self.mortar_in_range(individual, self.mortar_target_position(&target))
            .then_some(Intent::Mortar(target))
    }
}

impl Processor<'_> {
    /// Nearest squad mate able to assist `gunner` (see `mortar_assistants`), whatever its distance
    pub fn mortar_assistant_candidate(
        &self,
        gunner_i: IndividualIndex,
        gunner: &Individual,
    ) -> Option<(IndividualIndex, f32)> {
        self.mortar_assistants(gunner_i, gunner)
            .into_iter()
            .min_by(|a, b| a.1.total_cmp(&b.1))
            .map(|(i, distance, _)| (i, distance))
    }

    /// True if `gunner` serves its mortar (fires with it or keeps it set up)
    pub fn serves_mortar(gunner: &Individual) -> bool {
        matches!(gunner.intent, Intent::Mortar(_))
            || gunner.weapons.support.as_ref().is_some_and(|w| w.deployed)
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
                if !gunner.can_act() || !Self::serves_mortar(gunner) {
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

#[cfg(test)]
pub(super) mod tests {
    use oc_individual::{
        HandsGesture, Individual, IndividualIndex, Status, Weapon,
        behavior::{Behavior, Intent, MortarTarget},
        order::Order,
    };
    use oc_mod::vehicle::CrewRole;
    use oc_mod::{Mod, magazine::MagazineIndex};
    use oc_root::opacity::CumulatedOpacity;
    use oc_root::{WorldConfig, geo::WorldVec3, physics::Meters, side::Side};
    use oc_root::{inaccuracy::Inaccuracy, utils::Progress};
    use oc_utils::d2::Direction;
    use oc_vehicle::VehicleIndex;
    use oc_world::World;
    use oc_world::visibility::Visibility;
    use tests::{
        individual::TestIndividual, squad::TestSquad, weapons::TestWeapons, world::TestWorld,
    };

    use super::{MORTAR_OPACITY_CAP, mortar_scatter_radius};
    use crate::{
        index::Indexes,
        individual::Processor,
        runner::update::{ExplosionOrigin, Update},
    };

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

    fn gesture_of(world: &World, w: &WorldConfig) -> (oc_individual::Gesture, Vec<Update>) {
        let index = Indexes::new(world, w);
        let processor = Processor::new(world, &index, GUNNER);
        let target = MortarTarget::Position(at(w, 100.).to_vec2());
        processor.mortar_gesture(world.individual(GUNNER), &target)
    }

    fn with_hands(world: &mut World, hands: HandsGesture) {
        let gunner = world.individual_mut(GUNNER);
        gunner.gesture = gunner.gesture.clone().with_hands(hands);
    }

    fn deploy(world: &mut World) {
        world
            .individual_mut(GUNNER)
            .weapons
            .support
            .as_mut()
            .unwrap()
            .deployed = true;
    }

    fn set_weapons(updates: &[Update]) -> Option<&oc_individual::Weapons> {
        updates.iter().find_map(|update| match update {
            Update::UpdateIndividual(GUNNER, oc_individual::Update::SetWeapons(weapons)) => {
                Some(weapons)
            }
            _ => None,
        })
    }

    #[test]
    fn test_mortar_begins_setup_when_not_deployed() {
        let w = WorldConfig::new(100, 100);
        let world = mortar_world(&w, true, 0, 2.0, 1, vec![]);
        let (gesture, _) = gesture_of(&world, &w);
        assert!(matches!(gesture.hands, HandsGesture::SettingUp(p) if p.0 > 0.0 && p.0 < 1.0));
    }

    #[test]
    fn test_mortar_setup_finished_deploys_and_aims() {
        let w = WorldConfig::new(100, 100);
        let mut world = mortar_world(&w, true, 0, 2.0, 1, vec![]);
        set_setup(&mut world, Progress(0.99));

        let (gesture, updates) = gesture_of(&world, &w);

        assert_eq!(gesture.hands, HandsGesture::Aiming(Progress::ZERO));
        assert!(
            set_weapons(&updates)
                .unwrap()
                .support
                .as_ref()
                .unwrap()
                .deployed
        );
    }

    #[test]
    fn test_mortar_deployed_skips_setup() {
        let w = WorldConfig::new(100, 100);
        let mut world = mortar_world(&w, true, 0, 2.0, 1, vec![]);
        deploy(&mut world);
        let (gesture, _) = gesture_of(&world, &w);
        assert_eq!(gesture.hands, HandsGesture::Aiming(Progress::ZERO));
    }

    #[test]
    fn test_mortar_aiming_finished_schedules_explosion() {
        let w = WorldConfig::new(100, 100);
        let mut world = mortar_world(&w, true, 0, 2.0, 1, vec![]);
        deploy(&mut world);
        with_hands(&mut world, HandsGesture::Aiming(Progress(0.99)));

        let (gesture, updates) = gesture_of(&world, &w);

        assert_eq!(gesture.hands, HandsGesture::Idle);
        assert!(updates.iter().any(|update| matches!(
            update,
            Update::Schedule(_, explosion)
                if matches!(**explosion, Update::SpawnExplosion(_, _, ExplosionOrigin::Shell(_)))
        )));
        let support = set_weapons(&updates).unwrap().support.clone().unwrap();
        assert_eq!(support.filled, None);
        assert!(support.deployed);
    }

    #[test]
    fn test_mortar_empty_deployed_reloads_from_assistant() {
        let w = WorldConfig::new(100, 100);
        let mut world = mortar_world(&w, false, 0, 2.0, 1, vec![]);
        deploy(&mut world);
        with_hands(&mut world, HandsGesture::Reloading(Progress(0.99)));

        let (gesture, updates) = gesture_of(&world, &w);

        assert_eq!(gesture.hands, HandsGesture::Aiming(Progress::ZERO));
        assert!(
            set_weapons(&updates)
                .unwrap()
                .support
                .as_ref()
                .unwrap()
                .filled
                .is_some()
        );
    }

    #[test]
    fn test_mortar_scatter_grows_with_opacity() {
        let inaccuracy = Inaccuracy(0.05);
        let clear = mortar_scatter_radius(inaccuracy, Meters(100.), 0.5, 0.0);
        let opaque = mortar_scatter_radius(inaccuracy, Meters(100.), 0.5, 1.5);
        let capped = mortar_scatter_radius(inaccuracy, Meters(100.), 0.5, 10.0);
        assert!(opaque.0 > clear.0);
        assert_eq!(
            capped,
            mortar_scatter_radius(inaccuracy, Meters(100.), 0.5, MORTAR_OPACITY_CAP)
        );
    }

    #[test]
    fn test_mortar_scatter_shrinks_with_experience() {
        let inaccuracy = Inaccuracy(0.05);
        let rookie = mortar_scatter_radius(inaccuracy, Meters(100.), 0.0, 0.0);
        let veteran = mortar_scatter_radius(inaccuracy, Meters(100.), 1.0, 0.0);
        assert_eq!(rookie, Meters(5.0));
        assert!(veteran.0 < rookie.0);
    }

    #[test]
    fn test_walk_undeploys_mortar() {
        let w = WorldConfig::new(100, 100);
        let mut world = mortar_world(&w, true, 0, 2.0, 1, vec![]);
        deploy(&mut world);
        let index = Indexes::new(&world, &w);
        let processor = Processor::new(&world, &index, GUNNER);
        let gunner = world.individual(GUNNER);
        let situation = processor.situation(gunner);

        let (_, updates) =
            processor.gesture(gunner, &situation, &Behavior::Walk(Direction::EST, None));

        assert!(
            !set_weapons(&updates)
                .unwrap()
                .support
                .as_ref()
                .unwrap()
                .deployed
        );
    }

    pub const ENEMY: IndividualIndex = IndividualIndex(2);
    const FRIEND: IndividualIndex = IndividualIndex(3);

    #[cfg(not(feature = "debug"))]
    fn visible() -> Visibility {
        Visibility::new(true, CumulatedOpacity(0.))
    }

    #[cfg(feature = "debug")]
    fn visible() -> Visibility {
        Visibility::new(true, CumulatedOpacity(0.), vec![])
    }

    /// `watcher` sees `target` (and only it) in a world of `count` individuals
    fn sees(world: &mut World, count: usize, watcher: IndividualIndex, target: IndividualIndex) {
        let mut values = vec![vec![Visibility::default(); count]; count];
        values[watcher.0 as usize][target.0 as usize] = visible();
        *world.visibilities.values_mut() = values;
    }

    fn decide(world: &World, w: &WorldConfig) -> Intent {
        let index = Indexes::new(world, w);
        let processor = Processor::new(world, &index, GUNNER);
        let gunner = world.individual(GUNNER);
        let situation = processor.situation(gunner);
        processor.decide_for(gunner, &situation)
    }

    #[test]
    fn test_mortar_auto_target_far_enemy_seen_by_squad() {
        let w = WorldConfig::new(100, 100);
        let mut world = mortar_world(&w, true, 0, 2.0, 1, vec![enemy(&w, 100.)]);
        sees(&mut world, 3, ASSISTANT, ENEMY);
        assert_eq!(
            decide(&world, &w),
            Intent::Mortar(MortarTarget::Individual(ENEMY))
        );
    }

    #[test]
    fn test_mortar_ignores_embarked_enemy() {
        let w = WorldConfig::new(100, 100);
        let mut embarked = enemy(&w, 100.);
        embarked.embarked = Some((VehicleIndex(0), CrewRole::Driver));
        let mut world = mortar_world(&w, true, 0, 2.0, 1, vec![embarked]);
        sees(&mut world, 3, ASSISTANT, ENEMY);
        assert!(!matches!(decide(&world, &w), Intent::Mortar(_)));
    }

    #[test]
    fn test_mortar_under_min_range_uses_primary() {
        let w = WorldConfig::new(100, 100);
        let mut world = mortar_world(&w, true, 0, 2.0, 1, vec![enemy(&w, 5.)]);
        world.individual_mut(GUNNER).weapons.primary =
            Some(tests::weapons::TestWeapon::filled(&mod_(), "Weapon1").make());
        deploy(&mut world);
        sees(&mut world, 3, GUNNER, ENEMY);
        assert_eq!(decide(&world, &w), Intent::Engage(ENEMY));
        assert!(
            world
                .individual(GUNNER)
                .weapons
                .support
                .as_ref()
                .unwrap()
                .deployed
        );
    }

    #[test]
    fn test_mortar_auto_refused_near_friend() {
        let w = WorldConfig::new(100, 100);
        let friend = TestIndividual::builder()
            .position(at(&w, 97.))
            .build()
            .make(&w);
        let mut world = mortar_world(&w, true, 0, 2.0, 1, vec![enemy(&w, 100.), friend]);
        sees(&mut world, 4, ASSISTANT, ENEMY);
        assert!(!matches!(decide(&world, &w), Intent::Mortar(_)));
    }

    #[test]
    fn test_mortar_suppress_order_ignores_friend_guard() {
        let w = WorldConfig::new(100, 100);
        let friend = TestIndividual::builder()
            .position(at(&w, 97.))
            .build()
            .make(&w);
        let mut world = mortar_world(&w, true, 0, 2.0, 1, vec![enemy(&w, 100.), friend]);
        let position = at(&w, 100.).to_vec2();
        world.individual_mut(GUNNER).orders = vec![Order::Suppress(position)];
        assert_eq!(
            decide(&world, &w),
            Intent::Mortar(MortarTarget::Position(position))
        );
        let _ = FRIEND;
    }

    #[test]
    fn test_mortar_engage_order_fires_on_not_visible_target() {
        let w = WorldConfig::new(100, 100);
        let mut world = mortar_world(&w, true, 0, 2.0, 1, vec![enemy(&w, 100.)]);
        world.individual_mut(GUNNER).orders = vec![Order::Engage(ENEMY)];
        assert_eq!(
            decide(&world, &w),
            Intent::Mortar(MortarTarget::Individual(ENEMY))
        );
    }

    #[test]
    fn test_mortar_not_used_without_reload_possibility() {
        let w = WorldConfig::new(100, 100);
        let mut world = mortar_world(&w, false, 0, 2.0, 0, vec![enemy(&w, 100.)]);
        sees(&mut world, 3, ASSISTANT, ENEMY);
        assert!(!matches!(decide(&world, &w), Intent::Mortar(_)));
    }

    fn assistant_orders(world: &World, w: &WorldConfig) -> Option<Vec<Order>> {
        let index = Indexes::new(world, w);
        let processor = Processor::new(world, &index, GUNNER);
        processor
            .distribute()
            .into_iter()
            .find_map(|update| match update {
                Update::UpdateIndividual(ASSISTANT, oc_individual::Update::SetOrders(orders)) => {
                    Some(orders)
                }
                _ => None,
            })
    }

    fn place(world: &World, w: &WorldConfig) -> oc_root::geo::WorldVec2 {
        let index = Indexes::new(world, w);
        let processor = Processor::new(world, &index, GUNNER);
        processor.mortar_assistant_place(world.individual(GUNNER))
    }

    #[test]
    fn test_distribute_assistant_moves_to_deployed_gunner() {
        let w = WorldConfig::new(100, 100);
        let mut world = mortar_world(&w, true, 0, 20.0, 1, vec![]);
        deploy(&mut world);
        let place = place(&world, &w);

        assert_eq!(
            assistant_orders(&world, &w),
            Some(vec![Order::MoveTo(place)])
        );
        let gunner = world.individual(GUNNER).position.to_vec2();
        let behind = Meters::from_pixels(gunner.distance(place), &w);
        assert!((behind.0 - 2.0).abs() < 0.01, "{behind:?}");
    }

    #[test]
    fn test_distribute_assistant_sneaks_when_threatened() {
        let w = WorldConfig::new(100, 100);
        let mut world = mortar_world(&w, true, 0, 20.0, 1, vec![]);
        deploy(&mut world);
        world.individual_mut(ASSISTANT).suppress = oc_root::behavior::Suppress(0.5);
        let place = place(&world, &w);

        assert_eq!(
            assistant_orders(&world, &w),
            Some(vec![Order::SneakTo(place)])
        );
    }

    #[test]
    fn test_distribute_assistant_defends_when_near_gunner() {
        let w = WorldConfig::new(100, 100);
        let mut world = mortar_world(&w, true, 0, 2.0, 1, vec![]);
        deploy(&mut world);
        let direction = world.individual(GUNNER).gesture.direction();

        assert_eq!(
            assistant_orders(&world, &w),
            Some(vec![Order::Defend(direction)])
        );
    }

    #[test]
    fn test_distribute_assistant_follows_formation_when_gunner_not_serving() {
        let w = WorldConfig::new(100, 100);
        let world = mortar_world(&w, true, 0, 20.0, 1, vec![]);
        let place = place(&world, &w);

        assert_ne!(
            assistant_orders(&world, &w),
            Some(vec![Order::MoveTo(place)])
        );
    }

    #[test]
    fn test_mortar_used_while_far_assistant_joins() {
        let w = WorldConfig::new(100, 100);
        let mut world = mortar_world(&w, false, 0, 20.0, 1, vec![enemy(&w, 100.)]);
        sees(&mut world, 3, GUNNER, ENEMY);
        assert_eq!(
            decide(&world, &w),
            Intent::Mortar(MortarTarget::Individual(ENEMY))
        );
    }

    fn set_setup(world: &mut World, progress: Progress) {
        world
            .individual_mut(GUNNER)
            .weapons
            .support
            .as_mut()
            .unwrap()
            .setup = progress;
    }

    #[test]
    fn test_mortar_setup_progress_kept_after_other_gesture() {
        let w = WorldConfig::new(100, 100);
        let mut world = mortar_world(&w, true, 0, 2.0, 1, vec![]);
        // Setup half done, then hands changed by another behavior (target briefly not visible)
        set_setup(&mut world, Progress(0.2));
        with_hands(&mut world, HandsGesture::Idle);

        let (gesture, updates) = gesture_of(&world, &w);

        let HandsGesture::SettingUp(progress) = gesture.hands else {
            panic!("{:?}", gesture.hands);
        };
        assert!(progress.0 > 0.2 && progress.0 < 1.0, "{progress:?}");
        let support = set_weapons(&updates).unwrap().support.clone().unwrap();
        assert_eq!(support.setup, progress);
        assert!(!support.deployed);
    }

    #[test]
    fn test_walk_resets_mortar_setup_progress() {
        let w = WorldConfig::new(100, 100);
        let mut world = mortar_world(&w, true, 0, 2.0, 1, vec![]);
        set_setup(&mut world, Progress(0.5));
        let index = Indexes::new(&world, &w);
        let processor = Processor::new(&world, &index, GUNNER);
        let gunner = world.individual(GUNNER);
        let situation = processor.situation(gunner);

        let (_, updates) =
            processor.gesture(gunner, &situation, &Behavior::Walk(Direction::EST, None));

        let support = set_weapons(&updates).unwrap().support.clone().unwrap();
        assert_eq!(support.setup, Progress::ZERO);
    }

    #[test]
    fn test_distribute_assistant_keeps_order_to_near_place() {
        let w = WorldConfig::new(100, 100);
        let mut world = mortar_world(&w, true, 0, 20.0, 1, vec![]);
        deploy(&mut world);
        let place = place(&world, &w);
        // Gunner direction slightly changed since the assistant received its order
        let near = oc_root::geo::WorldVec2::new(place.x + Meters(0.5).pixels(&w), place.y);
        world.individual_mut(ASSISTANT).orders = vec![Order::MoveTo(near)];

        assert_eq!(assistant_orders(&world, &w), None);
    }
}
