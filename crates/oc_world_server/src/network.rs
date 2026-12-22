use oc_root::format::{decode, encode};
use std::net::SocketAddr;
use std::sync::Arc;
use std::sync::mpsc::{Receiver, Sender, channel};

use message_io::network::{Endpoint, NetEvent, Transport};
use message_io::node::{self, NodeHandler, NodeListener};
use oc_individual::IndividualIndex;
use oc_network::{ToClient, ToServer};
use oc_projectile::ProjectileId;
use oc_vehicle::VehicleIndex;

use crate::bridge::Event;
use crate::utils::context::Outgoing;

#[derive(Debug, Clone)]
pub struct NetworkConfig {
    pub host: SocketAddr,
}

/// Network events received from clients, and channel to send messages to them
pub type Channels = (Receiver<Event<Endpoint>>, Sender<Outgoing<Endpoint>>);

pub fn listen(config: NetworkConfig) -> std::io::Result<Channels> {
    let (input_tx, input_rx) = channel();
    let (output_tx, output_rx) = channel();

    tracing::info!("Start listening on {}", config.host);
    let (handler, listener) = node::split::<()>();
    handler
        .network()
        .listen(Transport::FramedTcp, config.host)?;

    std::thread::spawn(move || listen_(handler, listener, input_tx, output_rx));

    Ok((input_rx, output_tx))
}

fn listen_(
    handler: NodeHandler<()>,
    listener: NodeListener<()>,
    input: Sender<Event<Endpoint>>,
    output: Receiver<Outgoing<Endpoint>>,
) {
    let events = handler.clone();
    std::thread::spawn(move || {
        let forward = move |event| {
            if input.send(event).is_err() {
                tracing::debug!("Input channel closed, stop listening network");
                events.stop();
            }
        };
        listener.for_each(move |event| match event.network() {
            NetEvent::Connected(_, _) => unreachable!(),
            NetEvent::Accepted(endpoint, _listener) => {
                tracing::debug!("Client connected from {}", endpoint.addr());
                forward(Event::Connected(endpoint));
            }
            NetEvent::Message(endpoint, bytes_) => match decode::<ToServer>(bytes_) {
                Ok(message) => {
                    tracing::trace!(name="network-message-received", endpoint = ?endpoint, message = ?message);
                    forward(Event::Message(endpoint, message));
                }
                Err(error) => {
                    tracing::warn!(%error, "Ignore undecodable message from {}", endpoint.addr());
                }
            },
            NetEvent::Disconnected(endpoint) => {
                tracing::debug!("Client {} disconnected", endpoint.addr());
                forward(Event::Disconnected(endpoint));
            }
        });
    });

    let mut cache = EncodeCache::default();
    while let Ok((endpoint, message)) = output.recv() {
        tracing::trace!(name="network-message-send", endpoint = ?endpoint, message = ?message);
        let Some(bytes) = cache.encode(&message) else {
            continue;
        };
        handler.network().send(endpoint, &bytes);
    }

    tracing::debug!("Exit from listening");
}

/// Last encoded message: a message broadcast to several listeners is sent once by listener in a
/// row (see [`crate::utils::context::Context::broadcast`]), it is encoded only once
#[derive(Default)]
pub(crate) struct EncodeCache {
    last: Option<(Arc<ToClient>, Arc<[u8]>)>,
}

impl EncodeCache {
    /// Encoded message, or `None` (error logged) if it can't be encoded
    pub(crate) fn encode(&mut self, message: &Arc<ToClient>) -> Option<Arc<[u8]>> {
        if let Some((last, bytes)) = &self.last
            && Arc::ptr_eq(last, message)
        {
            return Some(bytes.clone());
        }
        let bytes: Arc<[u8]> = match encode(message.as_ref()) {
            Ok(bytes) => Arc::from(bytes.as_slice()),
            Err(error) => {
                tracing::error!(%error, ?message, "Message not encoded, not sent");
                return None;
            }
        };
        self.last = Some((message.clone(), bytes.clone()));
        Some(bytes)
    }
}

pub trait IntoNetworkUpdate {
    fn to_network_update(&self, update: oc_physics::update::Update) -> impl Clone + Into<ToClient>;
}

// TODO: Derive on IndividualIndex
impl IntoNetworkUpdate for IndividualIndex {
    fn to_network_update(&self, update: oc_physics::update::Update) -> impl Clone + Into<ToClient> {
        oc_individual::network::Individual::Physics(*self, update)
    }
}

// TODO: Derive on ProjectileId
impl IntoNetworkUpdate for ProjectileId {
    fn to_network_update(&self, update: oc_physics::update::Update) -> impl Clone + Into<ToClient> {
        oc_projectile::network::Projectile::Physics(*self, update)
    }
}

pub trait IntoNetworkInsert<I> {
    fn to_network_insert(&self, i: I) -> impl Clone + Into<ToClient>;
}

// TODO: Derive on oc_individual::Individual
impl IntoNetworkInsert<IndividualIndex> for oc_individual::Individual {
    fn to_network_insert(&self, i: IndividualIndex) -> impl Clone + Into<ToClient> {
        oc_individual::network::Individual::Insert(i, self.clone())
    }
}

// TODO: Derive on oc_projectile::Projectile
impl IntoNetworkInsert<ProjectileId> for oc_projectile::Projectile {
    fn to_network_insert(&self, i: ProjectileId) -> impl Clone + Into<ToClient> {
        oc_projectile::network::Projectile::Insert(i, self.clone())
    }
}

pub trait IntoNetworkForgot<I> {
    fn to_network_forgot(&self, i: I) -> impl Clone + Into<ToClient>;
}

// TODO: Derive on oc_individual::Individual
impl IntoNetworkForgot<IndividualIndex> for oc_individual::Individual {
    fn to_network_forgot(&self, i: IndividualIndex) -> impl Clone + Into<ToClient> {
        oc_individual::network::Individual::Forgot(i)
    }
}

// TODO: Derive on oc_projectile::Projectile
impl IntoNetworkForgot<ProjectileId> for oc_projectile::Projectile {
    fn to_network_forgot(&self, i: ProjectileId) -> impl Clone + Into<ToClient> {
        oc_projectile::network::Projectile::Forgot(i)
    }
}

impl IntoNetworkInsert<VehicleIndex> for oc_vehicle::Vehicle {
    fn to_network_insert(&self, i: VehicleIndex) -> impl Clone + Into<ToClient> {
        oc_vehicle::network::Vehicle::Insert(i, self.clone())
    }
}

impl IntoNetworkForgot<VehicleIndex> for oc_vehicle::Vehicle {
    fn to_network_forgot(&self, i: VehicleIndex) -> impl Clone + Into<ToClient> {
        oc_vehicle::network::Vehicle::Forgot(i)
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use super::*;

    fn message() -> Arc<ToClient> {
        Arc::new(ToClient::Smoke(oc_geo::region::WorldRegionIndex(0), vec![]))
    }

    #[test]
    fn test_message_encoded_once_for_all_listeners() {
        let mut cache = EncodeCache::default();
        let (m1, m2) = (message(), message());

        let first = cache.encode(&m1).unwrap();
        // Same message sent to another listener: same bytes
        assert!(Arc::ptr_eq(&first, &cache.encode(&m1.clone()).unwrap()));
        // Another message (even equal): encoded again
        let second = cache.encode(&m2).unwrap();
        assert!(!Arc::ptr_eq(&first, &second));
        assert_eq!(first, second);
    }
}
