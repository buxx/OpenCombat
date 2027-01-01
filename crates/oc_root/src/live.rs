#[cfg(feature = "debug")]
use std::sync::{
    RwLock,
    atomic::{AtomicBool, Ordering},
};
use std::time::Duration;

use crate::{
    WorldConfig,
    behavior::{Stun, Suppress},
    inaccuracy::Inaccuracy,
    opacity::CumulatedOpacity,
    physics::{Grams, Meters, MetersSeconds, PerSeconds},
    utils::Frequency,
};

#[cfg(feature = "debug")]
static LIVE_ALLOWED: AtomicBool = AtomicBool::new(false);
#[cfg(feature = "debug")]
static LIVE_ON: AtomicBool = AtomicBool::new(false);
#[cfg(feature = "debug")]
static LIVE: RwLock<Option<WorldConfig>> = RwLock::new(None);

/// Expose a value as editable numbers (`f(value, is_integer)`)
pub trait Tweak {
    fn tweak(&mut self, f: &mut dyn FnMut(&mut f64, bool));
}

macro_rules! tweak_number {
    ($($type_:ty: $integer:literal),*) => {$(
        impl Tweak for $type_ {
            fn tweak(&mut self, f: &mut dyn FnMut(&mut f64, bool)) {
                let mut value = *self as f64;
                f(&mut value, $integer);
                *self = value as $type_;
            }
        }
    )*};
}
tweak_number!(f32: false, u64: true, u32: true, u8: true);

macro_rules! tweak_newtype {
    ($($type_:ty),*) => {$(
        impl Tweak for $type_ {
            fn tweak(&mut self, f: &mut dyn FnMut(&mut f64, bool)) {
                self.0.tweak(f)
            }
        }
    )*};
}
tweak_newtype!(
    Grams,
    Meters,
    MetersSeconds,
    CumulatedOpacity,
    Inaccuracy,
    Suppress,
    Stun
);

impl<T: Tweak> Tweak for PerSeconds<T> {
    fn tweak(&mut self, f: &mut dyn FnMut(&mut f64, bool)) {
        self.0.tweak(f)
    }
}

impl<A: Tweak, B: Tweak> Tweak for (A, B) {
    fn tweak(&mut self, f: &mut dyn FnMut(&mut f64, bool)) {
        self.0.tweak(f);
        self.1.tweak(f);
    }
}

impl Tweak for Duration {
    fn tweak(&mut self, f: &mut dyn FnMut(&mut f64, bool)) {
        let mut seconds = self.as_secs_f64();
        f(&mut seconds, false);
        *self = Duration::from_secs_f64(seconds.max(0.));
    }
}

impl Tweak for Frequency {
    fn tweak(&mut self, f: &mut dyn FnMut(&mut f64, bool)) {
        let (mut hz, before) = (self.hz(), self.hz());
        hz.tweak(f);
        if hz != before {
            *self = Frequency::new(hz.max(0.001));
        }
    }
}

