// derive_more::Constructor triggers a false positive
#![allow(clippy::redundant_field_names)]

use derive_more::Constructor;
use getset::WithSetters;
use oc_geo::Geo;
use oc_geo::UpdateGeo;
use oc_geo::region::Region;
use oc_geo::region::RegionXy;
use oc_geo::region::WorldRegionIndex;
use oc_geo::tile::TileXy;
use oc_geo::tile::WorldTileIndex;
use oc_mod::Mod;
use oc_mod::ammunition::AmmunitionIndex;
use oc_mod::illustration::IllustrationIndex;
use oc_mod::magazine::MagazineIndex;
use oc_mod::nature::Traversability;
use oc_mod::vehicle::CrewRole;
use oc_mod::{grenade::GrenadeIndex, weapons::WeaponIndex};
use oc_physics::Force;
use oc_physics::IgnoreSide;
use oc_physics::Physic;
use oc_physics::UpdatePhysic;
use oc_physics::collision::Material;
use oc_physics::effect::Effect;
use oc_physics::volume::Volume;
use oc_root::WEAPON_Z_PRONE;
use oc_root::WEAPON_Z_STANDUP;
use oc_root::WcfgFrom;
use oc_root::WcfgInto;
use oc_root::WorldConfig;
use oc_root::behavior::{Fatigue, FatigueState, Stun, Suppress};
use oc_root::geo::WorldVec2;
use oc_root::geo::WorldVec3;
use oc_root::inaccuracy::{FactorKind, Inaccuracy};
use oc_root::material::MaterialKind;
use oc_root::physics::{Grams, Meters, PerSeconds};
use oc_root::side::Side;
use oc_root::utils::Progress;
#[cfg(feature = "bevy")]
use oc_root::y::V;
use oc_utils::collections::WithIds;
use oc_utils::d2::Direction;
use oc_utils::d2::Xy;
use oc_vehicle::VehicleIndex;

use crate::behavior::Behavior;
use crate::behavior::Intent;
use crate::order::Order;

pub mod behavior;
pub mod network;
pub mod order;
pub mod squad;

// Volumes are oriented by the individual direction: width is lateral (shoulders), height is
// along the direction (front to back) and depth is vertical.
pub const INDIVIDUAL_STAND_UP_VOLUME_WIDTH: Meters = Meters(0.7);
pub const INDIVIDUAL_STAND_UP_VOLUME_HEIGHT: Meters = Meters(0.5);
pub const INDIVIDUAL_STAND_UP_VOLUME_DEPTH: Meters = Meters(1.8);

// When maintain index of tile/individual, consider this shape to cover prone and rotation
pub const INDIVIDUAL_INDEXATION_SHAPE: Meters = Meters(2.0);

pub const INDIVIDUAL_PRONE_VOLUME_WIDTH: Meters = Meters(0.7);
pub const INDIVIDUAL_PRONE_VOLUME_HEIGHT: Meters = Meters(1.8);
pub const INDIVIDUAL_PRONE_VOLUME_DEPTH: Meters = Meters(0.5);

/// Maximum relative error of moving target anticipation for an individual without experience
pub const ANTICIPATION_ERROR: f32 = 1.0;
// Must stay under the navmesh agent radius (2.5px), or individuals cut corners and enter walls.
pub const WANT_STOP_TOLERANCE: f32 = 1.0;

oc_utils::index_type! {
    pub struct IndividualIndex(pub u64);
}

// No archived comparison: `shoot` is not persisted (rkyv skip)
#[oc_derive::archivable(no_compare)]
#[derive(Debug, PartialEq, Constructor, Clone, WithSetters)]
#[allow(clippy::too_many_arguments)]
pub struct Individual {
    pub side: Side,
    #[getset(set_with = "pub")]
    pub illustration: IllustrationIndex,
    #[getset(set_with = "pub")]
    pub xp: Xp,
    pub position: WorldVec3,
    pub tile: WorldTileIndex,
    pub region: WorldRegionIndex,
    pub orders: Vec<Order>,
    /// Behavior is the general behavior of individual, like defending a direction
    pub behavior: Behavior,
    /// Forces are physical forces applied to this individual
    pub forces: Vec<Force>,
    /// Status is "in game" status, like be able to act, or not (dead, incapacitated, etc)
    pub status: Status,
    /// Gesture is the physical gesture of individual, like walking to take its defending position
    pub gesture: Gesture,
    /// Intent is the intention of individual, like taking cover, to accomplish its defending behavior
    pub intent: Intent,
    pub suppress: Suppress,
    /// Fatigue, increased by movements and carried weight, decreased at each tick
    pub fatigue: Fatigue,
    pub weapons: Weapons,
    pub magazines: Vec<MagazineIndex>,
    /// Carried weight (weapons, magazines). Not computed on demand but periodically (for
    /// performances, see [`WorldConfig::encumbrance_tick`] and [`Individual::compute_carried`])
    pub carried: Grams,
    /// Vehicle (and crew role in it) this individual is embarked in
    #[getset(set_with = "pub")]
    pub embarked: Option<(VehicleIndex, CrewRole)>,
    /// Last time individual fired (not persisted)
    #[getset(set_with = "pub")]
    #[rkyv(with = rkyv::with::Skip)]
    pub shoot: Option<std::time::Instant>,
}

