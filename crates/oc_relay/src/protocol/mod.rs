use std::fmt;

use serde::{Deserialize, Serialize};

mod frame;
pub use frame::{InvalidFrame, decode, encode};

/// Checked when a connection opens: both sides must speak the same protocol
pub const PROTOCOL_VERSION: u16 = 2;
const CODE_ALPHABET: &[u8] = b"ABCDEFGHJKLMNPQRSTUVWXYZ23456789";
const CODE_LENGTH: usize = 6;

/// Player identifier, unique in its room
#[derive(Serialize, Deserialize, Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct PlayerId(pub u32);

impl PlayerId {
    pub fn next(self) -> Self {
        Self(self.0 + 1)
    }
}

impl fmt::Display for PlayerId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.0.fmt(f)
    }
}

/// Order of messages in a room, fixed by the relay
#[derive(
    Serialize, Deserialize, Debug, Default, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash,
)]
pub struct Seq(pub u64);

impl Seq {
    pub fn next(self) -> Self {
        Self(self.0 + 1)
    }
}

impl fmt::Display for Seq {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.0.fmt(f)
    }
}

/// Secret given to a player to take back its place after a disconnection
#[derive(Serialize, Deserialize, Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Token(pub u128);

/// Short code shared by players to join a room
#[derive(Serialize, Deserialize, Debug, Clone, PartialEq, Eq, Hash)]
pub struct RoomCode(pub String);

impl RoomCode {
    /// Short and readable (no ambiguous characters)
    pub fn random() -> Self {
        let code = (0..CODE_LENGTH)
            .map(|_| CODE_ALPHABET[fastrand::usize(..CODE_ALPHABET.len())] as char)
            .collect();
        Self(code)
    }
}

impl fmt::Display for RoomCode {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

#[derive(Serialize, Deserialize, Debug, Clone, Copy, PartialEq, Eq)]
pub enum Target {
    Player(PlayerId),
    /// All players of the room, except the sender
    All,
}

#[derive(Serialize, Deserialize, Debug, Clone, Copy, PartialEq, Eq)]
pub struct Header {
    pub from: PlayerId,
    pub to: Target,
    pub seq: Seq,
}

/// From a player to the relay
#[derive(Serialize, Deserialize, Debug, Clone, PartialEq, Eq)]
pub enum Request {
    /// First request of a connection: create a room, as its host. With a code, the room takes it
    /// (if no other room has it), else the relay chooses one.
    Create {
        version: u16,
        code: Option<RoomCode>,
    },
    /// First request of a connection: join a room, as a client
    Join {
        version: u16,
        code: RoomCode,
    },
    /// First request of a connection: take back a place left by a disconnection
    Reconnect {
        version: u16,
        token: Token,
    },
    Leave,
    /// Followed by the payload to transmit
    Send {
        to: Target,
    },
    /// Host only. Followed by the whole game state, up to (and including) the given sequence.
    Snapshot {
        to: PlayerId,
        up_to_seq: Seq,
    },
    Pong,
}

/// From the relay to a player
#[derive(Serialize, Deserialize, Debug, Clone, PartialEq, Eq)]
pub enum Notice {
    /// Answer to the first request of a connection
    Welcome(Welcome),
    /// Followed by the transmitted payload
    Message(Header),
    /// Followed by the whole game state, from the host
    Snapshot {
        up_to_seq: Seq,
    },
    Presence {
        seq: Seq,
        player: PlayerId,
        change: Presence,
    },
    HostLost,
    HostBack,
    Ping,
    /// Last notice of a connection
    Closed(Reason),
}

#[derive(Serialize, Deserialize, Debug, Clone, PartialEq, Eq)]
pub struct Welcome {
    pub code: RoomCode,
    pub player: PlayerId,
    pub host: PlayerId,
    pub token: Token,
    /// Other players of the room
    pub players: Vec<PlayerId>,
    /// Last sequence of the room
    pub seq: Seq,
}

#[derive(Serialize, Deserialize, Debug, Clone, Copy, PartialEq, Eq)]
pub enum Presence {
    Joined,
    Left,
    Disconnected,
    Reconnected,
}

/// Why the relay closes a connection
#[derive(Serialize, Deserialize, Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum Reason {
    #[error("protocol version {0} expected")]
    Version(u16),
    #[error("handshake expected")]
    Handshake,
    #[error("unknown room")]
    UnknownRoom,
    #[error("room code already taken")]
    CodeTaken,
    #[error("room is full")]
    RoomFull,
    #[error("too many rooms")]
    TooManyRooms,
    #[error("too many connections")]
    TooManyConnections,
    #[error("unknown token")]
    UnknownToken,
    #[error("rate limit exceeded")]
    RateLimited,
    #[error("too much late messages")]
    Lagging,
    #[error("game state not received in time")]
    SnapshotTimeout,
    #[error("connection replaced by a new one")]
    Replaced,
    #[error("room closed")]
    RoomClosed,
    #[error("relay is shutting down")]
    Shutdown,
}
