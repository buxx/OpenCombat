use std::path::PathBuf;

use clap::Parser;
use tracing::level_filters::LevelFilter;
use tracing_subscriber::EnvFilter;

/// Cut a single file map (world.tmx) into chunks of one region, laid out by a Tiled world file
/// (<map folder name>.world). Needed for maps bigger than a region.
#[derive(Parser, Debug, Clone)]
#[command(version, about, long_about = None)]
pub struct Args {
    /// Folder of the map to split (containing world.tmx)
    pub source: PathBuf,
    /// Folder to write the split map in (must not exist, or be empty)
    pub target: PathBuf,
}

fn main() -> Result<(), anyhow::Error> {
    let args = Args::parse();
    tracing_subscriber::fmt()
        .with_target(false)
        .with_env_filter(
            EnvFilter::builder()
                .with_default_directive(LevelFilter::INFO.into())
                .from_env()?,
        )
        .init();

    oc_world::split::split(&args.source, &args.target)
}