#[oc_derive::archivable]
#[derive(Debug, Clone, PartialEq)]
pub enum Update {
    SetPosition(WorldVec3),
    SetForces(Vec<Force>),
    SetOrders(Vec<Order>),
    SetBehavior(Behavior),
    SetGesture(Gesture),
    SetStatus(Status),
    SetIntent(Intent),
    Accomplished,
    /// Path step (given point) reached: it is removed from the move intent path
    MoveStepAccomplished(WorldVec2),
    SetWeapons(Weapons),
    SetSuppress(Suppress),
    SetMagazines(Vec<MagazineIndex>),
    SetFatigue(Fatigue),
    SetCarried(Grams),
}

impl Region for Individual {
    fn region(&self) -> WorldRegionIndex {
        self.region
    }

    fn set_region(&mut self, value: WorldRegionIndex) {
        self.region = value;
    }
}

impl From<i32> for IndividualIndex {
    fn from(value: i32) -> Self {
        Self(value as u64)
    }
}

impl Individual {
    /// True if individual fired since less than `shoot_visibility_duration` (world time)
    pub fn shot_recently(&self, w: &WorldConfig) -> bool {
        self.shoot
            .is_some_and(|at| at.elapsed() < w.shoot_visibility_duration().div_f32(w.speed()))
    }

    /// Apply an update (as emitted by server) on this individual.
    pub fn apply(&mut self, w: &WorldConfig, update: &Update) -> Vec<Effect> {
        match update {
            Update::SetPosition(position) => return self.reposition(w, *position),
            Update::SetBehavior(behavior) => self.behavior = behavior.clone(),
            Update::SetOrders(orders) => self.orders = orders.clone(),
            Update::SetForces(forces) => self.forces = forces.clone(),
            Update::SetStatus(status) => self.status = *status,
            Update::SetGesture(gesture) => self.gesture = gesture.clone(),
            Update::SetIntent(intent) => self.intent = intent.clone(),
            Update::Accomplished => {
                if !self.orders.is_empty() {
                    self.orders.remove(0);
                }
            }
            Update::MoveStepAccomplished(step) => self.intent.move_step_accomplished(*step),
            Update::SetWeapons(weapons) => self.weapons = weapons.clone(),
            Update::SetSuppress(suppress) => self.suppress = *suppress,
            Update::SetMagazines(magazines) => self.magazines = magazines.clone(),
            Update::SetFatigue(fatigue) => self.fatigue = *fatigue,
            Update::SetCarried(carried) => self.carried = *carried,
        }

        vec![]
    }

    /// Set position, tile and region according to new `position`. Returns effects of this move.
    fn reposition(&mut self, w: &WorldConfig, position: WorldVec3) -> Vec<Effect> {
        let tile: TileXy = position.into_(w);
        let region: RegionXy = tile.into_(w);
        let tile: WorldTileIndex = tile.into_(w);
        let region: WorldRegionIndex = region.into_(w);

        let (before, region_before) = (self.position, self.region);
        self.position = position;
        self.set_tile(tile);
        self.set_region(region);

        let mut effects = vec![Effect::Position {
            before,
            after: position,
        }];
        if region_before != region {
            effects.push(Effect::Region {
                before: region_before,
                after: region,
            });
        }

        effects
    }

    pub fn fresh(w: &WorldConfig, side: Side, position: WorldVec3) -> Self {
        let tile_xy = TileXy(Xy(
            position.x as u64 / w.geo_pixels_per_tile(),
            position.y as u64 / w.geo_pixels_per_tile(),
        ));
        let tile = WorldTileIndex::from_(tile_xy, w);
        let region = WorldRegionIndex::from_(tile, w);
        Self::new(
            side,
            IllustrationIndex(0),
            Xp::AVERAGE,
            position,
            tile,
            region,
            vec![],
            Behavior::Idle(Direction::default()),
            vec![],
            Status::Operational,
            Gesture::body(BodyGesture::StandUp(Direction::default())),
            Intent::Idle(Direction::default()),
            Suppress::zero(),
            Fatigue::ZERO,
            Weapons::default(),
            vec![],
            Grams::ZERO,
            None,
            None,
        )
    }

    pub fn with_behavior(mut self, value: Behavior) -> Self {
        self.behavior = value;
        self
    }

    pub fn with_gesture(mut self, value: Gesture) -> Self {
        self.gesture = value;
        self
    }

    pub fn with_intent(mut self, value: Intent) -> Self {
        self.intent = value;
        self
    }

    pub fn with_weapons(mut self, value: Weapons) -> Self {
        self.weapons = value;
        self
    }

