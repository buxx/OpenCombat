// derive_more::Constructor triggers a false positive
#![allow(clippy::redundant_field_names)]

#[cfg(feature = "debug")]
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::Duration;

#[cfg(feature = "bevy")]
use bevy::prelude::*;

use getset::{CopyGetters, Getters, WithSetters};

use crate::{
    behavior::{Stun, Suppress},
    inaccuracy::Inaccuracy,
    opacity::CumulatedOpacity,
    physics::{Grams, Meters, MetersSeconds, PerSeconds, Seconds},
    utils::Frequency,
};

pub mod alter;
pub mod battle;
pub mod behavior;
pub mod cache;
pub mod craters;
pub mod end;
pub mod explosion;
pub mod files;
pub mod format;
pub mod geo;
pub mod identity;
pub mod ids;
pub mod inaccuracy;
pub mod live;
pub mod material;
pub mod opacity;
pub mod physics;
pub mod side;
pub mod sprites;
pub mod static_;
pub mod utils;
pub mod uuids;
pub mod y;

pub const HUD_MINIMAP_SIZE: u32 = 400;
/// Width and height, in tiles, of a world region (border regions are smaller). Fixed: map
/// folders hold their background already cut in chunks of this size.
pub const REGION_SIZE: u64 = 1000;
#[cfg(feature = "debug")]
static SPEED_RAW: AtomicU32 = AtomicU32::new(10); // Will be divided by ten

pub const DEFAULT_FIGHT_DURATION: Duration = Duration::from_secs(15 * 60);
pub const DEFAULT_INTERIOR_PENETRATION_PROTECT: f32 = 0.2;
pub const DEFAULT_INTERIOR_DESTRUCTION_RESISTANCE: f32 = 0.15;
pub const DEFAULT_DECOR_DESTRUCTION_RESISTANCE: f32 = 0.5;
/// Interior floors count (occupants are at the last one)
pub const DEFAULT_INTERIOR_FLOORS: u8 = 1;
/// Interior floor height
pub const DEFAULT_INTERIOR_FLOOR_HEIGHT: Meters = Meters(3.0);

/// Salts given to `WorldTileIndex::pick`/`seeded` so each feature gets an uncorrelated
/// pseudo-random value for the same tile
pub const TILE_SALT_ROTATION: u64 = 0;
pub const TILE_SALT_ALTER_SPRITE: u64 = 1;
pub const TILE_SALT_INTERIOR_DESTRUCTION: u64 = 2;

/// Name of the official default mod
pub const DEFAULT_MOD: &str = "std1";

pub const SPAWN_ZONE_NONE_OPACITY: f32 = 0.75;
pub const SPAWN_ZONE_ENEMY_OPACITY: f32 = 0.95;

pub const WEAPON_Z_STANDUP: Meters = Meters(1.5);
pub const WEAPON_Z_PRONE: Meters = Meters(0.70);

// Fatigue defaults (per second of game time). See `WorldConfig` fields documentation.
// Running tires quickly (more under heavy load), walking with a normal load is about neutral,
// resting recovers. With kit + rifle (~24kg), weight factor is ~1.5: a rifleman becomes
// fatigued after ~35s of running (~100m) and exhausted after ~55s. Exhausted individual is
// rested in ~4 minutes.
pub const WALKING_FATIGUE: PerSeconds<f32> = PerSeconds(0.0025);
pub const RUNNING_FATIGUE: PerSeconds<f32> = PerSeconds(0.012);
pub const CRAWLING_FATIGUE: PerSeconds<f32> = PerSeconds(0.006);
pub const INDIVIDUAL_KIT_WEIGHT: Grams = Grams(18_000);
pub const FATIGUE_WEIGHT_FACTOR: f32 = 0.02;
pub const FATIGUE_RECOVERY: PerSeconds<f32> = PerSeconds(0.004);
pub const FATIGUE_SPEED_FACTOR: f32 = 0.4;
pub const FATIGUE_RELOAD_FACTOR: f32 = 0.5;
pub const FATIGUE_AIM_FACTOR: f32 = 0.75;
pub const VEHICLE_STRUCTURE_DAMAGE_DIVISOR: f32 = 3.0;

