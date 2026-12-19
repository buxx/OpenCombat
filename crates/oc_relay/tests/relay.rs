//! Relay over real TCP connections, with blocking clients

use std::{
    io::{Read, Write},
    net::{SocketAddr, TcpStream},
};

use oc_relay::{
    client::{Error, Hello, Link},
    config::Config,
    protocol::{Notice, PlayerId, Presence, Reason, Request, Target, Welcome},
    server::Background,
};

struct Relay(Background);

impl Relay {
    fn start(config: Config) -> Self {
        let config = Config {
            address: "127.0.0.1".parse().unwrap(),
            port: 0,
            ..config
        };
        Self(Background::start(config).unwrap())
    }

    fn address(&self) -> SocketAddr {
        self.0.address
    }

    fn open(&self, hello: Hello) -> (Link, Welcome) {
        Link::open(self.address(), hello).unwrap()
    }
}

fn config() -> Config {
    Config {
        grace: 1,
        snapshot_timeout: 1,
        handshake_timeout: 1,
        ..Config::default()
    }
}

/// Next notice which is not a presence change
fn next(link: &mut Link) -> (Notice, Vec<u8>) {
    loop {
        match link.recv().unwrap() {
            (Notice::Presence { .. }, _) => continue,
            (notice, payload) => return (notice, payload.to_vec()),
        }
    }
}

fn send(link: &Link, to: Target, payload: &[u8]) {
    link.writer().send(&Request::Send { to }, payload).unwrap();
}

#[test]
fn test_messages_are_relayed_between_room_players() {
    let relay = Relay::start(config());
    let (mut host, room) = relay.open(Hello::Create(None));
    let (mut client, welcome) = relay.open(Hello::Join(room.code.clone()));

    send(&client, Target::Player(welcome.host), b"order");
    send(&host, Target::All, b"state");

    assert!(
        matches!(next(&mut host), (Notice::Message(h), p) if h.from == welcome.player && p == b"order")
    );
    assert!(
        matches!(next(&mut client), (Notice::Message(h), p) if h.from == PlayerId(1) && p == b"state")
    );
}

#[test]
fn test_unknown_room_is_refused() {
    let relay = Relay::start(config());

    let result = Link::open(
        relay.address(),
        Hello::Join(oc_relay::protocol::RoomCode("NOPE".into())),
    );

    assert!(matches!(result, Err(Error::Closed(Reason::UnknownRoom))));
}

#[test]
fn test_room_takes_the_code_chosen_by_its_host() {
    let relay = Relay::start(config());
    let code = oc_relay::protocol::RoomCode("CHOSEN".into());

    let (_host, room) = relay.open(Hello::Create(Some(code.clone())));
    let (_client, joined) = relay.open(Hello::Join(code.clone()));

    assert_eq!(room.code, code);
    assert_eq!(joined.code, code);
}

#[test]
fn test_taken_room_code_is_refused() {
    let relay = Relay::start(config());
    let code = oc_relay::protocol::RoomCode("CHOSEN".into());
    let (_host, _) = relay.open(Hello::Create(Some(code.clone())));

    let result = Link::open(relay.address(), Hello::Create(Some(code)));

    assert!(matches!(result, Err(Error::Closed(Reason::CodeTaken))));
}

#[test]
fn test_wrong_protocol_version_is_refused() {
    let relay = Relay::start(config());
    let mut stream = TcpStream::connect(relay.address()).unwrap();
    let hello = oc_relay::protocol::encode(
        &Request::Create {
            version: 0,
            code: None,
        },
        &[],
    );

    stream
        .write_all(&(hello.len() as u32).to_be_bytes())
        .unwrap();
    stream.write_all(&hello).unwrap();
    let mut answer = vec![];
    stream.read_to_end(&mut answer).unwrap();

    let (notice, _) = oc_relay::protocol::decode::<Notice>(answer[4..].into()).unwrap();
    assert!(matches!(notice, Notice::Closed(Reason::Version(_))));
}