    pub fn with_magazines(mut self, value: Vec<MagazineIndex>) -> Self {
        self.magazines = value;
        self
    }

    pub fn with_fatigue(mut self, value: Fatigue) -> Self {
        self.fatigue = value;
        self
    }

    pub fn with_carried(mut self, value: Grams) -> Self {
        self.carried = value;
        self
    }

    pub fn tile(&self) -> WorldTileIndex {
        self.tile
    }

    pub fn region(&self) -> WorldRegionIndex {
        self.region
    }

    pub fn is_embarked(&self) -> bool {
        self.embarked.is_some()
    }

    pub fn can_act(&self) -> bool {
        match self.status {
            Status::Operational => true,
            Status::Stunned(_) => false,
            Status::Dead => false,
        }
    }

    /// True if this gunner serves its mortar (fires with it or keeps it set up)
    pub fn serves_mortar(&self) -> bool {
        matches!(self.intent, Intent::Mortar(_))
            || self.weapons.support.as_ref().is_some_and(|w| w.deployed)
    }

    /// First carried magazine compatible with `weapon`, with its position in magazines
    pub fn compatible_magazine<'m>(
        &self,
        weapon: &'m oc_mod::weapons::Weapon,
    ) -> Option<(usize, &'m oc_mod::magazine::IndexedMagazine)> {
        let compatibles = weapon.magazines();
        self.magazines
            .iter()
            .enumerate()
            .find_map(|(position, carried)| {
                let magazine = compatibles.iter().find(|m| m.index() == *carried)?;
                Some((position, magazine))
            })
    }

    // TODO: when mortar assistant die, another soldier could take is munitions to become new assistant
    /// Assistant of this gunner (`self_i`) for its support weapon: nearest of its squad `mates`
    /// able to act and carrying a compatible magazine, whatever its distance (pixels, returned)
    pub fn mortar_assistant<'a>(
        &self,
        mod_: &Mod,
        self_i: IndividualIndex,
        mates: impl IntoIterator<Item = (IndividualIndex, &'a Individual)>,
    ) -> Option<(IndividualIndex, f32)> {
        let weapon = mod_.weapon(self.weapons.support.as_ref()?.i);
        mates
            .into_iter()
            .filter(|(i, mate)| {
                *i != self_i && mate.can_act() && mate.compatible_magazine(weapon).is_some()
            })
            .map(|(i, mate)| (i, mate.position.distance(self.position)))
            .min_by(|a, b| a.1.total_cmp(&b.1))
    }

    pub fn can_leadership(&self) -> bool {
        match self.status {
            Status::Operational | Status::Stunned(_) => true,
            Status::Dead => false,
        }
    }

    pub fn can_follow_orders(&self) -> bool {
        match self.status {
            Status::Operational | Status::Stunned(_) => true,
            Status::Dead => false,
        }
    }

    pub fn can_receive_proximity(&self) -> bool {
        match self.status {
            Status::Operational | Status::Stunned(_) => true,
            Status::Dead => false,
        }
    }

    pub fn can_lov(&self) -> bool {
        match self.status {
            Status::Operational | Status::Stunned(_) => true,
            Status::Dead => false,
        }
    }

    /// True if compute lov on it (when dead or incapacitated, false)
    pub fn is_lov_target(&self) -> bool {
        match self.status {
            Status::Operational | Status::Stunned(_) => true,
            Status::Dead => false,
        }
    }

    /// True if consider it as solid (when dead or incapacitated, false)
    pub fn is_solid(&self) -> bool {
        match self.status {
            Status::Operational | Status::Stunned(_) => true,
            Status::Dead => false,
        }
    }

    pub fn is_always_visible(&self) -> bool {
        match self.status {
            Status::Operational | Status::Stunned(_) => false,
            Status::Dead => true, // Dead are always displayed at screen
        }
    }

    pub fn xp_inaccuracy(&self, _w: &WorldConfig) -> Inaccuracy {
        // TODO
        Inaccuracy::ZERO
    }

    pub fn suppress_inaccuracy(&self, w: &WorldConfig) -> Inaccuracy {
        w.suppress_inaccuracy() * self.suppress.normalize()
    }

    /// Fire spread factors of this individual firing with `weapon` (sum them for the spread, see
    /// [`oc_root::inaccuracy::spread`]). Target opacity is not part of it: it makes an aim error
    /// instead.
    pub fn inaccuracy_factors(
        &self,
        w: &WorldConfig,
        weapon: &oc_mod::weapons::IndexedWeapon,
    ) -> Vec<(FactorKind, Inaccuracy)> {
        vec![
            (FactorKind::Base, w.base_inaccuracy()),
            (FactorKind::Experience, self.xp_inaccuracy(w)),
            (FactorKind::Gesture, self.gesture.inaccuracy(w)),
            (FactorKind::Weapon, weapon.inaccuracy(w)),
            (FactorKind::Suppression, self.suppress_inaccuracy(w)),
        ]
    }

    /// Position from where the individual weapon fires
    pub fn weapon_point(&self, w: &WorldConfig) -> WorldVec3 {
        self.position.add_z(self.gesture.body.weapon_z().pixels(w))
    }

    /// Position aimed by who fires on this individual
    pub fn aim_point(&self, w: &WorldConfig) -> WorldVec3 {
        self.position.add_z(self.gesture.body.target_z().pixels(w))
    }

    /// Compute carried weight: base kit, weapons (with their filled magazine, proportionally to
    /// its remaining rounds) and magazines. Grenades are not counted.
    pub fn compute_carried(&self, w: &WorldConfig, mod_: &Mod) -> Grams {
        let weapons: Grams = [
            &self.weapons.primary,
            &self.weapons.anti_tank,
            &self.weapons.support,
        ]
        .into_iter()
        .flatten()
        .map(|weapon| {
            let filled = weapon
                .filled
                .map(|(magazine, _)| {
                    let magazine = mod_.magazine(magazine);
                    let capacity = magazine.capacity().max(1) as f32;
                    magazine.weight() * (weapon.filled_count as f32 / capacity)
                })
                .unwrap_or(Grams::ZERO);
            mod_.weapon(weapon.i).weight() + filled
        })
        .sum();
        let magazines: Grams = self
            .magazines
            .iter()
            .map(|magazine| mod_.magazine(*magazine).weight())
            .sum();

        w.individual_kit_weight() + weapons + magazines
    }

    /// Fatigue after an individual tick, according to current body gesture (movement) and
    /// carried weight. Rates are per second and scaled by the tick period, so the result doesn't
    /// depend on the tick rate.
    pub fn next_fatigue(&self, w: &WorldConfig) -> Fatigue {
        let elapsed = w.individual_tick_elapsed();
        let increase = self.gesture.body.fatigue(w).over(elapsed)
            * (1.0 + self.carried.kilograms() * w.fatigue_weight_factor());
        self.fatigue
            .tick(increase, w.fatigue_recovery().over(elapsed))
    }

    pub fn fatigue_state(&self) -> FatigueState {
        self.fatigue.state()
    }

    /// Movement speed factor implied by fatigue (`1.0` when rested)
    pub fn fatigue_speed_factor(&self, w: &WorldConfig) -> f32 {
        (1.0 - self.fatigue.0 * w.fatigue_speed_factor()).max(0.0)
    }

    /// Reloading duration factor implied by fatigue (`1.0` when rested)
    pub fn fatigue_reload_factor(&self, w: &WorldConfig) -> f32 {
        1.0 + self.fatigue.0 * w.fatigue_reload_factor()
    }

    /// Aiming duration factor implied by fatigue (`1.0` when rested)
    pub fn fatigue_aim_factor(&self, w: &WorldConfig) -> f32 {
        1.0 + self.fatigue.0 * w.fatigue_aim_factor()
    }

    pub fn action_hud_label(&self) -> &str {
        match self.behavior {
            Behavior::Idle(_) => "Idle",
            Behavior::Walk(_, None) => "Walk",
            Behavior::Run(_, None) => "Run",
            Behavior::Crawl(_, None) => "Crawl",
            Behavior::Walk(_, Some(_)) => match self.gesture.hands {
                HandsGesture::Idle => "Walk (fire)",
                HandsGesture::Reloading(_) => "Walk (reloading)",
                HandsGesture::Aiming(_) => "Walk (aiming)",
                HandsGesture::SettingUp(_) => "Walk (setting up)",
            },
            Behavior::Run(_, Some(_)) => match self.gesture.hands {
                HandsGesture::Idle => "Run (fire)",
                HandsGesture::Reloading(_) => "Run (reloading)",
                HandsGesture::Aiming(_) => "Run (aiming)",
                HandsGesture::SettingUp(_) => "Run (setting up)",
            },
            Behavior::Crawl(_, Some(_)) => match self.gesture.hands {
                HandsGesture::Idle => "Crawl (fire)",
                HandsGesture::Reloading(_) => "Crawl (reloading)",
                HandsGesture::Aiming(_) => "Crawl (aiming)",
                HandsGesture::SettingUp(_) => "Crawl (setting up)",
            },
            Behavior::Defend(_) => "Defend",
            Behavior::Hide(_) => "Hide",
            Behavior::Engage(_) => match self.gesture.hands {
                HandsGesture::Idle => "Engage",
                HandsGesture::Reloading(_) => "Reloading",
                HandsGesture::Aiming(_) => "Aiming",
                HandsGesture::SettingUp(_) => "Setting up",
            },
            Behavior::Suppress(_) => match self.gesture.hands {
                HandsGesture::Idle => "Suppress",
                HandsGesture::Reloading(_) => "Reloading",
                HandsGesture::Aiming(_) => "Aiming",
                HandsGesture::SettingUp(_) => "Setting up",
            },
            Behavior::Grenade(_) => match self.gesture.hands {
                HandsGesture::Idle => "Grenade",
                HandsGesture::Reloading(_) => "Reloading",
                HandsGesture::Aiming(_) => "Aiming",
                HandsGesture::SettingUp(_) => "Setting up",
            },
            Behavior::Mortar(_) => match self.gesture.hands {
                HandsGesture::Idle => "Mortar",
                HandsGesture::Reloading(_) => "Reloading",
                HandsGesture::Aiming(_) => "Aiming",
                HandsGesture::SettingUp(_) => "Setting up",
            },
            Behavior::Smoke(_) => match self.gesture.hands {
                HandsGesture::Idle => "Smoke",
                HandsGesture::Reloading(_) => "Reloading",
                HandsGesture::Aiming(_) => "Aiming",
                HandsGesture::SettingUp(_) => "Setting up",
            },
        }
    }

    /// True if individual owns a weapon able to fire on vehicles (its ammunition and range are
    /// not considered here, as they require the mod)
    pub fn anti_vehicle(&self) -> bool {
        self.weapons.anti_tank.is_some()
    }

    /// True if individual can fire on `target`: individuals embarked in a vehicle are protected
    /// by it, they can only be targeted with an anti-vehicle weapon
    pub fn can_target(&self, target: &Individual) -> bool {
        !target.is_embarked() || self.anti_vehicle()
    }

    // FIXME: add other factors like suppress
    pub fn aim_factor(&self) -> f32 {
        1.0 + (1.0 - self.xp.f32())
    }

    // FIXME: add other factors like suppress
    pub fn reload_factor(&self) -> f32 {
        1.0 + (1.0 - self.xp.f32())
    }

    /// Maximum relative error when anticipating a moving target displacement: anticipated
    /// displacement is randomly in `[1 - error, 1 + error]` times the real one.
    /// [`ANTICIPATION_ERROR`] without experience, zero (perfect anticipation) with max experience.
    pub fn anticipation_error(&self) -> f32 {
        (1.0 - self.xp.f32()) * ANTICIPATION_ERROR
    }
}

