mod identifiers;

use std::{
    collections::HashMap,
    sync::{
        Arc, Mutex, MutexGuard,
        atomic::{AtomicU64, AtomicUsize, Ordering},
    },
    time::Duration,
};

use bytes::Bytes;
use identifiers::{new_token, unused_code};

use crate::{
    config::Config,
    outbox::{ConnectionId, Outbox},
    protocol::{PROTOCOL_VERSION, PlayerId, Reason, Request, RoomCode, Token},
    room::{Limits, Removal, Room},
};

/// Where a connection sits: a player of a room
#[derive(Debug, Clone)]
pub struct Place {
    pub code: RoomCode,
    pub player: PlayerId,
}

/// Rooms of the relay, shared by all connections
pub struct Relay {
    pub config: Config,
    rooms: Mutex<Rooms>,
    next_connection: AtomicU64,
    pub connections: AtomicUsize,
    pub bytes_in: AtomicU64,
    pub bytes_out: AtomicU64,
}

#[derive(Default)]
struct Rooms {
    by_code: HashMap<RoomCode, Room>,
    places: HashMap<Token, Place>,
}

impl Relay {
    pub fn new(config: Config) -> Self {
        Self {
            config,
            rooms: Mutex::default(),
            next_connection: AtomicU64::new(1),
            connections: AtomicUsize::new(0),
            bytes_in: AtomicU64::new(0),
            bytes_out: AtomicU64::new(0),
        }
    }

    pub fn new_connection_id(&self) -> ConnectionId {
        ConnectionId(self.next_connection.fetch_add(1, Ordering::Relaxed))
    }

    fn rooms(&self) -> MutexGuard<'_, Rooms> {
        self.rooms.lock().expect("rooms lock is never poisoned")
    }

    /// (active rooms, connected players)
    pub fn occupancy(&self) -> (usize, usize) {
        let rooms = self.rooms();
        let players = rooms.by_code.values().map(Room::connected_players).sum();
        (rooms.by_code.len(), players)
    }

    /// Seat the connection given its first request
    pub fn admit(self: &Arc<Self>, hello: Request, outbox: Outbox) -> Result<Place, Reason> {
        match hello {
            Request::Create { version, .. }
            | Request::Join { version, .. }
            | Request::Reconnect { version, .. }
                if version != PROTOCOL_VERSION =>
            {
                Err(Reason::Version(PROTOCOL_VERSION))
            }
            Request::Create { code, .. } => self.create_room(code, outbox),
            Request::Join { code, .. } => self.join_room(code, outbox),
            Request::Reconnect { token, .. } => self.take_back_place(token, outbox),
            _ => Err(Reason::Handshake),
        }
    }

    fn create_room(&self, code: Option<RoomCode>, outbox: Outbox) -> Result<Place, Reason> {
        let mut rooms = self.rooms();
        if rooms.by_code.len() >= self.config.max_rooms {
            return Err(Reason::TooManyRooms);
        }
        let code = match code {
            Some(code) if rooms.by_code.contains_key(&code) => return Err(Reason::CodeTaken),
            Some(code) => code,
            None => unused_code(&rooms.by_code),
        };
        let place = Place {
            code,
            player: PlayerId(1),
        };
        let token = new_token();
        let room = Room::open(place.code.clone(), self.limits(), token, outbox);
        tracing::info!(room = %place.code, "Room created");

        rooms.places.insert(token, place.clone());
        rooms.by_code.insert(place.code.clone(), room);
        Ok(place)
    }

    fn limits(&self) -> Limits {
        Limits {
            players: self.config.max_players,
            resync_buffer: self.config.resync_buffer,
        }
    }

    fn join_room(&self, code: RoomCode, outbox: Outbox) -> Result<Place, Reason> {
        let mut rooms = self.rooms();
        let room = rooms.by_code.get_mut(&code).ok_or(Reason::UnknownRoom)?;
        let token = new_token();
        let player = room.add_client(token, outbox).ok_or(Reason::RoomFull)?;
        let place = Place { code, player };
        tracing::info!(room = %place.code, %player, "Player joined");

        rooms.places.insert(token, place.clone());
        Ok(place)
    }

    fn take_back_place(self: &Arc<Self>, token: Token, outbox: Outbox) -> Result<Place, Reason> {
        let connection = outbox.connection;
        let mut rooms = self.rooms();
        let place = rooms
            .places
            .get(&token)
            .cloned()
            .ok_or(Reason::UnknownToken)?;
        let room = rooms
            .by_code
            .get_mut(&place.code)
            .ok_or(Reason::UnknownRoom)?;
        room.reconnect(place.player, outbox);
        tracing::info!(room = %place.code, player = %place.player, "Player reconnected");

        if !room.is_host(place.player) {
            let place_ = place.clone();
            self.after(self.config.snapshot_timeout(), move |rooms| {
                if let Some(room) = rooms.by_code.get_mut(&place_.code) {
                    room.abort_resync(place_.player, connection);
                }
            });
        }
        Ok(place)
    }

    pub fn on_request(&self, place: &Place, request: Request, payload: Bytes) {
        let mut rooms = self.rooms();
        let Some(room) = rooms.by_code.get_mut(&place.code) else {
            return;
        };
        match request {
            Request::Send { to } => room.forward(place.player, to, &payload),
            Request::Snapshot { to, up_to_seq } if room.is_host(place.player) => {
                room.send_snapshot(to, up_to_seq, &payload)
            }
            Request::Leave => {
                tracing::info!(room = %place.code, player = %place.player, "Player left");
                let removal = room.leave(place.player);
                rooms.forget(&place.code, removal);
            }
            Request::Pong => {}
            request => tracing::debug!(room = %place.code, ?request, "Unexpected request"),
        }
    }

    /// The player has the grace period to come back
    pub fn on_disconnected(self: &Arc<Self>, place: &Place, connection: ConnectionId) {
        let mut rooms = self.rooms();
        let Some(room) = rooms.by_code.get_mut(&place.code) else {
            return;
        };
        if !room.disconnect(place.player, connection) {
            return;
        }
        tracing::info!(room = %place.code, player = %place.player, "Player disconnected");

        let place = place.clone();
        self.after(self.config.grace(), move |rooms| {
            if let Some(room) = rooms.by_code.get_mut(&place.code) {
                let removal = room.expire(place.player, connection);
                rooms.forget(&place.code, removal);
            }
        });
    }

    fn after(self: &Arc<Self>, delay: Duration, action: impl FnOnce(&mut Rooms) + Send + 'static) {
        let relay = self.clone();
        tokio::spawn(async move {
            tokio::time::sleep(delay).await;
            action(&mut relay.rooms());
        });
    }
}

impl Rooms {
    fn forget(&mut self, code: &RoomCode, removal: Removal) {
        match removal {
            Removal::Nothing => {}
            Removal::Player(token) => {
                self.places.remove(&token);
            }
            Removal::Room => {
                if let Some(room) = self.by_code.remove(code) {
                    for token in room.tokens() {
                        self.places.remove(&token);
                    }
                    tracing::info!(room = %code, "Room closed");
                }
            }
        }
    }
}
