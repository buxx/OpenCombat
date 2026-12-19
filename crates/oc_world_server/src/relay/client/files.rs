use oc_network::GameConfig;
use oc_root::files::Files;
use oc_world::{load::WorldLoader, reader::MapReader};

use crate::outline;

/// Make the derived files (soldiers outline, regions, interiors) the client needs from its own
/// copy of mod and world sources: there is no static server to download them from.
pub fn prepare(files: &Files, config: &GameConfig) -> anyhow::Result<()> {
    let roots = files.roots();
    roots.ensure_server_dirs()?;
    outline::cache_soldiers_outline(&config.mod_, &files.mod_dir(), roots)?;

    let world = files.world_dir();
    let map = MapReader::new(&world)?;
    WorldLoader::new(config.w.clone(), config.mod_.clone(), world, roots.clone())
        .cache_files(&map)?;
    Ok(())
}
