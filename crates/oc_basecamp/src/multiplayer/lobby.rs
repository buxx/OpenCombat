//! Lobby room of the relay: the host basecamp creates it, the guest basecamp joins it. Each side
//! receives from a background thread and is polled by the pages (`update`).
use std::{
    net::SocketAddr,
    sync::mpsc::{Receiver, Sender, TryRecvError, channel},
};

use oc_relay::{
    client::{Error, Hello, Member, Writer},
    protocol::{Notice, PlayerId, Presence, Request, RoomCode, Seq, Target, Welcome},
};
use serde::{Serialize, de::DeserializeOwned};

use super::{
    protocol::{LobbyState, Slots, ToGuest, ToHost, VersionsProbe, decode, encode},
    versions::Versions,
};

/// What happens in the room, as read by the receiving thread
enum Event<M> {
    Presence(PlayerId, Presence, Seq),
    Message(PlayerId, M, Seq),
    Unreadable(Vec<u8>),
    HostLost,
    HostBack,
    Closed(String),
}

/// Connection to the lobby room, common to host and guest
struct Connection<M> {
    writer: Writer,
    events: Receiver<Event<M>>,
}

impl<M: DeserializeOwned + Send + 'static> Connection<M> {
    fn open(relay: SocketAddr, hello: Hello) -> Result<(Self, Welcome), Error> {
        let (member, welcome) = Member::join(relay, hello)?;
        let writer = member.writer();
        let (sender, events) = channel();
        std::thread::spawn(move || receive(member, sender));
        Ok((Self { writer, events }, welcome))
    }

    fn send(&self, to: PlayerId, message: &impl Serialize) {
        let request = Request::Send {
            to: Target::Player(to),
        };
        self.request(&request, message);
    }

    fn request(&self, request: &Request, message: &impl Serialize) {
        if let Err(error) = self.writer.send(request, &encode(message)) {
            tracing::debug!(%error, "Lobby message not sent");
        }
    }

    /// Events received since last call (the connection is over after a `Closed`)
    fn received(&self) -> Vec<Event<M>> {
        let mut events = vec![];
        loop {
            match self.events.try_recv() {
                Ok(event) => events.push(event),
                Err(TryRecvError::Empty) => return events,
                Err(TryRecvError::Disconnected) => {
                    events.push(Event::Closed("Lobby connection ended".into()));
                    return events;
                }
            }
        }
    }
}

impl<M> Drop for Connection<M> {
    fn drop(&mut self) {
        let _ = self.writer.send(&Request::Leave, &[]);
        self.writer.shutdown();
    }
}

fn receive<M: DeserializeOwned>(mut member: Member, events: Sender<Event<M>>) {
    loop {
        let lost = |error: &_| tracing::warn!(%error, "Lobby connection lost, reconnecting");
        let event = match member.recv(lost) {
            Ok((notice, payload)) => match to_event(notice, &payload) {
                Some(event) => event,
                None => continue,
            },
            Err(error) => Event::Closed(error.to_string()),
        };
        let closed = matches!(event, Event::Closed(_));
        if events.send(event).is_err() || closed {
            return;
        }
    }
}