#[oc_derive::archivable]
#[derive(Debug, Clone, PartialEq, WithSetters, Getters, CopyGetters)]
pub struct WorldConfig {
    #[getset(get_copy = "pub")]
    world_width: u64,
    #[getset(get_copy = "pub")]
    world_height: u64,
    #[getset(get_copy = "pub")]
    region_width: u64,
    #[getset(get_copy = "pub")]
    region_height: u64,
    #[getset(get_copy = "pub")]
    tiles_count: u64,
    #[getset(get_copy = "pub")]
    regions_count: u64,
    #[getset(get_copy = "pub")]
    regions_width: u64,
    #[getset(get_copy = "pub")]
    regions_height: u64,
    #[getset(get_copy = "pub")]
    world_width_pixels: u64,
    #[getset(get_copy = "pub")]
    world_height_pixels: u64,
    #[getset(get_copy = "pub")]
    region_width_pixels: u64,
    #[getset(get_copy = "pub")]
    region_height_pixels: u64,
    #[getset(set_with = "pub")]
    speed: f32,
    #[getset(set_with = "pub")]
    individual_tick: Frequency,
    #[getset(set_with = "pub")]
    visibilities_tick: Frequency,
    #[getset(set_with = "pub")]
    squad_tick: Frequency,
    #[getset(set_with = "pub")]
    physics_tick: Frequency,
    #[getset(set_with = "pub")]
    scheduler_tick: Frequency,
    #[getset(set_with = "pub")]
    interiors_tick: Frequency, // TODO: Only for GUI, maybe move it in gui
    /// Frequency of individuals carried weight computing (not computed on demand, for performances)
    #[getset(set_with = "pub")]
    encumbrance_tick: Frequency,
    #[getset(get_copy = "pub", set_with = "pub")]
    geo_pixels_per_meters: f32,
    #[getset(get_copy = "pub", set_with = "pub")]
    geo_pixels_per_tile: u64,
    #[getset(get_copy = "pub", set_with = "pub")]
    geo_meters_per_z: Meters,
    #[getset(get_copy = "pub", set_with = "pub")]
    minimap_width_pixels: u64,
    #[getset(get_copy = "pub", set_with = "pub")]
    minimap_height_pixels: u64,
    #[getset(set_with = "pub")]
    formation_tiles_between_positions: u64,
    /// Tile radius around a formation position where deployment looks for the best opacity tile
    #[getset(set_with = "pub")]
    formation_tiles_radius_placement: u64,
    #[getset(set_with = "pub")]
    individual_visibility_until: CumulatedOpacity,
    /// Individuals and vehicles farther than this distance from a watcher are never visible to it
    #[getset(set_with = "pub")]
    visibility_max_distance: Meters,
    /// Opacity removed when individual shot recently (see `shoot_visibility_duration`)
    #[getset(set_with = "pub")]
    shoot_visibility_bonus: CumulatedOpacity,
    /// Duration (world time) after a shot during which `shoot_visibility_bonus` applies
    #[getset(set_with = "pub")]
    shoot_visibility_duration: Duration,
    /// Inaccuracy start value
    #[getset(set_with = "pub")]
    base_inaccuracy: Inaccuracy,
    /// Inaccuracy value for 100% suppressed (50% suppressed will by 50% of this value)
    #[getset(set_with = "pub")]
    suppress_inaccuracy: Inaccuracy,
    #[getset(set_with = "pub")]
    standup_inaccuracy: Inaccuracy,
    #[getset(set_with = "pub")]
    walking_inaccuracy: Inaccuracy,
    #[getset(set_with = "pub")]
    running_inaccuracy: Inaccuracy,
    #[getset(set_with = "pub")]
    crawling_inaccuracy: Inaccuracy,
    #[getset(set_with = "pub")]
    prone_inaccuracy: Inaccuracy,
    /// Inaccuracy value of a vehicle gun fired while the vehicle is moving
    #[getset(set_with = "pub")]
    vehicle_moving_inaccuracy: Inaccuracy,
    /// Aim error radius (meters) per opaque meter on the line of fire: a shooter who doesn't see
    /// its target well aims at a perceived target, chosen around the real one (see
    /// `oc_projectile::fire::perceived_target`). Opaque meters are accumulated by line of fire
    /// section (`section length * section cumulated opacity`, see
    /// [`opacity::FireOpacity`]): an obstacle near the shooter hides more than one near the
    /// target. It does not change the fire spread (dispersion).
    #[getset(set_with = "pub")]
    opacity_aim_error: f32,
    /// Mortar bomb scatter radius added by 1.0 of opacity between the observer (squad leader)
    /// and the target (see `oc_world_server::individual::mortar::mortar_scatter_radius`)
    #[getset(set_with = "pub")]
    mortar_scatter_opacity: Meters,
    /// Observer opacity above this value doesn't increase mortar bomb scatter anymore
    #[getset(set_with = "pub")]
    mortar_opacity_cap: f32,
    /// When a deviated shot is aimed under the ground at target, it is aimed at the ground around
    /// the target, at a depth (along the line of fire) up to this factor of the deviation radius
    /// (see `oc_projectile::fire::aim_with_inaccuracy`)
    #[getset(set_with = "pub")]
    inaccuracy_depth_factor: f32,
    /// Factor applied to the width (lateral part) of fire deviation discs, fire spread and aim
    /// error (see `oc_projectile::fire::deviated_aim`): > 1.0 makes them wider than high, < 1.0
    /// higher than wide. The height is not changed.
    #[getset(set_with = "pub")]
    inaccuracy_lateral_factor: f32,
    /// Muzzle climb (degrees) by round of a burst: the round `k` (0 for the first one) is aimed
    /// `k * burst_climb` above the (perceived) target, then deviated by the fire spread (see
    /// `oc_projectile::fire::fire_directions`). Only the first round keeps the full accuracy.
    #[getset(set_with = "pub")]
    burst_climb: Inaccuracy,
    /// Line of view/fire ignores every obstacle on tiles entered within this horizontal distance
    /// from its start. To prevent problems due to "square 3d" (when gunner is close to the edge)
    #[getset(set_with = "pub")]
    ignore_firsts_lov: Meters,
    /// To prevent problems due to "square 3d" (when gunner is close to the edge)
    #[getset(set_with = "pub")]
    ignore_firsts_physics_pixels: u8,
    /// Line of fire on an embarked target ignores every obstacle on tiles entered within this
    /// horizontal distance before the target
    #[getset(set_with = "pub")]
    ignore_lasts_fire_opacity: Meters,
    /// Consider individual proximity in this tile rayon
    #[getset(set_with = "pub")]
    proximity_individual_rayon: u64,
    /// When projectile near individual, increase individual suppress by this value at tick
    /// A proportional value of given distance will be used.
    #[getset(set_with = "pub")]
    proximity_projectile_fly_tick_increase_value: (Meters, Suppress),
    /// When projectile collision near individual, increase individual suppress by this value at tick
    /// A proportional value of given distance will be used.
    #[getset(set_with = "pub")]
    proximity_projectile_impact_tick_increase_value: (Meters, Suppress),
    /// Chance (0.0..=1.0) that a projectile impact plays a sound
    #[getset(set_with = "pub")]
    impact_sound_chance: f32,
    /// Factor applied to surfaces ricochet critical angle when the projectile is a shell (heavier
    /// and less deflected than a bullet)
    #[getset(set_with = "pub")]
    ricochet_shell_angle_factor: f32,
    /// Factor applied to surfaces ricochet chance when the projectile is a shell (a ricocheting
    /// shell doesn't explode)
    #[getset(set_with = "pub")]
    ricochet_shell_chance_factor: f32,
    /// Spatial audio scale (pixels to audio space units)
    #[getset(set_with = "pub")]
    audio_scale: f32,
    /// Individual suppress decrease
    #[getset(set_with = "pub")]
    suppress_recovery: PerSeconds<Suppress>,
    /// Stunned individual stun decrease
    #[getset(set_with = "pub")]
    stun_recovery: PerSeconds<Stun>,
    /// Stun value given to individuals caught by explosion stunned rayon
    #[getset(set_with = "pub")]
    explosion_stunned_value: Stun,
    /// Stun value given to vehicle crew when a shell explodes on the vehicle chassis without
    /// penetrating it (30 seconds with default `stun_recovery`)
    #[getset(set_with = "pub")]
    vehicle_crew_stunned_value: Stun,
    /// When a shell hits a vehicle without destroying it, the current penetration resistance of
    /// the hit side is reduced by the shell `penetration_force` divided by this value
    #[getset(set_with = "pub")]
    vehicle_structure_damage_divisor: f32,
    /// Individual with this or more suppress will hide (instead of make other things)
    individual_suppress_limit_hide: Suppress,
    /// Distance where hiding individual will not engage
    #[getset(set_with = "pub")]
    // TODO: When click hide order, permit use key (like Shift) to specify distance
    individual_hide_engage_distance: Meters,
    /// Distance under which an individual owning a frag grenade throws it on a visible enemy
    #[getset(set_with = "pub")]
    individual_grenade_enemy_distance: Meters,
    /// Distance under which an individual fights hand to hand the nearest visible enemy
    #[getset(set_with = "pub")]
    melee_distance: Meters,
    /// Chance (0.0..=1.0), at each individual tick, that an individual kills its hand to hand
    /// opponent when both have the same melee skill (see `melee_xp_factor`, `melee_fatigue_factor`)
    #[getset(set_with = "pub")]
    melee_kill_chance: f32,
    /// Melee skill is multiplied by `1.0 + (xp - average) * melee_xp_factor` (xp in 0.0..=1.0)
    #[getset(set_with = "pub")]
    melee_xp_factor: f32,
    /// Melee skill is multiplied by `1.0 - fatigue * melee_fatigue_factor`
    #[getset(set_with = "pub")]
    melee_fatigue_factor: f32,
    #[getset(set_with = "pub")]
    /// Distance where hiding opacity bonus is no more effective
    hide_opacity_bonus_ends: Meters,
    /// Hiding bonus factor for each meters between hided and watcher
    /// Computing is : hiding_opacity_bonus (or crawling_opacity_bonus) * hide_opacity_bonus_meter_factor
    /// for each meters.
    #[getset(set_with = "pub")]
    hide_opacity_bonus_meter_factor: f32,
    /// Tile distance to take into account to determine best tile opacity (and hide_opacity_bonus)
    #[getset(set_with = "pub")]
    tiles_radius_opacity_picking: u64,
    /// Tile distance, from a hit individual toward the projectile origin, in which tiles natures
    /// can save the individual from the projectile (best save is kept)
    #[getset(set_with = "pub")]
    tiles_radius_save: u64,
    /// Maximum distance at which a walking individual fires on a target it chose itself
    #[getset(set_with = "pub")]
    walk_fire_max_distance: Meters,
    /// destruction rayon factor to obtain crater size
    #[getset(set_with = "pub", get_copy = "pub")]
    crater_destruction_rayon_factor: f32,
    /// Maximum distance at which a running individual fires on a target it chose itself
    #[getset(set_with = "pub")]
    run_fire_max_distance: Meters,
    /// Maximum distance at which a crawling individual fires on a target it chose itself
    #[getset(set_with = "pub")]
    crawl_fire_max_distance: Meters,
    /// Aiming duration factor when walking
    #[getset(set_with = "pub")]
    walking_aim_factor: f32,
    /// Aiming duration factor when running
    #[getset(set_with = "pub")]
    running_aim_factor: f32,
    /// Aiming duration factor when crawling
    #[getset(set_with = "pub")]
    crawling_aim_factor: f32,
    /// Reloading duration factor when walking
    #[getset(set_with = "pub")]
    walking_reload_factor: f32,
    /// Reloading duration factor when running
    #[getset(set_with = "pub")]
    running_reload_factor: f32,
    /// Reloading duration factor when crawling
    #[getset(set_with = "pub")]
    crawling_reload_factor: f32,
    /// Fatigue increase when walking (before weight factor)
    #[getset(set_with = "pub")]
    walking_fatigue: PerSeconds<f32>,
    /// Fatigue increase when running (before weight factor)
    #[getset(set_with = "pub")]
    running_fatigue: PerSeconds<f32>,
    /// Fatigue increase when crawling (before weight factor)
    #[getset(set_with = "pub")]
    crawling_fatigue: PerSeconds<f32>,
    /// Weight of the base kit (uniform, pack, helmet, tools, etc) carried by each individual,
    /// added to its weapons and magazines weight (Close Combat uses 40 lb for each soldier)
    #[getset(set_with = "pub")]
    individual_kit_weight: Grams,
    /// Fatigue increase is multiplied by `1.0 + carried kilograms * fatigue_weight_factor`
    #[getset(set_with = "pub")]
    fatigue_weight_factor: f32,
    /// Fatigue decrease (always applied, so moving fatigue is `increase - recovery`)
    #[getset(set_with = "pub")]
    fatigue_recovery: PerSeconds<f32>,
    /// Movement speed is multiplied by `1.0 - fatigue * fatigue_speed_factor`
    #[getset(set_with = "pub")]
    fatigue_speed_factor: f32,
    /// Reloading duration is multiplied by `1.0 + fatigue * fatigue_reload_factor`
    #[getset(set_with = "pub")]
    fatigue_reload_factor: f32,
    /// Aiming duration is multiplied by `1.0 + fatigue * fatigue_aim_factor`
    #[getset(set_with = "pub")]
    fatigue_aim_factor: f32,
    #[getset(set_with = "pub")]
    walk_nominal_speed: MetersSeconds,
    #[getset(set_with = "pub")]
    run_nominal_speed: MetersSeconds,
    #[getset(set_with = "pub")]
    crawl_nominal_speed: MetersSeconds,
    #[getset(set_with = "pub")]
    fight_duration: Duration,
    /// Side morale (percent) under which the battle end
    #[getset(set_with = "pub")]
    morale_end_threshold: f32,
    /// Debug overrides (only effective with `debug` feature, see [`WorldConfig::debug_immortality`]
    /// and [`WorldConfig::debug_inaccuracy_spread`])
    debug: DebugOverrides,
}

