//! Multiplayer games: a host and a guest, connected through a relay (see `multiplayer.md`)
use std::{
    net::{IpAddr, SocketAddr, UdpSocket},
    process::Child,
    sync::mpsc::{Receiver, TryRecvError, channel},
};

use oc_game::Game;
use oc_relay::{address, config::Config, protocol::RoomCode, server::Background};
use oc_root::side::Side;
use uuid::Uuid;

pub mod lobby;
pub mod protocol;
pub mod versions;

use lobby::{GuestLobby, HostLobby};
use protocol::Slots;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Network {
    /// Relay started by the host basecamp
    Local,
    /// Public relay
    Relay,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    Battle,
    Campaign,
}

pub struct HostForm {
    pub network: Network,
    pub relay: String,
    pub mode: Mode,
    /// Resume a saved hosted game instead of creating a new one
    pub resume: bool,
    /// Saved hosted game to resume
    pub resumed: Option<Uuid>,
    /// Name of the new game (date when blank)
    pub name: String,
    pub side: Side,
}

impl Default for HostForm {
    fn default() -> Self {
        Self {
            network: Network::Local,
            relay: address::PUBLIC_RELAY.to_string(),
            mode: Mode::Battle,
            resume: false,
            resumed: None,
            name: String::new(),
            side: Side::A,
        }
    }
}

pub struct JoinForm {
    pub network: Network,
    pub relay: String,
    pub code: String,
}

impl Default for JoinForm {
    fn default() -> Self {
        Self {
            network: Network::Local,
            relay: LOCALHOST.to_string(),
            code: String::new(),
        }
    }
}

const LOCALHOST: &str = "127.0.0.1";

impl JoinForm {
    /// Relay address follows the network choice
    pub fn set_network(&mut self, network: Network) {
        self.network = network;
        self.relay = match network {
            Network::Local => LOCALHOST,
            Network::Relay => address::PUBLIC_RELAY,
        }
        .to_string();
    }
}

#[derive(Default)]
pub struct Multiplayer {
    pub host_form: HostForm,
    pub join_form: JoinForm,
    pub session: Option<Session>,
    /// Why the last host or join attempt failed
    pub error: Option<String>,
    /// Port of the relay started by the host (`None`: default relay port, 0: any free port)
    pub local_relay_port: Option<u16>,
    /// Lobby being opened on the relay, after a click on "Host"
    pub hosting: Option<Hosting>,
    /// Lobby being joined on the relay, after a click on "Join"
    pub joining: Option<Connecting<(SocketAddr, GuestLobby)>>,
}

/// Work on the network (address resolution, relay handshake) done by a background thread, so the
/// basecamp window stays responsive. Dropping it abandons the result.
pub struct Connecting<T> {
    result: Receiver<Result<T, String>>,
}

impl<T: Send + 'static> Connecting<T> {
    pub fn start(work: impl FnOnce() -> Result<T, String> + Send + 'static) -> Self {
        let (sender, result) = channel();
        std::thread::spawn(move || {
            let _ = sender.send(work());
        });
        Self { result }
    }

    /// Result of the work, `None` while still running
    pub fn poll(&self) -> Option<Result<T, String>> {
        match self.result.try_recv() {
            Ok(result) => Some(result),
            Err(TryRecvError::Empty) => None,
            Err(TryRecvError::Disconnected) => Some(Err("Connection attempt ended".into())),
        }
    }
}

/// A game to host, waiting for its lobby to be opened on the relay
pub struct Hosting {
    /// Relay of a local game, started before the lobby is opened on it
    pub local_relay: Option<Background>,
    /// Game chosen when "Host" was clicked
    pub game: HostedGame,
    pub lobby: Connecting<(SocketAddr, HostLobby)>,
}

/// Game hosted once the lobby is opened
pub enum HostedGame {
    /// Game to create: scenario indexes, host side and game name
    New {
        battle: usize,
        scenario: usize,
        side: Side,
        name: String,
    },
    /// Saved hosted game
    Resume(Box<Game>),
}