fn to_event<M: DeserializeOwned>(notice: Notice, payload: &[u8]) -> Option<Event<M>> {
    match notice {
        Notice::Message(header) => match decode(payload) {
            Ok(message) => Some(Event::Message(header.from, message, header.seq)),
            Err(error) => {
                tracing::warn!(%error, player = %header.from, "Unreadable lobby message");
                Some(Event::Unreadable(payload.to_vec()))
            }
        },
        Notice::Presence {
            player,
            change,
            seq,
        } => Some(Event::Presence(player, change, seq)),
        // Lobby state sent again to a player back after a connection loss
        Notice::Snapshot { .. } => match decode(payload) {
            Ok(message) => Some(Event::Message(PlayerId(0), message, Seq(0))),
            Err(error) => {
                tracing::warn!(%error, "Unreadable lobby state");
                Some(Event::Unreadable(payload.to_vec()))
            }
        },
        Notice::HostLost => Some(Event::HostLost),
        Notice::HostBack => Some(Event::HostBack),
        _ => None,
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum GuestStatus {
    Absent,
    Choosing,
    Ready(Slots),
}

/// Host side of the lobby: one guest at most
pub struct HostLobby {
    pub code: RoomCode,
    connection: Connection<ToHost>,
    guest: Option<PlayerId>,
    /// Guest back after a connection loss: the relay waits the game state (as a snapshot)
    guest_resyncing: bool,
    last_seq: Seq,
    pub guest_status: GuestStatus,
    /// Why the lobby is over, if it is
    pub closed: Option<String>,
}

impl HostLobby {
    pub fn open(relay: SocketAddr) -> Result<Self, Error> {
        let (connection, welcome) = Connection::open(relay, Hello::Create(None))?;
        Ok(Self {
            code: welcome.code,
            connection,
            guest: None,
            guest_resyncing: false,
            last_seq: welcome.seq,
            guest_status: GuestStatus::Absent,
            closed: None,
        })
    }

    /// Apply received events. Returns true when the guest (just arrived or back) needs the lobby
    /// state.
    pub fn update(&mut self) -> bool {
        let mut needs_state = false;
        for event in self.connection.received() {
            needs_state |= self.on_event(event);
        }
        needs_state
    }

    /// Returns true when the guest needs the lobby state
    fn on_event(&mut self, event: Event<ToHost>) -> bool {
        if let Event::Presence(_, _, seq) | Event::Message(_, _, seq) = event {
            self.last_seq = seq;
        }
        let is_guest = |player| self.guest == Some(player);
        match event {
            Event::Presence(player, Presence::Joined, _) => return self.welcome(player),
            Event::Presence(player, Presence::Reconnected, _) if is_guest(player) => {
                self.guest_resyncing = true;
                return true;
            }
            Event::Presence(player, Presence::Left | Presence::Disconnected, _)
                if is_guest(player) =>
            {
                self.guest = None;
                self.guest_status = GuestStatus::Absent;
            }
            Event::Message(player, message, _) if is_guest(player) => {
                self.guest_status = match message {
                    ToHost::Ready(slots) => GuestStatus::Ready(slots),
                    ToHost::NotReady => GuestStatus::Choosing,
                };
            }
            Event::Closed(reason) => self.closed = Some(reason),
            _ => {}
        }
        false
    }

    /// Take `player` as guest if there is none
    fn welcome(&mut self, player: PlayerId) -> bool {
        if self.guest.is_some() {
            self.connection.send(player, &ToGuest::Full);
            return false;
        }
        self.guest = Some(player);
        true
    }

    /// Send the game state to the guest: it chooses its squads again
    pub fn send_state(&mut self, state: LobbyState) {
        let Some(guest) = self.guest else {
            return;
        };
        let request = match std::mem::take(&mut self.guest_resyncing) {
            true => Request::Snapshot {
                to: guest,
                up_to_seq: self.last_seq,
            },
            false => Request::Send {
                to: Target::Player(guest),
            },
        };
        self.connection
            .request(&request, &ToGuest::Lobby(Box::new(state)));
        self.guest_status = GuestStatus::Choosing;
    }

    pub fn send_battle(&self, room: RoomCode) {
        if let Some(guest) = self.guest {
            self.connection.send(guest, &ToGuest::Battle(room));
        }
    }

    pub fn guest_slots(&self) -> Option<&Slots> {
        match &self.guest_status {
            GuestStatus::Ready(slots) => Some(slots),
            _ => None,
        }
    }
}

/// Guest side of the lobby
pub struct GuestLobby {
    connection: Connection<ToGuest>,
    host: PlayerId,
    /// Game, mod and map versions of the host, once received
    pub versions: Option<Versions>,
    pub state: Option<Box<LobbyState>>,
    /// A new state arrived: squads must be chosen again
    pub renewed: bool,
    pub ready: bool,
    /// Battle room to join, once the host started it
    pub battle: Option<RoomCode>,
    pub host_lost: bool,
    /// Why the lobby is over, if it is
    pub closed: Option<String>,
}

impl GuestLobby {
    pub fn join(relay: SocketAddr, code: RoomCode) -> Result<Self, Error> {
        let (connection, welcome) = Connection::open(relay, Hello::Join(code))?;
        Ok(Self {
            connection,
            host: welcome.host,
            versions: None,
            state: None,
            renewed: false,
            ready: false,
            battle: None,
            host_lost: false,
            closed: None,
        })
    }

    /// Apply received events
    pub fn update(&mut self) {
        for event in self.connection.received() {
            match event {
                Event::Message(_, ToGuest::Lobby(state), _) => {
                    self.versions = Some(state.versions.clone());
                    self.state = Some(state);
                    self.ready = false;
                    self.renewed = true;
                }
                Event::Message(_, ToGuest::Battle(room), _) => self.battle = Some(room),
                Event::Message(_, ToGuest::Full, _) => self.closed = Some("Game is full".into()),
                Event::HostLost => self.host_lost = true,
                Event::HostBack => self.host_lost = false,
                Event::Unreadable(payload) => self.unreadable(&payload),
                Event::Closed(reason) => self.closed = Some(reason),
                Event::Presence(..) => {}
            }
        }
    }

    /// Host game version differs: keep its versions to tell which ones are needed, if readable
    fn unreadable(&mut self, payload: &[u8]) {
        match decode::<VersionsProbe>(payload) {
            Ok(VersionsProbe::Lobby { versions }) => self.versions = Some(versions),
            Err(_) => {
                self.closed = Some("Unreadable message from the host (other game version?)".into());
            }
        }
    }

    pub fn set_ready(&mut self, slots: Option<Slots>) {
        self.ready = slots.is_some();
        let message = match slots {
            Some(slots) => ToHost::Ready(slots),
            None => ToHost::NotReady,
        };
        self.connection.send(self.host, &message);
    }
}