impl Physic for Individual {
    fn position(&self, _: &WorldConfig) -> WorldVec3 {
        self.position
    }

    fn forces(&self, _: &WorldConfig) -> &Vec<Force> {
        &self.forces
    }

    fn volumes(
        &self,
        ref_: WorldVec3,
        _: bool,
        w: &WorldConfig,
        _mod_: &Mod,
    ) -> Vec<(Volume, Traversability, Direction)> {
        let direction = self.gesture.direction();
        let traversable = !self.is_solid();
        let cube = match self.gesture.body {
            BodyGesture::StandUp(_) | BodyGesture::Walking(_) | BodyGesture::Running(_) => {
                Volume::Cube {
                    x: 0.,
                    y: 0.,
                    z: 0.,
                    width: INDIVIDUAL_STAND_UP_VOLUME_WIDTH.pixels(w),
                    height: INDIVIDUAL_STAND_UP_VOLUME_HEIGHT.pixels(w),
                    depth: INDIVIDUAL_STAND_UP_VOLUME_DEPTH.pixels(w),
                }
                .with_ref(ref_)
            }
            BodyGesture::Crawling(_direction) | BodyGesture::Prone(_direction) => Volume::Cube {
                x: 0.,
                y: 0.,
                z: 0.,
                width: INDIVIDUAL_PRONE_VOLUME_WIDTH.pixels(w),
                height: INDIVIDUAL_PRONE_VOLUME_HEIGHT.pixels(w),
                depth: INDIVIDUAL_PRONE_VOLUME_DEPTH.pixels(w),
            }
            .with_ref(ref_),
        };
        vec![(
            cube,
            Traversability {
                individual: true, // TODO: prevent individual collisions ? Will need enhance physic model ...
                vehicle: true,
                projectile: traversable,
            },
            direction,
        )]
    }

