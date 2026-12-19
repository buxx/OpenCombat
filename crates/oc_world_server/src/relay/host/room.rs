use std::collections::{BTreeSet, HashSet};

use oc_network::{ToClient, ToServer};
use oc_relay::protocol::{Notice, PlayerId, Presence, Request, Seq, Target};
use oc_root::format::decode;

use crate::bridge::Event;

/// What the host knows about its room
pub struct Room {
    /// Last sequence received: game state sent now includes everything up to it
    last_seq: Seq,
    players: BTreeSet<PlayerId>,
    /// Players waiting for the game state (the first message sent to a connected player)
    resyncing: HashSet<PlayerId>,
}

impl Room {
    pub fn new(last_seq: Seq) -> Self {
        Self {
            last_seq,
            players: BTreeSet::new(),
            resyncing: HashSet::new(),
        }
    }

    pub fn on_notice(&mut self, notice: Notice, payload: &[u8]) -> Vec<Event<PlayerId>> {
        match notice {
            Notice::Message(header) => {
                self.last_seq = header.seq;
                decode_message(header.from, payload).into_iter().collect()
            }
            Notice::Presence {
                seq,
                player,
                change,
            } => {
                self.last_seq = seq;
                self.on_presence(player, change)
            }
            Notice::HostBack => self.resync_all(),
            notice => {
                tracing::debug!(?notice, "Ignored relay notice");
                vec![]
            }
        }
    }

    fn on_presence(&mut self, player: PlayerId, change: Presence) -> Vec<Event<PlayerId>> {
        tracing::info!(%player, ?change, "Player presence");
        match change {
            Presence::Joined => {
                self.players.insert(player);
                vec![Event::Connected(player)]
            }
            Presence::Reconnected => {
                self.players.insert(player);
                self.resyncing.insert(player);
                vec![Event::Connected(player)]
            }
            Presence::Disconnected | Presence::Left => {
                self.players.remove(&player);
                self.resyncing.remove(&player);
                vec![Event::Disconnected(player)]
            }
        }
    }

    /// Host back after a loss: players may have missed messages, they start over from a game state
    fn resync_all(&mut self) -> Vec<Event<PlayerId>> {
        self.resyncing.extend(self.players.iter().copied());
        self.players
            .iter()
            .flat_map(|player| [Event::Disconnected(*player), Event::Connected(*player)])
            .collect()
    }

    /// Game config is the game state for a resyncing player
    pub fn request_for(&mut self, player: PlayerId, message: &ToClient) -> Request {
        let is_game_state = matches!(message, ToClient::GameConfig(_));
        if is_game_state && self.resyncing.remove(&player) {
            return Request::Snapshot {
                to: player,
                up_to_seq: self.last_seq,
            };
        }
        Request::Send {
            to: Target::Player(player),
        }
    }
}

fn decode_message(player: PlayerId, payload: &[u8]) -> Option<Event<PlayerId>> {
    match decode::<ToServer>(payload) {
        Ok(message) => Some(Event::Message(player, message)),
        Err(error) => {
            tracing::warn!(%error, %player, "Invalid message");
            None
        }
    }
}
