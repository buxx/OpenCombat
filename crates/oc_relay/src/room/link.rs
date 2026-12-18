use bytes::Bytes;

use crate::{
    outbox::{ConnectionId, Outbox},
    protocol::{Reason, Seq, Token},
};

pub struct Seat {
    pub token: Token,
    pub link: Link,
}

pub enum Link {
    Online(Outbox),
    /// Reconnected, waiting for the game state: messages for it are kept aside
    Resyncing {
        outbox: Outbox,
        pending: Vec<(Seq, Bytes)>,
        pending_bytes: usize,
    },
    /// Disconnected, by given connection
    Offline(ConnectionId),
}

impl Link {
    pub fn resyncing(outbox: Outbox) -> Self {
        Link::Resyncing {
            outbox,
            pending: vec![],
            pending_bytes: 0,
        }
    }

    pub fn outbox(&self) -> Option<&Outbox> {
        match self {
            Link::Online(outbox) | Link::Resyncing { outbox, .. } => Some(outbox),
            Link::Offline(_) => None,
        }
    }

    pub fn connection(&self) -> ConnectionId {
        match self {
            Link::Online(outbox) | Link::Resyncing { outbox, .. } => outbox.connection,
            Link::Offline(connection) => *connection,
        }
    }

    /// Send a sequenced frame, or keep it aside while resyncing
    pub fn deliver(&mut self, seq: Seq, frame: Bytes, buffer_limit: usize) {
        match self {
            Link::Online(outbox) => outbox.push(frame),
            Link::Resyncing {
                outbox,
                pending,
                pending_bytes,
            } => {
                *pending_bytes += frame.len();
                pending.push((seq, frame));
                if *pending_bytes > buffer_limit {
                    outbox.close(Reason::Lagging);
                }
            }
            Link::Offline(_) => {}
        }
    }

    /// Back online: returns what was kept aside
    pub fn end_resync(&mut self) -> Vec<(Seq, Bytes)> {
        let Link::Resyncing {
            outbox, pending, ..
        } = self
        else {
            return vec![];
        };
        let pending = std::mem::take(pending);
        *self = Link::Online(outbox.clone());
        pending
    }
}