/// Debug overrides, set by the GUI debug window (sent to server with `ToServer::DebugOverrides`)
#[oc_derive::archivable]
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct DebugOverrides {
    /// Forced inaccuracy spread (`None`: disabled)
    pub inaccuracy_spread: Option<Inaccuracy>,
    /// Individuals can't die
    pub immortality: bool,
}

impl WorldConfig {
    pub fn new(world_width: u64, world_height: u64) -> Self {
        let region_width = REGION_SIZE.min(world_width);
        let region_height = REGION_SIZE.min(world_height);

        let speed = 1.0;

        #[cfg(feature = "debug")]
        if let Ok(speed) = std::env::var("OC_SPEED")
            && let Ok(speed) = speed.parse::<f32>()
        {
            SPEED_RAW.store((speed * 10.) as u32, Ordering::Relaxed);
        }

        let individual_tick = Frequency::each(Duration::from_secs(1));
        let visibilities_tick = Frequency::each(Duration::from_secs(2));
        let squad_tick = Frequency::each(Duration::from_secs(5));
        let physics_tick = Frequency::each(Duration::from_millis(500));
        let scheduler_tick = Frequency::each(Duration::from_millis(5));
        let interiors_tick = Frequency::each(Duration::from_secs(2));
        let encumbrance_tick = Frequency::each(Duration::from_secs(5));
        let geo_pixels_per_meters: f32 = 5.;
        let geo_pixels_per_tile: u64 = geo_pixels_per_meters as u64;

        let tiles_count = world_width * world_height;
        // Rounded up: border regions are smaller when world isn't a multiple of region size
        let regions_width = world_width.div_ceil(region_width);
        let regions_height = world_height.div_ceil(region_height);
        let regions_count = regions_width * regions_height;
        let world_width_pixels = world_width * geo_pixels_per_tile;
        let world_height_pixels = world_height * geo_pixels_per_tile;
        let region_width_pixels = region_width * geo_pixels_per_tile;
        let region_height_pixels = region_height * geo_pixels_per_tile;
        let minimap_width_pixels: u64 = 2048;
        let minimap_height_pixels: u64 = 2048;
        let geo_meters_per_z = Meters(0.1);

        let formation_tiles_between_positions = 2;
        let formation_tiles_radius_placement = 2;
        let individual_visibility_until = CumulatedOpacity(0.6);
        let visibility_max_distance = Meters(1500.0);
        let shoot_visibility_bonus = CumulatedOpacity(0.3);
        let shoot_visibility_duration = Duration::from_secs(5);
        let base_inaccuracy = Inaccuracy(0.40);
        let suppress_inaccuracy = Inaccuracy(2.0);
        let standup_inaccuracy = Inaccuracy(0.1);
        let walking_inaccuracy = Inaccuracy(1.5);
        let running_inaccuracy = Inaccuracy(2.5);
        let crawling_inaccuracy = Inaccuracy(1.8);
        let prone_inaccuracy = Inaccuracy(0.0);
        let vehicle_moving_inaccuracy = Inaccuracy(1.0);
        let opacity_aim_error = 0.05;
        let mortar_scatter_opacity = Meters(10.0);
        let mortar_opacity_cap = 3.0;
        let inaccuracy_depth_factor = 15.0;
        let inaccuracy_lateral_factor = 3.0;
        let burst_climb = Inaccuracy(0.15);
        let meters_per_tile = geo_pixels_per_tile as f32 / geo_pixels_per_meters;
        let ignore_firsts_lov = Meters(5. * meters_per_tile);
        let ignore_firsts_physics_pixels = (geo_pixels_per_tile * 13).clamp(0, 255) as u8;
        let ignore_lasts_fire_opacity = Meters(4. * meters_per_tile);

        let proximity_individual_rayon = 4;
        let proximity_projectile_fly_tick_increase_value = (Meters(20.), Suppress(50.0));
        let proximity_projectile_impact_tick_increase_value = (Meters(30.), Suppress(100.0));
        let impact_sound_chance = 0.35;
        let ricochet_shell_angle_factor = 0.6;
        let ricochet_shell_chance_factor = 0.5;
        let audio_scale = 1. / 350.0;
        let suppress_recovery = PerSeconds(Suppress(20.0));
        let stun_recovery = PerSeconds(Stun(5.0));
        let explosion_stunned_value = Stun(255.0);
        let vehicle_crew_stunned_value = Stun(150.0);
        let vehicle_structure_damage_divisor = VEHICLE_STRUCTURE_DAMAGE_DIVISOR;
        let individual_suppress_limit_hide = Suppress(200.0);
        let individual_hide_engage_distance = Meters(40.0);
        let individual_grenade_enemy_distance = Meters(15.0);
        let melee_distance = Meters(4.0);
        let melee_kill_chance = 0.3;
        let melee_xp_factor = 1.5;
        let melee_fatigue_factor = 0.7;
        let hide_opacity_bonus_ends = Meters(10.);
        let hide_opacity_bonus_meter_factor = 0.005;
        let tiles_radius_opacity_picking = 1;
        let tiles_radius_save = 4;
        let crater_destruction_rayon_factor = 2.;

        let walk_fire_max_distance = Meters(100.0);
        let run_fire_max_distance = Meters(70.0);
        let crawl_fire_max_distance = Meters(50.0);
        let walking_aim_factor = 2.5;
        let running_aim_factor = 5.0;
        let crawling_aim_factor = 3.0;
        let walking_reload_factor = 1.5;
        let running_reload_factor = 3.0;
        let crawling_reload_factor = 2.5;

        let walking_fatigue = WALKING_FATIGUE;
        let running_fatigue = RUNNING_FATIGUE;
        let crawling_fatigue = CRAWLING_FATIGUE;
        let individual_kit_weight = INDIVIDUAL_KIT_WEIGHT;
        let fatigue_weight_factor = FATIGUE_WEIGHT_FACTOR;
        let fatigue_recovery = FATIGUE_RECOVERY;
        let fatigue_speed_factor = FATIGUE_SPEED_FACTOR;
        let fatigue_reload_factor = FATIGUE_RELOAD_FACTOR;
        let fatigue_aim_factor = FATIGUE_AIM_FACTOR;

        let walk_nominal_speed = MetersSeconds(1.2);
        let run_nominal_speed = MetersSeconds(2.7);
        let crawl_nominal_speed = MetersSeconds(0.50);
        let fight_duration = DEFAULT_FIGHT_DURATION;
        let morale_end_threshold = 20.;

        Self {
            world_width,
            world_height,
            region_width,
            region_height,
            tiles_count,
            regions_count,
            regions_width,
            regions_height,
            world_width_pixels,
            world_height_pixels,
            region_width_pixels,
            region_height_pixels,
            speed,
            individual_tick,
            visibilities_tick,
            squad_tick,
            physics_tick,
            scheduler_tick,
            interiors_tick,
            encumbrance_tick,
            geo_pixels_per_meters,
            geo_pixels_per_tile,
            geo_meters_per_z,
            minimap_width_pixels,
            minimap_height_pixels,
            formation_tiles_between_positions,
            formation_tiles_radius_placement,
            individual_visibility_until,
            visibility_max_distance,
            shoot_visibility_bonus,
            shoot_visibility_duration,
            base_inaccuracy,
            suppress_inaccuracy,
            standup_inaccuracy,
            walking_inaccuracy,
            running_inaccuracy,
            crawling_inaccuracy,
            prone_inaccuracy,
            vehicle_moving_inaccuracy,
            opacity_aim_error,
            mortar_scatter_opacity,
            mortar_opacity_cap,
            inaccuracy_depth_factor,
            inaccuracy_lateral_factor,
            burst_climb,
            ignore_firsts_lov,
            ignore_firsts_physics_pixels,
            ignore_lasts_fire_opacity,
            proximity_individual_rayon,
            proximity_projectile_fly_tick_increase_value,
            proximity_projectile_impact_tick_increase_value,
            impact_sound_chance,
            ricochet_shell_angle_factor,
            ricochet_shell_chance_factor,
            audio_scale,
            suppress_recovery,
            stun_recovery,
            explosion_stunned_value,
            vehicle_crew_stunned_value,
            vehicle_structure_damage_divisor,
            individual_suppress_limit_hide,
            individual_hide_engage_distance,
            individual_grenade_enemy_distance,
            melee_distance,
            melee_kill_chance,
            melee_xp_factor,
            melee_fatigue_factor,
            hide_opacity_bonus_ends,
            hide_opacity_bonus_meter_factor,
            tiles_radius_opacity_picking,
            tiles_radius_save,
            walk_fire_max_distance,
            crater_destruction_rayon_factor,
            run_fire_max_distance,
            crawl_fire_max_distance,
            walking_aim_factor,
            running_aim_factor,
            crawling_aim_factor,
            walking_reload_factor,
            running_reload_factor,
            crawling_reload_factor,
            walking_fatigue,
            running_fatigue,
            crawling_fatigue,
            individual_kit_weight,
            fatigue_weight_factor,
            fatigue_recovery,
            fatigue_speed_factor,
            fatigue_reload_factor,
            fatigue_aim_factor,
            walk_nominal_speed,
            run_nominal_speed,
            crawl_nominal_speed,
            fight_duration,
            morale_end_threshold,
            debug: DebugOverrides::default(),
        }
    }