    fn ignore_side(&self) -> IgnoreSide {
        IgnoreSide::None
    }

    fn side(&self) -> Option<Side> {
        Some(self.side)
    }

    fn receive_proximity(&self) -> bool {
        self.can_receive_proximity()
    }

    fn ignore_underground(&self) -> bool {
        true
    }

    fn receive_z(&self) -> bool {
        true
    }

    fn want_stop(&self) -> Option<(WorldVec2, f32)> {
        self.intent
            .path()
            .and_then(|(_, p)| p.first())
            .map(|p| (*p, WANT_STOP_TOLERANCE))
    }
}

impl UpdatePhysic for Individual {
    fn set_position(&mut self, value: WorldVec3) {
        self.position = value;
    }

    fn push_force(&mut self, value: Force) {
        self.forces.push(value)
    }

    fn remove_force(&mut self, value: &Force) {
        self.forces.retain(|f| f != value)
    }
}

impl Geo for Individual {
    fn tile(&self) -> WorldTileIndex {
        self.tile
    }
}

impl UpdateGeo for Individual {
    fn set_tile(&mut self, value: WorldTileIndex) {
        self.tile = value;
    }
}

impl Material for Individual {
    fn kind(&self) -> Option<MaterialKind> {
        Some(MaterialKind::Individual)
    }
}

