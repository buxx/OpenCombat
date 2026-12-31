use std::{
    net::SocketAddr,
    path::PathBuf,
    sync::{
        Arc, Mutex,
        mpsc::{Receiver, Sender},
    },
};

use bevy::prelude::*;
use bon::Builder;
use derive_more::Constructor;
use oc_network::ToServer;
use oc_root::{
    files::{Connection, Roots},
    side::Side,
};

use crate::network::input::NetworkMessage;

#[derive(Debug, Clone, Default, Builder)]
pub struct Config_ {
    /// Regions listened around the camera region: `regions_width / 2` on each side (default: 3x3
    /// regions)
    #[builder(default = 2)]
    pub regions_width: u64,
    #[builder(default = 2)]
    pub regions_height: u64,
    pub auto_connect: Option<(Connect, Side)>,
    /// Where files are (embedded: server's ones, network: local download directory)
    #[builder(default)]
    pub roots: Roots,
    #[builder(default)]
    pub see_all_enemies: bool,
    /// Download map files from the server without asking the player (tests)
    #[builder(default)]
    pub accept_download: bool,
}

#[derive(Debug, Clone)]
pub enum Connect {
    Network(SocketAddr),
    Relay(SocketAddr, oc_relay::protocol::RoomCode),
    Embedded(Sender<ToServer>, Arc<Mutex<Receiver<NetworkMessage>>>),
    Replay(Replay),
}

#[derive(Debug, Clone, Constructor)]
pub struct Replay {
    pub file: PathBuf,
    pub source: oc_replay::Source,
}

impl From<Connect> for Connection {
    fn from(value: Connect) -> Self {
        match value {
            Connect::Network(addr) => Connection::Network(addr),
            Connect::Embedded(_, _) | Connect::Relay(_, _) => Connection::Embedded,
            Connect::Replay(replay) => match replay.source {
                oc_replay::Source::Server(address) => Connection::Network(address),
                oc_replay::Source::Local(_) => Connection::Embedded,
            },
        }
    }
}

#[derive(Resource, Deref, DerefMut)]
pub struct Config(pub Config_);
