//! A world server hosts a battle in a relay room, two players join it

use std::{
    net::SocketAddr,
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    time::{Duration, Instant},
};

use oc_geo::region::WorldRegionIndex;
use oc_network::{ToClient, ToServer};
use oc_relay::{config::Config, protocol::RoomCode, server::Background};
use oc_root::{identity::Identity, side::Side};
use oc_world_server::relay::client::{FromRelay, RelayClient, join_when_open};

const WAIT: Duration = Duration::from_secs(20);
/// World server opens its room once its files are ready
const SERVER_START: Duration = Duration::from_secs(300);

fn start_relay() -> Background {
    let config = Config {
        address: "127.0.0.1".parse().unwrap(),
        port: 0,
        // Longer than the wait of a client before taking back its place (5s)
        grace: 10,
        ..Config::default()
    };
    Background::start(config).unwrap()
}

/// World server process, killed when dropped (a failed test does not leave it running)
struct WorldServer(Child);

impl WorldServer {
    fn kill(&mut self) {
        self.0.kill().unwrap();
        self.0.wait().unwrap();
    }
}

impl Drop for WorldServer {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

/// World server hosting the room `code` of the relay
fn start_world_server(relay: SocketAddr, code: &RoomCode, cache: &Path) -> WorldServer {
    let workspace = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..");
    let child = Command::new(env!("CARGO_BIN_EXE_oc_world_server"))
        .current_dir(&workspace)
        .args(["./mods/tests1", "./maps/minidblue"])
        .args(["--relay", &relay.to_string(), "--room", &code.0])
        .args(["--deployment-a", "examples/deployment1a.yml"])
        .args(["--deployment-b", "examples/deployment1b.yml"])
        .args(["--spawns-a", "SouthBeach", "--spawns-b", "North"])
        .arg("--cache")
        .arg(cache)
        .stdout(Stdio::null())
        .spawn()
        .unwrap();
    WorldServer(child)
}

/// Wait for an event matching the predicate (others are skipped)
fn wait_for(client: &RelayClient, what: &str, predicate: impl Fn(&FromRelay) -> bool) {
    let deadline = Instant::now() + WAIT;
    loop {
        let remaining = deadline.saturating_duration_since(Instant::now());
        match client.messages.recv_timeout(remaining) {
            Ok(event) if predicate(&event) => return,
            Ok(FromRelay::Closed(reason)) => panic!("Closed while waiting for {what}: {reason}"),
            Ok(_) => continue,
            Err(_) => panic!("Timeout while waiting for {what}"),
        }
    }
}

fn is_message(event: &FromRelay, predicate: impl Fn(&ToClient) -> bool) -> bool {
    matches!(event, FromRelay::Message(message) if predicate(message))
}

fn is_game_config(event: &FromRelay) -> bool {
    is_message(event, |m| matches!(m, ToClient::GameConfig(_)))
}

fn is_world_resume(event: &FromRelay) -> bool {
    is_message(event, |m| matches!(m, ToClient::WorldResume(_)))
}

fn is_region_content(event: &FromRelay) -> bool {
    is_message(event, |m| matches!(m, ToClient::Tiles(..)))
}

fn listen_first_region(client: &RelayClient) {
    let listen = ToServer::ListenRegion(WorldRegionIndex(0));
    client.to_server.send(listen).unwrap();
    wait_for(client, "region content", is_region_content);
}

/// Join the room and follow the battle, like a game client
fn join_battle(relay: SocketAddr, code: &RoomCode, side: Side) -> RelayClient {
    let client = join_when_open(relay, code.clone(), SERVER_START).unwrap();
    wait_for(&client, "game config", is_game_config);

    let identity = Identity {
        uuid: uuid::Uuid::new_v4(),
        side,
    };
    client
        .to_server
        .send(ToServer::RequestInit(identity))
        .unwrap();
    wait_for(&client, "world resume", is_world_resume);
    listen_first_region(&client);

    client
}

#[test]
#[ignore = "starts a world server process: run with `just test-relay`"]
fn test_battle_through_relay() {
    let background = start_relay();
    let relay = background.address;
    let cache = tempfile::tempdir().unwrap();
    let code = RoomCode::random();
    let mut server = start_world_server(relay, &code, cache.path());

    // Two players follow the battle hosted by the world server
    let a = join_battle(relay, &code, Side::A);
    let b = join_battle(relay, &code, Side::B);

    // A loses its connection: it takes back its place and follows the battle again
    a.interrupt();
    wait_for(&a, "reconnection", |e| matches!(e, FromRelay::Reconnecting));
    wait_for(&a, "game state", |e| matches!(e, FromRelay::Resynced));
    wait_for(&a, "world resume after reconnection", is_world_resume);
    wait_for(&a, "region content after reconnection", is_region_content);
    // B is still served
    listen_first_region(&b);

    // World server is gone: players are told, then the room closes
    server.kill();
    for client in [&a, &b] {
        wait_for(client, "host lost", |e| matches!(e, FromRelay::HostLost));
        wait_for(client, "room closed", |e| matches!(e, FromRelay::Closed(_)));
    }
}
