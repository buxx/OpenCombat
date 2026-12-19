use bytes::BytesMut;
use tokio::sync::mpsc;
use tokio_util::sync::CancellationToken;

use super::*;
use crate::{
    outbox::{OUTBOX_CAPACITY, Outgoing},
    protocol::decode,
};

struct Peer {
    outbox: Outbox,
    receiver: mpsc::Receiver<Outgoing>,
}

impl Peer {
    fn new(connection: u64) -> Self {
        let (sender, receiver) = mpsc::channel(OUTBOX_CAPACITY);
        let outbox = Outbox::new(ConnectionId(connection), sender, CancellationToken::new());
        Self { outbox, receiver }
    }

    /// Notices received so far, with their payload
    fn received(&mut self) -> Vec<(Notice, Vec<u8>)> {
        let mut received = vec![];
        while let Ok(outgoing) = self.receiver.try_recv() {
            received.push(match outgoing {
                Outgoing::Frame(frame) => {
                    let (notice, payload) = decode::<Notice>(BytesMut::from(&frame[..])).unwrap();
                    (notice, payload.to_vec())
                }
                Outgoing::Close(reason) => (Notice::Closed(reason), vec![]),
            });
        }
        received
    }

    fn messages(&mut self) -> Vec<Vec<u8>> {
        self.received()
            .into_iter()
            .filter_map(|(notice, payload)| match notice {
                Notice::Message(_) | Notice::Snapshot { .. } => Some(payload),
                _ => None,
            })
            .collect()
    }
}

fn limits(players: usize) -> Limits {
    Limits {
        players,
        resync_buffer: 1024,
    }
}

fn room_with_two_clients() -> (Room, Peer, Peer, Peer) {
    let (mut host, mut a, mut b) = (Peer::new(1), Peer::new(2), Peer::new(3));
    let mut room = Room::open(
        RoomCode("CODE".into()),
        limits(3),
        Token(1),
        host.outbox.clone(),
    );
    room.add_client(Token(2), a.outbox.clone()).unwrap();
    room.add_client(Token(3), b.outbox.clone()).unwrap();
    host.received();
    a.received();
    b.received();
    (room, host, a, b)
}

#[test]
fn test_message_to_all_reaches_others_with_order() {
    let (mut room, mut host, mut a, mut b) = room_with_two_clients();

    room.forward(PlayerId(1), Target::All, b"one");
    room.forward(PlayerId(1), Target::All, b"two");

    assert_eq!(a.messages(), vec![b"one".to_vec(), b"two".to_vec()]);
    assert_eq!(b.messages(), vec![b"one".to_vec(), b"two".to_vec()]);
    assert!(host.messages().is_empty());
}

#[test]
fn test_room_is_full() {
    let (mut room, ..) = room_with_two_clients();

    assert!(room.add_client(Token(4), Peer::new(4).outbox).is_none());
}

#[test]
fn test_reconnected_client_receives_snapshot_then_newer_messages() {
    let (mut room, mut host, mut a, _b) = room_with_two_clients();
    room.disconnect(PlayerId(2), ConnectionId(2));
    let mut a2 = Peer::new(4);

    room.reconnect(PlayerId(2), a2.outbox.clone());
    let reconnected_seq = match host.received().last() {
        Some((Notice::Presence { seq, .. }, _)) => *seq,
        other => panic!("Expected presence, got {other:?}"),
    };
    room.forward(PlayerId(1), Target::Player(PlayerId(2)), b"included");
    room.forward(PlayerId(1), Target::Player(PlayerId(2)), b"newer");
    room.send_snapshot(PlayerId(2), reconnected_seq.next(), b"state");
    room.forward(PlayerId(1), Target::Player(PlayerId(2)), b"after");

    assert!(a.messages().is_empty());
    assert_eq!(
        a2.messages(),
        vec![b"state".to_vec(), b"newer".to_vec(), b"after".to_vec()]
    );
}

#[test]
fn test_resync_buffer_overflow_closes_connection() {
    let (mut room, _host, _a, _b) = room_with_two_clients();
    room.disconnect(PlayerId(2), ConnectionId(2));
    let mut a2 = Peer::new(4);
    room.reconnect(PlayerId(2), a2.outbox.clone());

    room.forward(PlayerId(1), Target::Player(PlayerId(2)), &[0; 2048]);

    let last = a2.received().pop().map(|(notice, _)| notice);
    assert_eq!(last, Some(Notice::Closed(Reason::Lagging)));
}

#[test]
fn test_host_lost_pauses_room() {
    let (mut room, _host, mut a, _b) = room_with_two_clients();

    room.disconnect(PlayerId(1), ConnectionId(1));
    room.forward(PlayerId(2), Target::All, b"lost");

    let notices: Vec<_> = a.received().into_iter().map(|(n, _)| n).collect();
    assert_eq!(notices, vec![Notice::HostLost]);
}

#[test]
fn test_host_back_resumes_room() {
    let (mut room, _host, mut a, _b) = room_with_two_clients();
    room.disconnect(PlayerId(1), ConnectionId(1));
    let host2 = Peer::new(4);

    room.reconnect(PlayerId(1), host2.outbox.clone());
    room.forward(PlayerId(1), Target::All, b"back");

    let received = a.received();
    assert_eq!(received[1].0, Notice::HostBack);
    assert_eq!(received[2].1, b"back".to_vec());
}

#[test]
fn test_old_connection_disconnection_is_ignored() {
    let (mut room, _host, _a, _b) = room_with_two_clients();
    room.disconnect(PlayerId(2), ConnectionId(2));
    room.reconnect(PlayerId(2), Peer::new(4).outbox);

    assert!(!room.disconnect(PlayerId(2), ConnectionId(2)));
    assert_eq!(room.expire(PlayerId(2), ConnectionId(2)), Removal::Nothing);
}

#[test]
fn test_client_not_back_in_time_is_removed() {
    let (mut room, mut host, ..) = room_with_two_clients();
    room.disconnect(PlayerId(2), ConnectionId(2));

    assert_eq!(
        room.expire(PlayerId(2), ConnectionId(2)),
        Removal::Player(Token(2))
    );
    let changes: Vec<_> = host
        .received()
        .into_iter()
        .filter_map(|(notice, _)| match notice {
            Notice::Presence { change, .. } => Some(change),
            _ => None,
        })
        .collect();
    assert_eq!(changes, vec![Presence::Disconnected, Presence::Left]);
}

#[test]
fn test_host_not_back_in_time_closes_room() {
    let (mut room, _host, mut a, _b) = room_with_two_clients();
    room.disconnect(PlayerId(1), ConnectionId(1));

    assert_eq!(room.expire(PlayerId(1), ConnectionId(1)), Removal::Room);
    let last = a.received().pop().map(|(notice, _)| notice);
    assert_eq!(last, Some(Notice::Closed(Reason::RoomClosed)));
}
