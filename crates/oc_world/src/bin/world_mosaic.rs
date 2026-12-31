// FIXME BS NOW: do we need mosaic code ? I think no, it was just for experimentation
use std::path::PathBuf;

use clap::Parser;
use tracing::level_filters::LevelFilter;
use tracing_subscriber::EnvFilter;

/// Build a big map (in chunks) by repeating a single file map (world.tmx) in a grid, copies
/// mirrored so that their borders connect. Used to make huge test maps.
#[derive(Parser, Debug, Clone)]
#[command(version, about, long_about = None)]
pub struct Args {
    /// Folder of the map to repeat (containing world.tmx)
    pub source: PathBuf,
    /// Folder to write the big map in (must not exist, or be empty)
    pub target: PathBuf,
    /// Copies count horizontally
    #[clap(long, default_value = "3")]
    pub columns: u32,
    /// Copies count vertically
    #[clap(long, default_value = "3")]
    pub rows: u32,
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

    oc_world::mosaic::mosaic(&args.source, &args.target, args.columns, args.rows)
}