    /// World size in pixels
    pub fn size_pixels(&self) -> glam::Vec2 {
        glam::Vec2::new(
            self.world_width_pixels as f32,
            self.world_height_pixels as f32,
        )
    }

    /// Convert a z level into pixels
    pub fn z_to_pixels(&self, z: u8) -> f32 {
        z as f32 * self.geo_meters_per_z.0 * self.geo_pixels_per_meters
    }

    pub fn speed(&self) -> f32 {
        #[cfg(feature = "debug")]
        return (SPEED_RAW.load(Ordering::Relaxed) as f32 / 10.).max(0.1);

        #[cfg(not(feature = "debug"))]
        self.speed
    }

    /// Override [`REGION_SIZE`] (tests). A map chunk must hold a whole number of regions.
    pub fn with_region_width(mut self, value: u64) -> Self {
        self.region_width = value;
        self.regions_width = self.world_width.div_ceil(self.region_width);
        self.regions_count = self.regions_width * self.regions_height;
        self.region_width_pixels = self.region_width * self.geo_pixels_per_tile;
        self
    }

    /// Override [`REGION_SIZE`] (tests). A map chunk must hold a whole number of regions.
    pub fn with_region_height(mut self, value: u64) -> Self {
        self.region_height = value;
        self.regions_height = self.world_height.div_ceil(self.region_height);
        self.regions_count = self.regions_width * self.regions_height;
        self.region_height_pixels = self.region_height * self.geo_pixels_per_tile;
        self
    }

