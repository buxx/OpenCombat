use bytes::Bytes;
use tokio::sync::mpsc;
use tokio_util::sync::CancellationToken;

use crate::protocol::Reason;

/// Identifies a connection: a player keeps its place across connections, not its connection
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct ConnectionId(pub u64);

/// Frames waiting to be written to a connection, before it is considered too slow
pub const OUTBOX_CAPACITY: usize = 4096;

pub enum Outgoing {
    Frame(Bytes),
    Close(Reason),
}

/// Sending side of a connection. Never blocks: a connection too slow to empty it is closed.
#[derive(Clone)]
pub struct Outbox {
    pub connection: ConnectionId,
    sender: mpsc::Sender<Outgoing>,
    /// Cancelled when the connection can't keep up
    lagging: CancellationToken,
}

impl Outbox {
    pub fn new(
        connection: ConnectionId,
        sender: mpsc::Sender<Outgoing>,
        lagging: CancellationToken,
    ) -> Self {
        Self {
            connection,
            sender,
            lagging,
        }
    }

    pub fn push(&self, frame: Bytes) {
        self.enqueue(Outgoing::Frame(frame));
    }

    /// Send the reason, then close the connection
    pub fn close(&self, reason: Reason) {
        self.enqueue(Outgoing::Close(reason));
    }

    fn enqueue(&self, outgoing: Outgoing) {
        if self.sender.try_send(outgoing).is_err() {
            self.lagging.cancel();
        }
    }
}
