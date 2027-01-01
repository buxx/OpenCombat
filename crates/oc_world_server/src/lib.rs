// derive_more::Constructor triggers a false positive
#![allow(clippy::redundant_field_names)]

/// Measure the rest of the enclosing block as a [`perf::Section`] (only with `perfs` feature)
macro_rules! perf_section {
    ($name:ident) => {
        #[cfg(feature = "perfs")]
        let _perf_section = $crate::perf::Guard::new($crate::perf::Section::$name);
    };
}

/// Measure an expression as a [`perf::Section`] (only with `perfs` feature)
macro_rules! perf_measure {
    ($name:ident, $expr:expr) => {{
        perf_section!($name);
        $expr
    }};
}

pub mod ai;
pub mod args;
#[cfg(feature = "battle_instrument")]
pub mod battle_log;
pub mod bridge;
pub mod cache;
pub mod config;
pub mod end;
pub mod generate;
pub mod index;
pub mod individual;
pub mod network;
#[cfg(feature = "perfs")]
pub mod perf;
pub mod physics;
pub mod projectile;
pub mod relay;
pub mod route_pool;
pub mod routing;
pub mod runner;
pub mod schedule;
pub mod squad;
pub mod state;
pub mod static_;
#[cfg(feature = "tracker")]
pub mod tracker;
pub mod utils;
pub mod vehicle;
pub mod visibility;
pub mod world;