    pub fn region_size(&self, x: u64, y: u64) -> (u64, u64) {
        let width = self
            .region_width
            .min(self.world_width.saturating_sub(x * self.region_width));
        let height = self
            .region_height
            .min(self.world_height.saturating_sub(y * self.region_height));
        (width, height)
    }

    pub fn region_size_pixels(&self, x: u64, y: u64) -> (u64, u64) {
        let (width, height) = self.region_size(x, y);
        (
            width * self.geo_pixels_per_tile,
            height * self.geo_pixels_per_tile,
        )
    }

    pub fn individual_tick(&self) -> Frequency {
        self.get(|w| w.individual_tick) * self.speed()
    }

    /// Game time elapsed between two individual ticks (not affected by game speed)
    pub fn individual_tick_elapsed(&self) -> Seconds {
        self.get(|w| w.individual_tick).period()
    }

    pub fn visibilities_tick(&self) -> Frequency {
        self.get(|w| w.visibilities_tick) * self.speed()
    }

    pub fn squad_tick(&self) -> Frequency {
        self.get(|w| w.squad_tick) * self.speed()
    }

    pub fn physics_tick(&self) -> Frequency {
        self.get(|w| w.physics_tick) * self.speed()
    }

    pub fn scheduler_tick(&self) -> Frequency {
        self.get(|w| w.scheduler_tick) * self.speed()
    }

