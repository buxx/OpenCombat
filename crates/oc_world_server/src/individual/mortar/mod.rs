use std::time::{Duration, Instant};

use oc_individual::{BodyGesture, Gesture, HandsGesture, Individual, behavior::MortarTarget};
use oc_mod::{PickSound, armament::ShotModeIndex};
use oc_root::{
    WcfgInto, WorldConfig, geo::WorldVec2, inaccuracy::Inaccuracy, physics::Meters, utils::Progress,
};
use oc_utils::d2::Direction;

use super::{Processor, gesture::progress_};
use crate::{
    runner::{self, update::ExplosionOrigin},
    visibility::visibility,
};

pub mod assistant;
pub mod decide;
#[cfg(test)]
pub(super) mod tests;

/// Duration of the incoming whistle sound (see `scripts/generate_mortar_sounds.py`)
pub const MORTAR_INCOMING_SECONDS: f32 = 1.2;

/// Radius around the target where a mortar bomb lands: weapon inaccuracy at `distance`, divided
/// by 1 (no experience) up to 10 (max experience), plus the observer `opacity` on the target
/// (see [`WorldConfig::mortar_scatter_opacity`] and [`WorldConfig::mortar_opacity_cap`]).
pub fn mortar_scatter_radius(
    w: &WorldConfig,
    inaccuracy: Inaccuracy,
    distance: Meters,
    xp: f32,
    opacity: f32,
) -> Meters {
    let divisor = 1.0 + 9.0 * xp.clamp(0.0, 1.0);
    let opacity = opacity.clamp(0.0, w.mortar_opacity_cap());
    Meters(inaccuracy.0 * distance.0 / divisor + w.mortar_scatter_opacity().0 * opacity)
}

type Updates = Vec<runner::update::Update>;

impl Processor<'_> {
    /// Current position of a mortar target (an individual target position is read each time)
    pub fn mortar_target_position(&self, target: &MortarTarget) -> WorldVec2 {
        match target {
            MortarTarget::Individual(i) => self.world.individual(*i).position.into(),
            MortarTarget::Position(position) => *position,
        }
    }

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
            w,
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
