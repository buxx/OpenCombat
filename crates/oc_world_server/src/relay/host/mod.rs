//! World server side: the room host

use std::{
    net::SocketAddr,
    sync::{
        Arc, Mutex, PoisonError,
        mpsc::{Receiver, Sender, channel},
    },
};

use oc_relay::{
    client::{Error, Hello, Member, Writer},
    protocol::{PlayerId, RoomCode},
};

use crate::{bridge::Event, network::EncodeCache, utils::context::Outgoing};

mod room;
use room::Room;

/// Room created on the relay. Players are identified by their relay id.
pub struct HostedRoom {
    pub code: RoomCode,
    /// Players events, for the runner
    pub input: Receiver<Event<PlayerId>>,
    /// Messages for players, from the runner
    pub output: Sender<Outgoing<PlayerId>>,
}

/// Create a room on `relay`, with `code` if any (else chosen by the relay)
pub fn open_room(relay: SocketAddr, code: Option<RoomCode>) -> Result<HostedRoom, Error> {
    let (member, welcome) = Member::join(relay, Hello::Create(code))?;
    tracing::info!("Relay room code: {}", welcome.code);

    let room = Arc::new(Mutex::new(Room::new(welcome.seq)));
    let (input_tx, input) = channel();
    let (output, output_rx) = channel();
    let writer = member.writer();
    {
        let room = room.clone();
        std::thread::spawn(move || receive_from_players(member, room, input_tx));
    }
    std::thread::spawn(move || send_to_players(output_rx, room, writer));

    Ok(HostedRoom {
        code: welcome.code,
        input,
        output,
    })
}

fn receive_from_players(
    mut member: Member,
    room: Arc<Mutex<Room>>,
    input: Sender<Event<PlayerId>>,
) {
    loop {
        let lost = |error: &_| tracing::warn!(%error, "Relay connection lost, reconnecting");
        let (notice, payload) = match member.recv(lost) {
            Ok(received) => received,
            Err(error) => return tracing::error!(%error, "Relay room ended"),
        };
        for event in room
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .on_notice(notice, &payload)
        {
            if input.send(event).is_err() {
                return;
            }
        }
    }
}

fn send_to_players(output: Receiver<Outgoing<PlayerId>>, room: Arc<Mutex<Room>>, writer: Writer) {
    let mut cache = EncodeCache::default();

    while let Ok((player, message)) = output.recv() {
        let request = room
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .request_for(player, &message);
        let Some(bytes) = cache.encode(&message) else {
            continue;
        };
        if let Err(error) = writer.send(&request, &bytes) {
            tracing::debug!(%error, %player, "Message not sent to relay");
        }
    }
}
