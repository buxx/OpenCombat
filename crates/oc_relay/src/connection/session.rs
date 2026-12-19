use std::{
    sync::{Arc, atomic::Ordering},
    time::Instant,
};

use bytes::{Bytes, BytesMut};
use futures_util::{SinkExt, StreamExt};
use tokio::sync::mpsc;
use tokio_util::sync::CancellationToken;

use super::Transport;
use crate::{
    outbox::Outgoing,
    protocol::{Notice, Reason, Request, decode, encode},
    rate::RateLimit,
    relay::{Place, Relay},
};

/// A seated connection
pub struct Session<'a> {
    pub relay: &'a Arc<Relay>,
    pub place: &'a Place,
    pub transport: &'a mut Transport,
    pub outgoing: mpsc::Receiver<Outgoing>,
    pub rate: RateLimit,
    pub last_received: Instant,
}

impl Session<'_> {
    /// Transmit until the connection ends. Returns why the relay ends it, if so.
    pub async fn run(
        mut self,
        shutdown: &CancellationToken,
        lagging: &CancellationToken,
    ) -> Option<Reason> {
        let mut ping = tokio::time::interval(self.relay.config.ping_interval());

        loop {
            tokio::select! {
                _ = shutdown.cancelled() => return Some(Reason::Shutdown),
                _ = lagging.cancelled() => return Some(Reason::Lagging),
                frame = self.transport.next() => {
                    let Some(Ok(frame)) = frame else { return None };
                    if let Err(reason) = self.receive(frame) {
                        return Some(reason);
                    }
                }
                outgoing = self.outgoing.recv() => match outgoing {
                    Some(Outgoing::Frame(frame)) => self.write(frame).await.ok()?,
                    Some(Outgoing::Close(reason)) => return Some(reason),
                    None => return None,
                },
                _ = ping.tick() => {
                    if self.last_received.elapsed() > self.relay.config.ping_timeout() {
                        tracing::debug!(room = %self.place.code, player = %self.place.player, "Connection is dead");
                        return None;
                    }
                    self.write(encode(&Notice::Ping, &[])).await.ok()?;
                }
            }
        }
    }

    fn receive(&mut self, frame: BytesMut) -> Result<(), Reason> {
        self.last_received = Instant::now();
        let size = frame.len() as u64;
        self.relay.bytes_in.fetch_add(size, Ordering::Relaxed);
        if !self.rate.allow(size) {
            return Err(Reason::RateLimited);
        }
        match decode::<Request>(frame) {
            Ok((request, payload)) => self.relay.on_request(self.place, request, payload),
            Err(error) => tracing::debug!(%error, "Ignore invalid frame"),
        }
        Ok(())
    }

    async fn write(&mut self, frame: Bytes) -> std::io::Result<()> {
        let size = frame.len() as u64;
        self.relay.bytes_out.fetch_add(size, Ordering::Relaxed);
        self.transport.send(frame).await
    }
}