    pub fn encumbrance_tick(&self) -> Frequency {
        self.get(|w| w.encumbrance_tick) * self.speed()
    }

    /// Forced inaccuracy spread (always `None` without `debug` feature). Not read from live
    /// config: overrides are owned by self (see [`WorldConfig::set_debug_overrides`])
    pub fn debug_inaccuracy_spread(&self) -> Option<Inaccuracy> {
        #[cfg(feature = "debug")]
        return self.debug.inaccuracy_spread;

        #[cfg(not(feature = "debug"))]
        None
    }

    /// Individuals can't die (always `false` without `debug` feature)
    pub fn debug_immortality(&self) -> bool {
        #[cfg(feature = "debug")]
        return self.debug.immortality;

        #[cfg(not(feature = "debug"))]
        false
    }

    #[cfg(feature = "debug")]
    pub fn debug_overrides(&self) -> DebugOverrides {
        self.debug
    }

    #[cfg(feature = "debug")]
    pub fn set_debug_overrides(&mut self, value: DebugOverrides) {
        self.debug = value;
    }

    #[cfg(feature = "debug")]
    pub fn with_debug_inaccuracy_spread(mut self, value: Option<Inaccuracy>) -> Self {
        self.debug.inaccuracy_spread = value;
        self
    }

    #[cfg(feature = "debug")]
    pub fn with_debug_immortality(mut self, value: bool) -> Self {
        self.debug.immortality = value;
        self
    }

