mod link;
#[cfg(test)]
mod tests;

use std::collections::BTreeMap;

use bytes::Bytes;
use link::{Link, Seat};

use crate::{
    outbox::{ConnectionId, Outbox},
    protocol::{
        Header, Notice, PlayerId, Presence, Reason, RoomCode, Seq, Target, Token, Welcome, encode,
    },
};

const HOST: PlayerId = PlayerId(1);

#[derive(Debug, Clone, Copy)]
pub struct Limits {
    /// Players, host included
    pub players: usize,
    /// Bytes kept aside for a resyncing player
    pub resync_buffer: usize,
}

/// A host and its clients. Gives an order (sequence) to every message and presence change.
pub struct Room {
    pub code: RoomCode,
    limits: Limits,
    seats: BTreeMap<PlayerId, Seat>,
    next_player: PlayerId,
    last_seq: Seq,
    /// Host is lost: nothing is transmitted
    paused: bool,
}

/// What removing a player did
#[derive(Debug, PartialEq)]
pub enum Removal {
    Nothing,
    Player(Token),
    Room,
}

impl Room {
    pub fn open(code: RoomCode, limits: Limits, host_token: Token, outbox: Outbox) -> Self {
        let mut room = Self {
            code,
            limits,
            seats: BTreeMap::new(),
            next_player: HOST,
            last_seq: Seq(0),
            paused: false,
        };
        room.take_seat(host_token, outbox);
        room
    }

    pub fn is_host(&self, player: PlayerId) -> bool {
        player == HOST
    }

    pub fn connected_players(&self) -> usize {
        self.seats
            .values()
            .filter(|s| s.link.outbox().is_some())
            .count()
    }

