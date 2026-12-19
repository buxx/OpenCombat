use std::collections::BTreeSet;

use oc_geo::region::WorldRegionIndex;
use oc_network::{ToClient, ToServer};
use oc_relay::{
    client::Writer,
    protocol::{Notice, PlayerId, Request, Target},
};
use oc_root::{
    format::{decode, encode},
    identity::Identity,
};

use super::FromRelay;

/// What is needed to ask again what the player was following
pub struct Session {
    writer: Writer,
    host: PlayerId,
    identity: Option<Identity>,
    regions: BTreeSet<WorldRegionIndex>,
}

impl Session {
    pub fn new(writer: Writer, host: PlayerId) -> Self {
        Self {
            writer,
            host,
            identity: None,
            regions: BTreeSet::new(),
        }
    }

    pub fn send(&mut self, message: &ToServer) {
        self.remember(message);
        let bytes = encode(message).expect("network messages are encodable");
        let request = Request::Send {
            to: Target::Player(self.host),
        };
        if let Err(error) = self.writer.send(&request, &bytes) {
            tracing::debug!(%error, "Message not sent to relay");
        }
    }

    fn remember(&mut self, message: &ToServer) {
        match message {
            ToServer::RequestInit(identity) => self.identity = Some(identity.clone()),
            ToServer::ListenRegion(region) => {
                self.regions.insert(*region);
            }
            ToServer::ForgotRegion(region) => {
                self.regions.remove(region);
            }
            _ => {}
        }
    }

    /// A received game state is a fresh start for the host: ask again what was followed
    fn ask_again(&mut self) {
        let init = self.identity.clone().map(ToServer::RequestInit);
        let regions = std::mem::take(&mut self.regions);
        let listens = regions.into_iter().map(ToServer::ListenRegion);
        for message in init.into_iter().chain(listens) {
            self.send(&message);
        }
    }

    pub fn on_notice(&mut self, notice: Notice, payload: &[u8]) -> Option<FromRelay> {
        match notice {
            Notice::Message(_) => decode_message(payload),
            Notice::Snapshot { .. } => {
                self.ask_again();
                Some(FromRelay::Resynced)
            }
            Notice::HostLost => Some(FromRelay::HostLost),
            Notice::HostBack => Some(FromRelay::HostBack),
            notice => {
                tracing::debug!(?notice, "Ignored relay notice");
                None
            }
        }
    }
}

fn decode_message(payload: &[u8]) -> Option<FromRelay> {
    match decode::<ToClient>(payload) {
        Ok(message) => Some(FromRelay::Message(Box::new(message))),
        Err(error) => {
            tracing::warn!(%error, "Invalid message from host");
            None
        }
    }
}