/// Generate live getters (`getters`) and the tweak visitor (`getters` and `custom` ones, which
/// have hand written getters using [`WorldConfig::get`])
macro_rules! live {
    (getters { $($name:ident: $type_:ty),* $(,)? } custom { $($custom:ident),* $(,)? }) => {
        impl WorldConfig {
            $(pub fn $name(&self) -> $type_ { self.get(|w| w.$name) })*

            /// Visit all live editable values
            pub fn tweak(&mut self, f: &mut dyn FnMut(&'static str, &mut dyn Tweak)) {
                $(f(stringify!($name), &mut self.$name);)*
                $(f(stringify!($custom), &mut self.$custom);)*
            }
        }
    };
}

live! {
    getters {
        interiors_tick: Frequency,
        formation_tiles_between_positions: u64,
        formation_tiles_radius_placement: u64,
        individual_visibility_until: CumulatedOpacity,
        visibility_max_distance: Meters,
        shoot_visibility_bonus: CumulatedOpacity,
        shoot_visibility_duration: Duration,
        base_inaccuracy: Inaccuracy,
        suppress_inaccuracy: Inaccuracy,
        standup_inaccuracy: Inaccuracy,
        walking_inaccuracy: Inaccuracy,
        running_inaccuracy: Inaccuracy,
        crawling_inaccuracy: Inaccuracy,
        prone_inaccuracy: Inaccuracy,
        vehicle_moving_inaccuracy: Inaccuracy,
        opacity_aim_error: f32,
        mortar_scatter_opacity: Meters,
        mortar_opacity_cap: f32,
        inaccuracy_depth_factor: f32,
        inaccuracy_lateral_factor: f32,
        burst_climb: Inaccuracy,
        ignore_firsts_lov: Meters,
        ignore_firsts_physics_pixels: u8,
        ignore_lasts_fire_opacity: Meters,
        proximity_individual_rayon: u64,
        proximity_projectile_fly_tick_increase_value: (Meters, Suppress),
        proximity_projectile_impact_tick_increase_value: (Meters, Suppress),
        impact_sound_chance: f32,
        ricochet_shell_angle_factor: f32,
        ricochet_shell_chance_factor: f32,
        audio_scale: f32,
        suppress_recovery: PerSeconds<Suppress>,
        stun_recovery: PerSeconds<Stun>,
        explosion_stunned_value: Stun,
        vehicle_crew_stunned_value: Stun,
        vehicle_structure_damage_divisor: f32,
        individual_suppress_limit_hide: Suppress,
        individual_hide_engage_distance: Meters,
        individual_grenade_enemy_distance: Meters,
        melee_distance: Meters,
        melee_kill_chance: f32,
        melee_xp_factor: f32,
        melee_fatigue_factor: f32,
        hide_opacity_bonus_ends: Meters,
        hide_opacity_bonus_meter_factor: f32,
        tiles_radius_opacity_picking: u64,
        tiles_radius_save: u64,
        walk_fire_max_distance: Meters,
        run_fire_max_distance: Meters,
        crawl_fire_max_distance: Meters,
        walking_aim_factor: f32,
        running_aim_factor: f32,
        crawling_aim_factor: f32,
        walking_reload_factor: f32,
        running_reload_factor: f32,
        crawling_reload_factor: f32,
        walking_fatigue: PerSeconds<f32>,
        running_fatigue: PerSeconds<f32>,
        crawling_fatigue: PerSeconds<f32>,
        individual_kit_weight: Grams,
        fatigue_weight_factor: f32,
        fatigue_recovery: PerSeconds<f32>,
        fatigue_speed_factor: f32,
        fatigue_reload_factor: f32,
        fatigue_aim_factor: f32,
        walk_nominal_speed: MetersSeconds,
        run_nominal_speed: MetersSeconds,
        crawl_nominal_speed: MetersSeconds,
        fight_duration: Duration,
        morale_end_threshold: f32,
    }
    custom { individual_tick, visibilities_tick, squad_tick, physics_tick, scheduler_tick, encumbrance_tick }
}

impl WorldConfig {
    /// Read a value from the live config (if any) or from self
    pub fn get<T>(&self, f: impl Fn(&Self) -> T) -> T {
        #[cfg(feature = "debug")]
        if LIVE_ON.load(Ordering::Relaxed)
            && let Some(live) = LIVE.read().expect("Assume lock").as_ref()
        {
            return f(live);
        }

        f(self)
    }

    /// Permit live config (must be called only when server is embedded)
    #[cfg(feature = "debug")]
    pub fn allow_live() {
        LIVE_ALLOWED.store(true, Ordering::Relaxed);
    }

    #[cfg(feature = "debug")]
    pub fn live_allowed() -> bool {
        LIVE_ALLOWED.load(Ordering::Relaxed)
    }

    /// Current live config, or self
    #[cfg(feature = "debug")]
    pub fn live(&self) -> Self {
        LIVE.read()
            .expect("Assume lock")
            .clone()
            .unwrap_or_else(|| self.clone())
    }

    /// Set (or remove) live config (ignored if not allowed)
    #[cfg(feature = "debug")]
    pub fn set_live(value: Option<Self>) {
        if Self::live_allowed() {
            LIVE_ON.store(value.is_some(), Ordering::Relaxed);
            *LIVE.write().expect("Assume lock") = value;
        }
    }
}