    /// Live speed, multiplied by ten (see [`WorldConfig::set_speed`])
    #[cfg(feature = "debug")]
    pub fn speed_raw() -> u32 {
        SPEED_RAW.load(Ordering::Relaxed)
    }

    #[cfg(feature = "debug")]
    pub fn set_speed(value: u32) {
        SPEED_RAW.store(value, Ordering::Relaxed);
    }
}

pub trait Client: Clone + std::hash::Hash + Eq + std::fmt::Debug + Send + Sync + 'static {}
impl<T: Clone + std::hash::Hash + Eq + std::fmt::Debug + Send + Sync + 'static> Client for T {}

pub trait WcfgFrom<T>: Sized {
    fn from_(value: T, w: &WorldConfig) -> Self;
}

pub trait WcfgInto<T>: Sized {
    fn into_(self, w: &WorldConfig) -> T;
}

impl<T, U> WcfgInto<U> for T
where
    U: WcfgFrom<T>,
{
    fn into_(self, w: &WorldConfig) -> U {
        U::from_(self, w)
    }
}

#[cfg(feature = "bevy")]
#[derive(Debug, Resource, Deref, Default)]
pub struct Wcfg(pub Option<WorldConfig>);

#[cfg(test)]
mod tests {
    use glam::Vec2;
    use rstest::rstest;