impl<'a> WithIds<IndividualIndex, &'a Individual> for &'a [Individual] {
    fn with_ids(&self) -> Vec<(IndividualIndex, &'a Individual)> {
        self.iter()
            .enumerate()
            .map(|(i, individual)| (i.into(), individual))
            .collect()
    }
}

#[oc_derive::archivable]
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Status {
    Operational,
    // FIXME: will lost/not apply real status
    Stunned(Stun),
    Dead,
}

impl Status {
    pub fn can_step(&self) -> bool {
        match self {
            Status::Operational | Status::Stunned(_) => true,
            Status::Dead => false,
        }
    }

    pub fn is_target(&self) -> bool {
        match self {
            Status::Operational | Status::Stunned(_) => true,
            Status::Dead => false,
        }
    }

    pub fn hud_label(&self) -> &str {
        match self {
            Status::Operational => "Operational",
            Status::Stunned(_) => "Stunned",
            Status::Dead => "Dead",
        }
    }

    pub fn is_dead(&self) -> bool {
        matches!(self, Self::Dead)
    }
}

#[oc_derive::archivable]
#[derive(Debug, Clone, PartialEq)]
pub struct Gesture {
    pub body: BodyGesture,
    pub hands: HandsGesture,
}

impl Gesture {
    pub fn body(gesture: BodyGesture) -> Self {
        Self {
            body: gesture,
            hands: HandsGesture::Idle,
        }
    }

    pub fn with_hands(mut self, value: HandsGesture) -> Self {
        self.hands = value;
        self
    }

    pub fn inaccuracy(&self, w: &WorldConfig) -> Inaccuracy {
        match self.body {
            BodyGesture::StandUp(_) => w.standup_inaccuracy(),
            BodyGesture::Walking(_) => w.walking_inaccuracy(),
            BodyGesture::Running(_) => w.running_inaccuracy(),
            BodyGesture::Crawling(_) => w.crawling_inaccuracy(),
            BodyGesture::Prone(_) => w.prone_inaccuracy(),
        }
    }
}

#[oc_derive::archivable]
#[derive(Debug, Clone, PartialEq)]
pub enum BodyGesture {
    StandUp(Direction),
    Walking(Direction),
    Running(Direction),
    Crawling(Direction),
    Prone(Direction),
}

impl BodyGesture {
    /// Aiming duration factor implied by body gesture (moving makes aim longer)
    pub fn aim_factor(&self, w: &WorldConfig) -> f32 {
        match self {
            BodyGesture::StandUp(_) | BodyGesture::Prone(_) => 1.0,
            BodyGesture::Walking(_) => w.walking_aim_factor(),
            BodyGesture::Running(_) => w.running_aim_factor(),
            BodyGesture::Crawling(_) => w.crawling_aim_factor(),
        }
    }

    /// Fatigue increase (before weight factor) implied by body gesture
    pub fn fatigue(&self, w: &WorldConfig) -> PerSeconds<f32> {
        match self {
            BodyGesture::StandUp(_) | BodyGesture::Prone(_) => PerSeconds(0.0),
            BodyGesture::Walking(_) => w.walking_fatigue(),
            BodyGesture::Running(_) => w.running_fatigue(),
            BodyGesture::Crawling(_) => w.crawling_fatigue(),
        }
    }

    /// Reloading duration factor implied by body gesture (moving makes reload longer)
    pub fn reload_factor(&self, w: &WorldConfig) -> f32 {
        match self {
            BodyGesture::StandUp(_) | BodyGesture::Prone(_) => 1.0,
            BodyGesture::Walking(_) => w.walking_reload_factor(),
            BodyGesture::Running(_) => w.running_reload_factor(),
            BodyGesture::Crawling(_) => w.crawling_reload_factor(),
        }
    }

    /// Meters (from ground) to consider as weapon height
    pub fn weapon_z(&self) -> Meters {
        match self {
            BodyGesture::StandUp(_) | BodyGesture::Walking(_) | BodyGesture::Running(_) => {
                WEAPON_Z_STANDUP
            }
            BodyGesture::Crawling(_) | BodyGesture::Prone(_) => WEAPON_Z_PRONE,
        }
    }

    /// Meters (from ground) to consider as target point
    pub fn target_z(&self) -> Meters {
        match self {
            BodyGesture::StandUp(_) | BodyGesture::Walking(_) | BodyGesture::Running(_) => {
                Meters(0.75)
            }
            BodyGesture::Crawling(_) | BodyGesture::Prone(_) => Meters(0.35),
        }
    }
}

#[oc_derive::archivable]
#[derive(Debug, Clone, PartialEq)]
pub enum HandsGesture {
    Idle,
    Reloading(Progress),
    Aiming(Progress),
    /// Setting a weapon up (mortar)
    SettingUp(Progress),
}

