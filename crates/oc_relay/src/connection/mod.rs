use std::{
    sync::{Arc, atomic::Ordering},
    time::Instant,
};

use futures_util::{SinkExt, StreamExt};
use tokio::{net::TcpStream, sync::mpsc, time::timeout};
use tokio_util::{
    codec::{Framed, LengthDelimitedCodec},
    sync::CancellationToken,
};

use crate::{
    outbox::{OUTBOX_CAPACITY, Outbox},
    protocol::{Notice, Reason, Request, decode, encode},
    rate::RateLimit,
    relay::Relay,
};

mod session;
use session::Session;

type Transport = Framed<TcpStream, LengthDelimitedCodec>;

/// Serve a player connection, from its first request to its end
pub async fn serve(relay: Arc<Relay>, socket: TcpStream, shutdown: CancellationToken) {
    let _counted = ConnectionCount::enter(&relay);
    let mut transport = open_transport(&relay, socket);

    if relay.connections.load(Ordering::Relaxed) > relay.config.max_connections {
        return refuse(&mut transport, Reason::TooManyConnections).await;
    }
    let Some(hello) = receive_hello(&relay, &mut transport).await else {
        return refuse(&mut transport, Reason::Handshake).await;
    };

    let (sender, outgoing) = mpsc::channel(OUTBOX_CAPACITY);
    let lagging = CancellationToken::new();
    let connection = relay.new_connection_id();
    let outbox = Outbox::new(connection, sender, lagging.clone());
    let place = match relay.admit(hello, outbox) {
        Ok(place) => place,
        Err(reason) => return refuse(&mut transport, reason).await,
    };

    let reason = Session {
        relay: &relay,
        place: &place,
        transport: &mut transport,
        outgoing,
        rate: RateLimit::new(relay.config.rate, relay.config.rate_burst),
        last_received: Instant::now(),
    }
    .run(&shutdown, &lagging)
    .await;

    if let Some(reason) = reason {
        say_goodbye(&mut transport, reason).await;
    }
    relay.on_disconnected(&place, connection);
}

fn open_transport(relay: &Relay, socket: TcpStream) -> Transport {
    // Small messages leave without waiting
    if let Err(error) = socket.set_nodelay(true) {
        tracing::warn!(%error, "Can't disable Nagle algorithm");
    }
    LengthDelimitedCodec::builder()
        .max_frame_length(relay.config.max_message_size)
        .new_framed(socket)
}

async fn receive_hello(relay: &Relay, transport: &mut Transport) -> Option<Request> {
    let frame = timeout(relay.config.handshake_timeout(), transport.next())
        .await
        .ok()??
        .ok()?;
    decode::<Request>(frame).ok().map(|(request, _)| request)
}

async fn refuse(transport: &mut Transport, reason: Reason) {
    tracing::debug!(%reason, "Connection refused");
    say_goodbye(transport, reason).await;
}

async fn say_goodbye(transport: &mut Transport, reason: Reason) {
    let _ = transport.send(encode(&Notice::Closed(reason), &[])).await;
}

/// Count the connection as long as it lives
struct ConnectionCount<'a>(&'a Relay);

impl<'a> ConnectionCount<'a> {
    fn enter(relay: &'a Relay) -> Self {
        relay.connections.fetch_add(1, Ordering::Relaxed);
        Self(relay)
    }
}

impl Drop for ConnectionCount<'_> {
    fn drop(&mut self) {
        self.0.connections.fetch_sub(1, Ordering::Relaxed);
    }
}