    pub fn tokens(&self) -> impl Iterator<Item = Token> + '_ {
        self.seats.values().map(|seat| seat.token)
    }

    pub fn add_client(&mut self, token: Token, outbox: Outbox) -> Option<PlayerId> {
        if self.seats.len() >= self.limits.players {
            return None;
        }
        let player = self.take_seat(token, outbox);
        self.announce(player, Presence::Joined);
        Some(player)
    }

    fn take_seat(&mut self, token: Token, outbox: Outbox) -> PlayerId {
        let player = self.next_player;
        self.next_player = player.next();
        let link = Link::Online(outbox);
        self.seats.insert(player, Seat { token, link });
        self.welcome(player);
        player
    }

    fn welcome(&self, player: PlayerId) {
        let welcome = Welcome {
            code: self.code.clone(),
            player,
            host: HOST,
            token: self.seats[&player].token,
            players: self.others(player).collect(),
            seq: self.last_seq,
        };
        self.push(player, encode(&Notice::Welcome(welcome), &[]));
    }

    fn others(&self, player: PlayerId) -> impl Iterator<Item = PlayerId> + '_ {
        self.seats.keys().copied().filter(move |p| *p != player)
    }

    fn next_seq(&mut self) -> Seq {
        self.last_seq = self.last_seq.next();
        self.last_seq
    }

    pub fn forward(&mut self, from: PlayerId, to: Target, payload: &[u8]) {
        if self.paused {
            return;
        }
        let seq = self.next_seq();
        let frame = encode(&Notice::Message(Header { from, to, seq }), payload);
        match to {
            Target::Player(player) => self.deliver(&[player], seq, frame),
            Target::All => self.deliver(&self.others(from).collect::<Vec<_>>(), seq, frame),
        }
    }

    fn announce(&mut self, player: PlayerId, change: Presence) {
        let seq = self.next_seq();
        let frame = encode(
            &Notice::Presence {
                seq,
                player,
                change,
            },
            &[],
        );
        self.deliver(&self.others(player).collect::<Vec<_>>(), seq, frame);
    }

    fn deliver(&mut self, players: &[PlayerId], seq: Seq, frame: Bytes) {
        let limit = self.limits.resync_buffer;
        for player in players {
            if let Some(seat) = self.seats.get_mut(player) {
                seat.link.deliver(seq, frame.clone(), limit);
            }
        }
    }

    /// Send an unsequenced frame
    fn push(&self, player: PlayerId, frame: Bytes) {
        if let Some(outbox) = self.seats.get(&player).and_then(|s| s.link.outbox()) {
            outbox.push(frame);
        }
    }

    fn push_to_all(&self, notice: &Notice) {
        let frame = encode(notice, &[]);
        for player in self.seats.keys() {
            self.push(*player, frame.clone());
        }
    }

    /// Returns false if the connection was not the player one anymore
    pub fn disconnect(&mut self, player: PlayerId, connection: ConnectionId) -> bool {
        let Some(seat) = self.seats.get_mut(&player) else {
            return false;
        };
        if seat.link.connection() != connection {
            return false;
        }
        seat.link = Link::Offline(connection);

        match self.is_host(player) {
            true => self.pause(),
            false => self.announce(player, Presence::Disconnected),
        }
        true
    }

    /// Host is lost: nothing is transmitted until it is back
    fn pause(&mut self) {
        self.paused = true;
        self.push_to_all(&Notice::HostLost);
    }

    /// A host is back as it left; a client waits for the game state, from the host
    pub fn reconnect(&mut self, player: PlayerId, outbox: Outbox) {
        let is_host = self.is_host(player);
        let Some(seat) = self.seats.get_mut(&player) else {
            return;
        };
        if let Some(previous) = seat.link.outbox() {
            previous.close(Reason::Replaced);
        }
        seat.link = match is_host {
            true => Link::Online(outbox),
            false => Link::resyncing(outbox),
        };

        self.welcome(player);
        match is_host {
            true => self.resume(),
            false => self.announce(player, Presence::Reconnected),
        }
    }

    fn resume(&mut self) {
        self.paused = false;
        self.push_to_all(&Notice::HostBack);
    }

    /// Send the game state, then messages kept aside which are not part of it
    pub fn send_snapshot(&mut self, to: PlayerId, up_to_seq: Seq, state: &[u8]) {
        let Some(seat) = self.seats.get_mut(&to) else {
            return;
        };
        let pending = seat.link.end_resync();
        let Some(outbox) = seat.link.outbox() else {
            return;
        };

        outbox.push(encode(&Notice::Snapshot { up_to_seq }, state));
        for (_, frame) in pending.into_iter().filter(|(seq, _)| *seq > up_to_seq) {
            outbox.push(frame);
        }
    }

    /// Close the connection of a player still waiting for its game state
    pub fn abort_resync(&mut self, player: PlayerId, connection: ConnectionId) {
        if let Some(Seat {
            link: Link::Resyncing { outbox, .. },
            ..
        }) = self.seats.get(&player)
            && outbox.connection == connection
        {
            outbox.close(Reason::SnapshotTimeout);
        }
    }

    /// Grace period of a disconnection ended: remove the player if still disconnected
    pub fn expire(&mut self, player: PlayerId, connection: ConnectionId) -> Removal {
        match self.seats.get(&player).map(|seat| &seat.link) {
            Some(Link::Offline(offline)) if *offline == connection => self.leave(player),
            _ => Removal::Nothing,
        }
    }

    /// Without its host, or without connected players, the room is closed
    pub fn leave(&mut self, player: PlayerId) -> Removal {
        if self.is_host(player) {
            self.close(Reason::RoomClosed);
            return Removal::Room;
        }
        let Some(seat) = self.seats.remove(&player) else {
            return Removal::Nothing;
        };
        self.announce(player, Presence::Left);
        if self.connected_players() == 0 {
            self.close(Reason::RoomClosed);
            return Removal::Room;
        }
        Removal::Player(seat.token)
    }

    pub fn close(&self, reason: Reason) {
        for seat in self.seats.values() {
            if let Some(outbox) = seat.link.outbox() {
                outbox.close(reason.clone());
            }
        }
    }
}