    use super::*;

    #[rstest]
    #[case(10, 10)]
    #[case(20, 5)]
    fn world_config_size_pixels(#[case] width: u64, #[case] height: u64) {
        // Given
        let w = WorldConfig::new(width, height);

        // When
        let size = w.size_pixels();

        // Then
        assert_eq!(
            size,
            Vec2::new(
                w.world_width_pixels() as f32,
                w.world_height_pixels() as f32
            )
        );
    }

    #[rstest]
    #[case::multiple(1000, 1000, 100, 100, 10, 10)]
    #[case::not_multiple(1050, 1001, 100, 100, 11, 11)]
    #[case::taller_than_wide(694, 844, 1000, 1000, 1, 1)]
    #[case::wider_than_tall(250, 90, 100, 50, 3, 2)]
    fn world_config_regions_grid_rounds_up(
        #[case] world_width: u64,
        #[case] world_height: u64,
        #[case] region_width: u64,
        #[case] region_height: u64,
        #[case] regions_width: u64,
        #[case] regions_height: u64,
    ) {
        // When
        let w = WorldConfig::new(world_width, world_height)
            .with_region_width(region_width)
            .with_region_height(region_height);

        // Then
        assert_eq!(w.regions_width(), regions_width);
        assert_eq!(w.regions_height(), regions_height);
        assert_eq!(w.regions_count(), regions_width * regions_height);
    }

    #[test]
    fn world_config_regions_grid_rounds_up_from_new() {
        // When
        let w = WorldConfig::new(2500, 1200);

        // Then
        assert_eq!((w.regions_width(), w.regions_height()), (3, 2));
        assert_eq!(w.regions_count(), 6);
    }

    #[rstest]
    #[case::inner(0, 0, (100, 50))]
    #[case::last_column(2, 0, (50, 50))]
    #[case::last_row(0, 1, (100, 40))]
    #[case::corner(2, 1, (50, 40))]
    fn world_config_region_size(#[case] x: u64, #[case] y: u64, #[case] expected: (u64, u64)) {
        // Given
        let w = WorldConfig::new(250, 90)
            .with_geo_pixels_per_tile(5)
            .with_region_width(100)
            .with_region_height(50);

        // When
        let size = w.region_size(x, y);
        let size_pixels = w.region_size_pixels(x, y);

        // Then
        assert_eq!(size, expected);
        assert_eq!(size_pixels, (expected.0 * 5, expected.1 * 5));
    }

    #[test]
    fn world_config_region_sizes_cover_world() {
        // Given
        let w = WorldConfig::new(1050, 1001)
            .with_region_width(100)
            .with_region_height(100);

        // When
        let width: u64 = (0..w.regions_width()).map(|x| w.region_size(x, 0).0).sum();
        let height: u64 = (0..w.regions_height()).map(|y| w.region_size(0, y).1).sum();

        // Then
        assert_eq!((width, height), (w.world_width(), w.world_height()));
    }

    #[rstest]
    #[case(0, 0.)]
    #[case(10, 5.)]
    fn world_config_z_to_pixels(#[case] z: u8, #[case] expected: f32) {
        // Given
        let w = WorldConfig::new(10, 10);

        // When
        let pixels = w.z_to_pixels(z);

        // Then
        assert_eq!(pixels, expected);
    }

    #[test]
    fn world_config_debug_overrides_default() {
        // Given
        let w = WorldConfig::new(10, 10);

        // Then
        assert_eq!(w.debug_inaccuracy_spread(), None);
        assert!(!w.debug_immortality());
    }

    #[cfg(feature = "debug")]
    #[test]
    fn world_config_debug_overrides_set() {
        // Given
        let mut w = WorldConfig::new(10, 10);
        let overrides = DebugOverrides {
            inaccuracy_spread: Some(Inaccuracy(0.5)),
            immortality: true,
        };

        // When
        w.set_debug_overrides(overrides);

        // Then
        assert_eq!(w.debug_inaccuracy_spread(), Some(Inaccuracy(0.5)));
        assert!(w.debug_immortality());
        assert_eq!(w.debug_overrides(), overrides);
    }

    #[cfg(not(feature = "debug"))]
    #[test]
    fn world_config_debug_overrides_ignored_without_debug() {
        // Given
        let mut w = WorldConfig::new(10, 10);

        // When
        w.debug = DebugOverrides {
            inaccuracy_spread: Some(Inaccuracy(0.5)),
            immortality: true,
        };

        // Then
        assert_eq!(w.debug_inaccuracy_spread(), None);
        assert!(!w.debug_immortality());
    }
}
