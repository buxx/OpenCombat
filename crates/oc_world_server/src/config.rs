use std::path::PathBuf;

use bon::Builder;
use oc_root::{files::Roots, static_::StaticSource};

#[derive(Debug, Clone, Builder)]
pub struct ServerConfig {
    pub mod_: PathBuf,
    pub world: PathBuf,
    pub snapshot: PathBuf,
    pub roots: Roots,
    pub static_: StaticSource,
    pub region_width: u64,
    pub region_height: u64,
    /// Debug (tests): save chance forced on natures (by name) of the loaded mod, for gunshots and
    /// explosions, whatever the individual gesture
    #[cfg(feature = "debug")]
    #[builder(default)]
    pub debug_natures_save: Vec<(String, f32)>,
}
