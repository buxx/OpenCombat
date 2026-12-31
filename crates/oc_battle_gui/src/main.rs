use std::{net::SocketAddr, path::PathBuf};

use bevy::app::AppExit;
use clap::{Parser, Subcommand};
use oc_battle_gui::{
    config::{Config_, Connect, Replay},
    embedded::Embedded,
    run,
};
use oc_root::{files::Roots, side::Side};
use oc_world_server::args::ServerArgs;

/// Enough to listen all regions of any world
const REPLAY_REGIONS: u64 = 1_000_000;

#[derive(Parser, Debug, Clone)]
#[command(version, about, long_about = None)]
pub struct Args {
    #[command(subcommand)]
    pub mode: Option<Mode>,
    /// Side to play when connect auto
    #[clap(long, value_enum, default_value = "a", global = true)]
    pub side: Side,
    #[clap(long, global = true)]
    pub see_all_enemies: bool,
    #[cfg(feature = "debug")]
    #[clap(long, global = true)]
    pub debug_auto_end: bool,
    /// Download map files from the server without asking the player
    #[cfg(feature = "debug")]
    #[clap(long, global = true)]
    pub debug_accept_download: bool,
    /// Exit when the battle ends (ended by another player)
    #[cfg(feature = "debug")]
    #[clap(long, global = true)]
    pub debug_exit_at_end: bool,
    /// With --debug-auto-end, kill given squad before ending (like `a:0` for first squad of side
    /// A). Can be repeated.
    #[cfg(feature = "debug")]
    #[clap(long, global = true, value_parser = oc_battle_gui::auto_end::parse_kill_squad)]
    pub debug_kill_squad: Vec<(Side, u32)>,
    /// With --debug-auto-end, give all flags to given side before ending
    #[cfg(feature = "debug")]
    #[clap(long, value_enum, global = true)]
    pub debug_own_flags: Option<Side>,
}

#[derive(Subcommand, Debug, Clone)]
pub enum Mode {
    /// Connect to a world server through network
    Network {
        /// World server address (like 127.0.0.1:6589)
        address: SocketAddr,
        /// Directory where files downloaded from server are stored (default: user data directory)
        #[clap(long)]
        data_dir: Option<PathBuf>,
    },
    /// Join a battle hosted in a relay server room. Mod and world sources are used in place,
    /// derived files are made under cache.
    Relay {
        /// Relay server address (like `oc.bux.fr:7100` or `127.0.0.1:7100`)
        #[clap(value_parser = oc_relay::address::parse)]
        relay: SocketAddr,
        /// Room code of the battle
        code: String,
        /// Folder of mods
        #[clap(long, default_value = "mods")]
        mods: PathBuf,
        /// Folder of worlds (maps)
        #[clap(long, default_value = "maps")]
        worlds: PathBuf,
        /// Folder of derived files
        #[clap(long, default_value = ".cache")]
        cache: PathBuf,
    },
    /// Run a world server in this process
    Embedded(Box<EmbeddedArgs>),
    /// Play a battle record
    Replay {
        /// Record file path
        file: PathBuf,
        /// Directory where files downloaded from server are stored (default: user data directory).
        /// Ignored for records of an embedded server (files are used in place).
        #[clap(long)]
        data_dir: Option<PathBuf>,
    },
}

#[derive(clap::Args, Debug, Clone)]
pub struct EmbeddedArgs {
    #[command(flatten)]
    pub server: ServerArgs,
    /// Record the battle in this file
    #[clap(long)]
    pub record: Option<PathBuf>,
}

impl Args {
    fn config(self) -> anyhow::Result<Config_> {
        // Replayis a special server mode where recorded ToClient are send from the record
        if let Some(Mode::Replay { file, data_dir }) = self.mode {
            return replay_config(file, data_dir, self.see_all_enemies);
        }

        let (roots, connect) = match self.mode {
            None => (client_roots(None)?, None),
            Some(Mode::Network { address, data_dir }) => {
                (client_roots(data_dir)?, Some(Connect::Network(address)))
            }
            Some(Mode::Relay {
                relay,
                code,
                mods,
                worlds,
                cache,
            }) => (
                Roots::in_place(&mods, &worlds, &cache)?,
                Some(Connect::Relay(relay, oc_relay::protocol::RoomCode(code))),
            ),
            Some(Mode::Replay { .. }) => unreachable!("Replay mode is handled before"),
            Some(Mode::Embedded(args)) => {
                let EmbeddedArgs { server, record } = *args;
                let (roots, connect) = Embedded::builder()
                    .args(server)
                    .side(self.side)
                    .maybe_record(record)
                    .build()
                    .start()?;
                (roots, Some(connect))
            }
        };

        let config = Config_::builder()
            .maybe_auto_connect(connect.map(|c| (c, self.side)))
            .roots(roots)
            .see_all_enemies(self.see_all_enemies);
        #[cfg(feature = "debug")]
        let config = config.accept_download(self.debug_accept_download);
        Ok(config.build())
    }
}

/// Network client roots under `data_dir` (default: user data dir), with derived files and archives
/// emptied when downloaded by another game version
fn client_roots(data_dir: Option<PathBuf>) -> anyhow::Result<Roots> {
    let roots = Roots::under(&data_dir.unwrap_or_else(Roots::default_data_dir))?;
    roots
        .ensure_cache_version()
        .map_err(|e| anyhow::anyhow!("Check cache version of {}: {e}", roots.derived.display()))?;
    Ok(roots)
}

fn replay_config(
    // When replay a battle, files are the ones downloaded from the recorded server. Replay sees the whole battle:
    // all enemies, and all regions are listened (they are not refreshed if forgotten).
    file: PathBuf,
    data_dir: Option<PathBuf>,
    see_all_enemies: bool,
) -> anyhow::Result<Config_> {
    let header = oc_replay::Reader::open(&file)
        .map_err(|e| anyhow::anyhow!("Open record {}: {e}", file.display()))?
        .header()
        .clone();
    let roots = match &header.source {
        oc_replay::Source::Server(_) => {
            Roots::under(&data_dir.unwrap_or_else(Roots::default_data_dir))?
        }
        oc_replay::Source::Local(roots) => roots.clone(),
    };
    let replay = Replay::new(file, header.source);

    Ok(Config_::builder()
        .auto_connect((Connect::Replay(replay), header.side))
        .roots(roots)
        .regions_width(REPLAY_REGIONS)
        .regions_height(REPLAY_REGIONS)
        .see_all_enemies(see_all_enemies)
        .build())
}

fn main() -> anyhow::Result<AppExit> {
    let args = Args::parse();

    #[cfg(feature = "debug")]
    let install = (args.debug_auto_end || args.debug_exit_at_end).then(|| -> run::InstallFn {
        let plugin = oc_battle_gui::auto_end::AutoEndPlugin {
            end: args.debug_auto_end,
            kill_squads: args.debug_kill_squad.clone(),
            own_flags: args.debug_own_flags,
        };
        Box::new(move |app| {
            app.add_plugins(plugin.clone());
        })
    });
    #[cfg(not(feature = "debug"))]
    let install = None;

    let config = args.config()?;
    // Exit code tells launcher how battle ended (see `oc_root::battle::ABORTED_EXIT_CODE`)
    Ok(run::run()
        .config(config)
        .maybe_install(install)
        .logging(std::env::var("RUST_LOG").is_ok())
        .call())
}