#[test]
fn test_silent_connection_is_closed_after_handshake_timeout() {
    let relay = Relay::start(config());
    let mut stream = TcpStream::connect(relay.address()).unwrap();

    let mut answer = vec![];
    stream.read_to_end(&mut answer).unwrap();

    let (notice, _) = oc_relay::protocol::decode::<Notice>(answer[4..].into()).unwrap();
    assert_eq!(notice, Notice::Closed(Reason::Handshake));
}

#[test]
fn test_reconnected_client_receives_snapshot_from_host() {
    let relay = Relay::start(config());
    let (mut host, room) = relay.open(Hello::Create(None));
    let (client, welcome) = relay.open(Hello::Join(room.code.clone()));

    client.writer().shutdown();
    let (mut client, _) = relay.open(Hello::Reconnect(welcome.token));
    let up_to_seq = loop {
        if let (
            Notice::Presence {
                seq,
                change: Presence::Reconnected,
                ..
            },
            _,
        ) = host.recv().unwrap()
        {
            break seq;
        }
    };
    let snapshot = Request::Snapshot {
        to: welcome.player,
        up_to_seq,
    };
    host.writer().send(&snapshot, b"whole state").unwrap();

    assert_eq!(
        next(&mut client),
        (Notice::Snapshot { up_to_seq }, b"whole state".to_vec())
    );
}

#[test]
fn test_client_without_snapshot_in_time_is_disconnected() {
    let relay = Relay::start(config());
    let (_host, room) = relay.open(Hello::Create(None));
    let (client, welcome) = relay.open(Hello::Join(room.code.clone()));

    client.writer().shutdown();
    let (mut client, _) = relay.open(Hello::Reconnect(welcome.token));

    assert!(matches!(
        client.recv(),
        Err(Error::Closed(Reason::SnapshotTimeout))
    ));
}

#[test]
fn test_host_loss_pauses_room_until_host_is_back() {
    let relay = Relay::start(config());
    let (host, room) = relay.open(Hello::Create(None));
    let (mut client, _) = relay.open(Hello::Join(room.code.clone()));

    host.writer().shutdown();
    assert_eq!(next(&mut client).0, Notice::HostLost);
    let (_host, _) = relay.open(Hello::Reconnect(room.token));

    assert_eq!(next(&mut client).0, Notice::HostBack);
}

#[test]
fn test_room_closes_when_host_is_not_back_in_time() {
    let relay = Relay::start(config());
    let (host, room) = relay.open(Hello::Create(None));
    let (mut client, _) = relay.open(Hello::Join(room.code.clone()));

    host.writer().shutdown();
    assert_eq!(next(&mut client).0, Notice::HostLost);

    assert!(matches!(
        client.recv(),
        Err(Error::Closed(Reason::RoomClosed))
    ));
    let rejoin = Link::open(relay.address(), Hello::Reconnect(room.token));
    assert!(matches!(rejoin, Err(Error::Closed(Reason::UnknownToken))));
}

#[test]
fn test_full_room_is_refused() {
    let relay = Relay::start(Config {
        max_players: 2,
        ..config()
    });
    let (_host, room) = relay.open(Hello::Create(None));
    let _client = relay.open(Hello::Join(room.code.clone()));

    let result = Link::open(relay.address(), Hello::Join(room.code.clone()));

    assert!(matches!(result, Err(Error::Closed(Reason::RoomFull))));
}

#[test]
fn test_battle_room_takes_server_and_two_players_by_default() {
    let relay = Relay::start(config());
    let (_server, room) = relay.open(Hello::Create(None));
    let _player_a = relay.open(Hello::Join(room.code.clone()));

    let player_b = Link::open(relay.address(), Hello::Join(room.code.clone()));

    assert!(player_b.is_ok());
}

#[test]
fn test_clients_are_told_of_shutdown() {
    let relay = Relay::start(config());
    let (mut host, _) = relay.open(Hello::Create(None));

    drop(relay);

    assert!(matches!(host.recv(), Err(Error::Closed(Reason::Shutdown))));
}
