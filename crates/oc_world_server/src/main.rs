// derive_more::Constructor triggers a false positive
#![allow(clippy::redundant_field_names)]

use std::{
    net::SocketAddr,
    sync::{
        Arc,
        mpsc::{Receiver, Sender, channel},
    },
};

use clap::Parser;
use message_io::network::Endpoint;
use oc_relay::protocol::RoomCode;
use oc_root::{Client, static_::StaticSource};
use tracing::level_filters::LevelFilter;
use tracing_subscriber::EnvFilter;

#[cfg(feature = "tracker")]
use oc_world_server::tracker::Tracker;
use oc_world_server::{
    args::ServerArgs,
    bridge::Event,
    config::ServerConfig,
    network::{self, NetworkConfig},
    relay,
    runner::Runner,
    state::{self, State},
    static_::Static,
    utils::context::Outgoing,
};

#[derive(Parser, Debug, Clone)]
#[command(version, about, long_about = None)]
pub struct Args {
    #[clap(long, default_value = "0.0.0.0:6589")]
    pub host: SocketAddr,

    #[clap(long("static"), default_value = "0.0.0.0:6590")]
    pub static_: SocketAddr,

    /// Host the battle in a room of this relay server (like `oc.bux.fr` or `127.0.0.1:7100`)
    /// instead of listening players. Players must have the mod and world files.
    #[clap(long, conflicts_with_all = ["host", "static_"], value_parser = oc_relay::address::parse)]
    pub relay: Option<SocketAddr>,

    /// Code of the relay room (default: chosen by the relay)
    #[clap(long, requires = "relay")]
    pub room: Option<String>,

    #[command(flatten)]
    pub server: ServerArgs,

    #[clap(long, action)]
    pub print_ticks: bool,
}

fn main() -> anyhow::Result<()> {
    let args = Args::parse();
    setup_logging()?;

    match args.relay {
        Some(relay) => serve_through_relay(&args, relay),
        None => serve_directly(&args),
    }
}

/// Players connect to this server, and download files from it
fn serve_directly(args: &Args) -> anyhow::Result<()> {
    let network = NetworkConfig { host: args.host };
    let (config, state) = prepare::<Endpoint>(args, StaticSource::Remote(args.static_.port()))?;
    let (input, output) = network::listen(network.clone());
    {
        let (state, config, static_) = (state.clone(), config.clone(), args.static_);
        std::thread::spawn(move || Static::new(state, network, config).serve(static_));
    }

    run_until_interrupted(args, config, state, input, output)
}

/// Players join the room of a relay, with their own copy of files
fn serve_through_relay(args: &Args, relay: SocketAddr) -> anyhow::Result<()> {
    let (config, state) = prepare(args, StaticSource::Local)?;
    let code = args.room.clone().map(RoomCode);
    let room = relay::host::open_room(relay, code)?;

    run_until_interrupted(args, config, state, room.input, room.output)
}

fn prepare<E: Client>(
    args: &Args,
    static_: StaticSource,
) -> anyhow::Result<(ServerConfig, Arc<State<E>>)> {
    let (config, map) = args.server.server_config(static_, None)?;
    let state = state::init::<E>(config.clone(), &map)?;
    Ok((config, Arc::new(state)))
}

fn run_until_interrupted<E: Client>(
    args: &Args,
    config: ServerConfig,
    state: Arc<State<E>>,
    input: Receiver<Event<E>>,
    output: Sender<Outgoing<E>>,
) -> anyhow::Result<()> {
    let (ready, _) = channel();
    let (stop_tx, stop_rx) = channel();
    let end = args.server.end.clone();
    let ai = args.server.ai();
    std::thread::spawn(move || {
        Runner::new(
            config,
            state,
            output,
            #[cfg(feature = "tracker")]
            Tracker::default(),
            #[cfg(feature = "debug")]
            None,
            end,
        )
        .with_ais(ai)
        .run(input, ready, stop_rx);
    });

    let (tx, rx) = channel();
    ctrlc::set_handler(move || {
        tx.send(()).expect("Could not send signal on channel.");
    })
    .expect("Error setting Ctrl-C handler");
    tracing::info!("Waiting for SIGINT (Ctrl+C)...");
    let _ = rx.recv();

    tracing::info!("SIGINT (Ctrl+C) received, stop runner");
    let _ = stop_tx.send(());

    Ok(())
}

fn setup_logging() -> anyhow::Result<()> {
    tracing_subscriber::fmt()
        .with_target(false)
        .with_env_filter(
            EnvFilter::builder()
                .with_default_directive(LevelFilter::INFO.into())
                .from_env()?,
        )
        .init();
    Ok(())
}
