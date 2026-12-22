use oc_root::format::{decode, encode};
use std::{
    net::SocketAddr,
    sync::mpsc::{Receiver, Sender},
    time::Duration,
};

use bevy::prelude::*;
use message_io::{
    network::Endpoint,
    node::{self, NodeEvent, NodeHandler},
};
use message_io::{
    network::{NetEvent, Transport},
    node::NodeListener,
};
use oc_network::{ToClient, ToServer};
use oc_relay::protocol::RoomCode;
use oc_utils::{error::OkOrLogError, unwrap_or_log};

use crate::network::{
    connect::{on_connect, on_connected, on_failed_to_connect},
    input::{NetworkMessageReceiver, on_network_message},
};
use crate::network::{input::NetworkMessage, output::ToServerSender};

use oc_world_server::relay::client::{FromRelay, RelayClient, join_when_open};
use state::State;

/// Time the battle host has to open its relay room (it prepares its files before)
const ROOM_OPENING: Duration = Duration::from_secs(300);

use crate::network::{input::network_message_router, output::on_to_server};

pub mod connect;
pub mod input;
pub mod output;
pub mod replay;
pub mod state;

#[derive(Default)]
pub struct NetworkPlugin;

impl NetworkPlugin {}

impl Plugin for NetworkPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<State>()
            .init_resource::<NetworkMessageReceiver>()
            .init_resource::<ToServerSender>()
            .add_observer(on_connect)
            .add_observer(on_connected)
            .add_observer(on_failed_to_connect)
            .add_observer(on_network_message)
            .add_observer(on_to_server)
            .add_systems(Update, network_message_router);
    }
}

pub fn start_network(
    host: SocketAddr,
    input: Sender<NetworkMessage>,
    output: Receiver<ToServer>,
) -> Result<(), String> {
    let (handler, listener) = node::split::<()>();
    let (server, _) = handler
        .network()
        .connect(Transport::FramedTcp, host)
        .map_err(|e| format!("Failed to connect {host}: {e}"))?;

    std::thread::spawn(move || listen(host, listener, input).ok_or_log());
    std::thread::spawn(move || send(handler, server, output).ok_or_log());

    Ok(())
}

/// Join a relay room (waiting for its host to open it), then forward messages both ways. The
/// relay client reconnects by itself: the game only sees messages.
pub fn start_relay_network(
    relay: SocketAddr,
    code: RoomCode,
    input: Sender<NetworkMessage>,
    output: Receiver<ToServer>,
) {
    std::thread::spawn(move || match join_when_open(relay, code, ROOM_OPENING) {
        Ok(client) => {
            input.send(NetworkMessage::Connected).ok_or_log();
            let to_server = client.to_server.clone();
            std::thread::spawn(move || forward_to_host(output, to_server));
            forward_from_host(client, input);
        }
        Err(error) => {
            tracing::error!("Join relay room on {relay}: {error}");
            input.send(NetworkMessage::FailToConnect).ok_or_log();
        }
    });
}

fn forward_to_host(output: Receiver<ToServer>, to_server: Sender<ToServer>) {
    while let Ok(message) = output.recv() {
        if to_server.send(message).is_err() {
            return;
        }
    }
}

fn forward_from_host(client: RelayClient, input: Sender<NetworkMessage>) {
    while let Ok(event) = client.messages.recv() {
        let message = match event {
            FromRelay::Message(message) => NetworkMessage::Message(message),
            FromRelay::Closed(reason) => {
                tracing::info!("Relay room closed: {reason}");
                NetworkMessage::Disconnected
            }
            event => {
                tracing::info!("Relay: {event:?}");
                continue;
            }
        };
        if input.send(message).is_err() {
            return;
        }
    }
}

fn listen(
    host: SocketAddr,
    listener: NodeListener<()>,
    input: Sender<NetworkMessage>,
) -> Result<(), Box<dyn std::error::Error>> {
    listener.for_each(move |event| match event {
        NodeEvent::Network(event) => match event {
            NetEvent::Connected(_endpoint, ok) => {
                tracing::info!("Connected to server ({host})");
                if ok {
                    input.send(NetworkMessage::Connected).ok_or_log();
                } else {
                    input.send(NetworkMessage::FailToConnect).ok_or_log();
                }
            }
            NetEvent::Accepted(_, _) => unreachable!(),
            NetEvent::Message(_, bytes_) => {
                let message =
                    unwrap_or_log!(decode::<ToClient>(bytes_), "Decode message from server");
                tracing::trace!(name="network-received", message = ?message);
                input
                    .send(NetworkMessage::Message(Box::new(message)))
                    .ok_or_log();
            }
            NetEvent::Disconnected(_endpoint) => {
                tracing::info!("Disconnected from server ({host})");
                input.send(NetworkMessage::Disconnected).ok_or_log();
            }
        },
        NodeEvent::Signal(_signal) => {}
    });

    Ok(())
}

fn send(
    handler: NodeHandler<()>,
    server: Endpoint,
    output: Receiver<ToServer>,
) -> Result<(), Box<dyn std::error::Error>> {
    while let Ok(message) = output.recv() {
        tracing::trace!(name="network-send", message = ?message);
        let bytes = match encode(&message) {
            Ok(bytes) => bytes,
            Err(error) => {
                tracing::error!(%error, ?message, "Message not encoded, not sent");
                continue;
            }
        };
        handler.network().send(server, &bytes);
    }

    Ok(())
}
