//! Player side: a client of the room. Takes back its place by itself after a connection loss.

use std::{
    net::SocketAddr,
    sync::{
        Arc, Mutex, PoisonError,
        mpsc::{Receiver, Sender, channel},
    },
    time::{Duration, Instant},
};

use oc_network::{ToClient, ToServer};
use oc_relay::{
    client::{Error, Hello, Member, Writer},
    protocol::{Reason, RoomCode},
};

/// Time between two attempts to join a room not opened yet
const OPEN_ROOM_RETRY: Duration = Duration::from_millis(500);

mod session;
use session::Session;

/// What happens to the player, from the relay
#[derive(Debug)]
pub enum FromRelay {
    Message(Box<ToClient>),
    /// Connection lost, taking back our place
    Reconnecting,
    /// Place taken back, game state received again
    Resynced,
    HostLost,
    HostBack,
    /// The room is over for this player
    Closed(String),
}

/// Joined room
pub struct RelayClient {
    pub messages: Receiver<FromRelay>,
    pub to_server: Sender<ToServer>,
    writer: Writer,
}

impl RelayClient {
    /// Cut the current connection, like a network loss (reconnection follows)
    pub fn interrupt(&self) {
        self.writer.shutdown();
    }
}

/// Join the room `code`, waiting at most `patience` for it to be opened by its host
pub fn join_when_open(
    relay: SocketAddr,
    code: RoomCode,
    patience: Duration,
) -> Result<RelayClient, Error> {
    let deadline = Instant::now() + patience;
    loop {
        match join(relay, code.clone()) {
            Err(Error::Closed(Reason::UnknownRoom)) if Instant::now() < deadline => {
                std::thread::sleep(OPEN_ROOM_RETRY);
            }
            result => return result,
        }
    }
}

pub fn join(relay: SocketAddr, code: RoomCode) -> Result<RelayClient, Error> {
    let (member, welcome) = Member::join(relay, Hello::Join(code))?;
    tracing::info!(room = %welcome.code, player = %welcome.player, "Room joined");

    let writer = member.writer();
    let session = Arc::new(Mutex::new(Session::new(writer.clone(), welcome.host)));
    let (messages_tx, messages) = channel();
    let (to_server, to_server_rx) = channel();
    {
        let session = session.clone();
        std::thread::spawn(move || receive_from_host(member, session, messages_tx));
    }
    std::thread::spawn(move || send_to_host(to_server_rx, session));

    Ok(RelayClient {
        messages,
        to_server,
        writer,
    })
}

fn receive_from_host(
    mut member: Member,
    session: Arc<Mutex<Session>>,
    messages: Sender<FromRelay>,
) {
    loop {
        let lost = |error: &_| {
            tracing::warn!(%error, "Relay connection lost, reconnecting");
            let _ = messages.send(FromRelay::Reconnecting);
        };
        let event = match member.recv(lost) {
            Ok((notice, payload)) => session
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .on_notice(notice, &payload),
            Err(error) => {
                let _ = messages.send(FromRelay::Closed(error.to_string()));
                return;
            }
        };
        if let Some(event) = event
            && messages.send(event).is_err()
        {
            return;
        }
    }
}

fn send_to_host(to_server: Receiver<ToServer>, session: Arc<Mutex<Session>>) {
    while let Ok(message) = to_server.recv() {
        session
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .send(&message);
    }
}
