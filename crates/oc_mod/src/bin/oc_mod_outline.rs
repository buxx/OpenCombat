use std::path::PathBuf;

use clap::Parser;
use tracing_subscriber::{EnvFilter, filter::LevelFilter};

#[derive(Parser, Debug)]
#[command(
    version,
    about = "Generate the soldiers outline spritesheet for given mod (<mod path>/sprites/soldiers_outline.png)",
    long_about = None
)]
struct Args {
    mod_path: PathBuf,
}

fn main() -> anyhow::Result<()> {
    let args = Args::parse();
    tracing_subscriber::fmt()
        .with_target(false)
        .with_env_filter(
            EnvFilter::builder()
                .with_default_directive(LevelFilter::INFO.into())
                .from_env()?,
        )
        .init();

    let target = oc_mod::outline::write_soldiers_outline(&args.mod_path)?;
    tracing::info!("Soldiers outline written to {}", target.display());
    Ok(())
}