impl Gesture {
    #[cfg(feature = "bevy")]
    pub fn rotation(&self, v: V) -> bevy::prelude::Quat {
        let angle = self.direction().angle(v);
        bevy::prelude::Quat::from_rotation_z(angle.0)
    }

    pub fn direction(&self) -> Direction {
        match self.body {
            BodyGesture::StandUp(direction)
            | BodyGesture::Walking(direction)
            | BodyGesture::Running(direction)
            | BodyGesture::Crawling(direction)
            | BodyGesture::Prone(direction) => direction,
        }
    }
}

#[oc_derive::archivable]
#[derive(Debug, PartialEq, Constructor, Clone, Default)]
pub struct Weapons {
    pub primary: Option<Weapon>,
    pub anti_tank: Option<Weapon>,
    /// Crew served weapon (mortar)
    pub support: Option<Weapon>,
    pub grenades: Vec<GrenadeIndex>,
}

impl Weapons {
    pub fn get(&self, kind: &WeaponKind) -> Option<&Weapon> {
        match kind {
            WeaponKind::Primary => self.primary.as_ref(),
            WeaponKind::AntiTank => self.anti_tank.as_ref(),
            WeaponKind::Support => self.support.as_ref(),
        }
    }

    pub fn get_mut(&mut self, kind: &WeaponKind) -> Option<&mut Weapon> {
        match kind {
            WeaponKind::Primary => self.primary.as_mut(),
            WeaponKind::AntiTank => self.anti_tank.as_mut(),
            WeaponKind::Support => self.support.as_mut(),
        }
    }
}

#[oc_derive::archivable]
#[derive(Debug, PartialEq, Clone)]
pub struct Weapon {
    pub i: WeaponIndex,
    pub filled: Option<(MagazineIndex, AmmunitionIndex)>, // TODO: probably rethink arch for weapon without magazine
    pub filled_count: u16,
    /// Weapon is set up and ready to fire (weapons requiring a setup, like mortars)
    pub deployed: bool,
    /// Setup progress (until `deployed`). Kept on the weapon (not in hands gesture) to survive
    /// behavior changes which don't move the individual.
    pub setup: Progress,
}

impl Weapon {
    pub fn new(
        i: WeaponIndex,
        filled: Option<(MagazineIndex, AmmunitionIndex)>,
        filled_count: u16,
    ) -> Self {
        Self {
            i,
            filled,
            filled_count,
            deployed: false,
            setup: Progress::ZERO,
        }
    }

    /// Consume `rounds` from filled magazine (less if there are not enough) and return the
    /// consumed count. Weapon is no more filled when its magazine is empty.
    pub fn consume(&mut self, rounds: u16) -> u16 {
        let consumed = rounds.min(self.filled_count);
        self.filled_count -= consumed;
        if self.filled_count == 0 {
            self.filled = None;
        }
        consumed
    }
}

#[oc_derive::archivable]
#[derive(Debug, PartialEq, Clone)]
pub enum WeaponKind {
    Primary,
    AntiTank,
    Support,
}

#[oc_derive::archivable]
#[derive(Debug, PartialEq, Clone)]
pub struct Xp(pub f32);

impl Xp {
    pub const MAX: Xp = Xp(255.0);
    pub const AVERAGE: Xp = Xp(128.0);

    pub fn f32(&self) -> f32 {
        self.0 / Self::MAX.0
    }
}

#[cfg(test)]
mod test {
    use std::time::Duration;

    use oc_root::utils::Frequency;

    use super::*;

    fn individual_with_xp(xp: f32) -> Individual {
        let w = WorldConfig::new(1000, 1000);
        Individual::fresh(&w, Side::A, WorldVec3::new(10., 10., 0.)).with_xp(Xp(xp))
    }

    fn filled_weapon(count: u16) -> Weapon {
        let filled = Some((MagazineIndex(0), AmmunitionIndex(0)));
        Weapon::new(WeaponIndex(0), filled, count)
    }

    fn individual_with_body(body: BodyGesture) -> Individual {
        let w = WorldConfig::new(1000, 1000);
        Individual::fresh(&w, Side::A, WorldVec3::new(10., 10., 0.))
            .with_gesture(Gesture::body(body))
            .with_carried(Grams(24_000))
            .with_fatigue(Fatigue(0.5))
    }

    #[test]
    fn running_tires_more_than_crawling_which_tires_more_than_walking() {
        let w = WorldConfig::new(1000, 1000);
        let d = Direction::default();
        let walk = individual_with_body(BodyGesture::Walking(d)).next_fatigue(&w);
        let crawl = individual_with_body(BodyGesture::Crawling(d)).next_fatigue(&w);
        let run = individual_with_body(BodyGesture::Running(d)).next_fatigue(&w);
        assert!(walk < crawl, "{walk:?} {crawl:?}");
        assert!(crawl < run, "{crawl:?} {run:?}");
    }