pub enum Session {
    Host(Host),
    Guest(Guest),
}

pub struct Host {
    /// Relay of a local game
    pub local_relay: Option<Background>,
    /// Relay of lobby and battles
    pub relay: SocketAddr,
    pub lobby: HostLobby,
    pub battle: Option<HostBattle>,
}

pub struct HostBattle {
    pub server: Child,
    pub gui: Child,
}

pub struct Guest {
    pub relay: SocketAddr,
    pub lobby: GuestLobby,
    /// Squads chosen by the guest in its side deployment
    pub slots: Slots,
    pub gui: Option<Child>,
}

impl Multiplayer {
    pub fn host(&mut self) -> Option<&mut Host> {
        match &mut self.session {
            Some(Session::Host(host)) => Some(host),
            _ => None,
        }
    }

    pub fn guest(&mut self) -> Option<&mut Guest> {
        match &mut self.session {
            Some(Session::Guest(guest)) => Some(guest),
            _ => None,
        }
    }

    /// Relay of a new hosted game (started in this process for a local game) and its address,
    /// to resolve
    pub fn host_relay(&self) -> Result<(Option<Background>, String), String> {
        match self.host_form.network {
            Network::Local => {
                let port = self.local_relay_port.unwrap_or(address::DEFAULT_PORT);
                let relay = start_local_relay(port)?;
                let address = SocketAddr::from(([127, 0, 0, 1], relay.address.port()));
                Ok((Some(relay), address.to_string()))
            }
            Network::Relay => Ok((None, self.host_form.relay.clone())),
        }
    }

    pub fn join_code(&self) -> RoomCode {
        RoomCode(self.join_form.code.trim().to_uppercase())
    }
}

/// Relay reachable from the local network
fn start_local_relay(port: u16) -> Result<Background, String> {
    let config = Config {
        address: IpAddr::from([0, 0, 0, 0]),
        port,
        ..Config::default()
    };
    Background::start(config).map_err(|e| format!("Start local relay on port {port}: {e}"))
}

/// Socket address of a relay address typed by a player (may query the DNS: blocking)
pub fn resolve(relay: &str) -> Result<SocketAddr, String> {
    address::resolve(relay).map_err(|e| format!("Relay address '{relay}': {e}"))
}

impl Host {
    /// Address to give to the guest of a local game
    pub fn local_address(&self) -> Option<String> {
        let relay = self.local_relay.as_ref()?;
        let ip = local_ip().map_or_else(|| "<this computer IP>".to_string(), |ip| ip.to_string());
        Some(format!("{ip}:{}", relay.address.port()))
    }
}

/// IP of this computer on its local network: the one used to reach outside (nothing is sent)
fn local_ip() -> Option<IpAddr> {
    let socket = UdpSocket::bind(("0.0.0.0", 0)).ok()?;
    socket.connect(("192.0.2.1", 9)).ok()?;
    Some(socket.local_addr().ok()?.ip())
}

/// Kill a battle process, if still running
pub fn stop(process: &mut Child) {
    if matches!(process.try_wait(), Ok(None)) {
        let _ = process.kill();
    }
    let _ = process.wait();
}

impl Drop for HostBattle {
    fn drop(&mut self) {
        stop(&mut self.gui);
        stop(&mut self.server);
    }
}

impl Drop for Guest {
    fn drop(&mut self) {
        if let Some(gui) = &mut self.gui {
            stop(gui);
        }
    }
}

#[cfg(test)]
mod tests {
    use std::{sync::mpsc, time::Duration};

    use super::*;

    #[test]
    fn connecting_is_pending_until_work_is_done() {
        let (release, released) = mpsc::channel::<()>();
        let connecting = Connecting::start(move || {
            released.recv().unwrap();
            Ok(42)
        });
        assert_eq!(connecting.poll(), None);

        release.send(()).unwrap();
        let result = loop {
            if let Some(result) = connecting.poll() {
                break result;
            }
            std::thread::sleep(Duration::from_millis(1));
        };
        assert_eq!(result, Ok(42));
    }
}