    #[test]
    fn resting_recovers_fatigue() {
        let w = WorldConfig::new(1000, 1000);
        let fatigue =
            individual_with_body(BodyGesture::StandUp(Direction::default())).next_fatigue(&w);
        assert!(fatigue < Fatigue(0.5));
    }

    #[test]
    fn fatigue_does_not_depend_on_tick_rate() {
        let one_hz = WorldConfig::new(1000, 1000)
            .with_individual_tick(Frequency::each(Duration::from_secs(1)));
        let four_hz = one_hz
            .clone()
            .with_individual_tick(Frequency::each(Duration::from_millis(250)));

        for body in [
            BodyGesture::Running(Direction::default()),
            BodyGesture::StandUp(Direction::default()),
        ] {
            let once = individual_with_body(body.clone()).next_fatigue(&one_hz);
            let mut four_times = individual_with_body(body);
            for _ in 0..4 {
                four_times = four_times
                    .clone()
                    .with_fatigue(four_times.next_fatigue(&four_hz));
            }
            assert!(
                (once.0 - four_times.fatigue.0).abs() < 1e-5,
                "{once:?} {:?}",
                four_times.fatigue
            );
        }
    }

    #[test]
    fn heavier_load_tires_more() {
        let w = WorldConfig::new(1000, 1000);
        let running = individual_with_body(BodyGesture::Running(Direction::default()));
        let light = running.clone().with_carried(Grams(10_000)).next_fatigue(&w);
        let heavy = running.with_carried(Grams(40_000)).next_fatigue(&w);
        assert!(light < heavy);
    }

    #[test]
    fn fatigue_slows_and_lengthens_actions() {
        let w = WorldConfig::new(1000, 1000);
        let rested = individual_with_body(BodyGesture::StandUp(Direction::default()))
            .with_fatigue(Fatigue::ZERO);
        let tired = rested.clone().with_fatigue(Fatigue(1.0));
        assert_eq!(rested.fatigue_speed_factor(&w), 1.0);
        assert_eq!(rested.fatigue_aim_factor(&w), 1.0);
        assert_eq!(rested.fatigue_reload_factor(&w), 1.0);
        assert!(tired.fatigue_speed_factor(&w) < 1.0);
        assert!(tired.fatigue_aim_factor(&w) > 1.0);
        assert!(tired.fatigue_reload_factor(&w) > 1.0);
    }

    #[test]
    fn consume_burst_rounds() {
        let mut weapon = filled_weapon(10);

        assert_eq!(weapon.consume(3), 3);
        assert_eq!(weapon.filled_count, 7);
        assert!(weapon.filled.is_some());
    }

    #[test]
    fn consume_no_more_than_filled() {
        let mut weapon = filled_weapon(2);

        assert_eq!(weapon.consume(6), 2);
        assert_eq!(weapon.filled_count, 0);
        assert!(weapon.filled.is_none());
    }

    #[test]
    fn aim_factor_is_two_without_xp() {
        assert_eq!(individual_with_xp(0.0).aim_factor(), 2.0);
    }

    #[test]
    fn aim_factor_is_one_with_max_xp() {
        assert_eq!(individual_with_xp(255.0).aim_factor(), 1.0);
    }

    #[test]
    fn aim_factor_average_xp_is_about_one_and_a_half() {
        let factor = individual_with_xp(Xp::AVERAGE.0).aim_factor();
        assert!((factor - 1.5).abs() < 0.01, "got {factor}");
    }

    #[test]
    fn aim_factor_decreases_as_xp_increases() {
        assert!(individual_with_xp(200.0).aim_factor() < individual_with_xp(50.0).aim_factor());
    }

    #[test]
    fn anticipation_error_is_max_without_xp() {
        assert_eq!(
            individual_with_xp(0.0).anticipation_error(),
            ANTICIPATION_ERROR
        );
    }

    #[test]
    fn anticipation_is_perfect_with_max_xp() {
        assert_eq!(individual_with_xp(255.0).anticipation_error(), 0.0);
    }

    #[test]
    fn anticipation_error_decreases_as_xp_increases() {
        assert!(
            individual_with_xp(200.0).anticipation_error()
                < individual_with_xp(50.0).anticipation_error()
        );
    }

    #[test]
    fn carried_includes_support_weapon() {
        let w = WorldConfig::new(1000, 1000);
        let path = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../mods/tests1");
        let mod_ = Mod::load(&path, None).unwrap();
        let mortar = mod_.weapon_from_name("Mortar1").unwrap().index();
        let without = Individual::fresh(&w, Side::A, WorldVec3::new(10., 10., 0.));
        let mut with = without.clone();
        with.weapons.support = Some(Weapon::new(mortar, None, 0));

        assert_eq!(
            with.compute_carried(&w, &mod_).0 - without.compute_carried(&w, &mod_).0,
            2000
        );
    }
}
