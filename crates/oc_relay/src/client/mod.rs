//! Blocking client of the relay, for hosts and players

use std::{
    io::{self, BufReader, Read, Write},
    net::{Shutdown, SocketAddr, TcpStream},
    sync::{Arc, Mutex, MutexGuard},
    time::Duration,
};

use bytes::{Bytes, BytesMut};

mod member;
pub use member::Member;

use crate::protocol::{
    InvalidFrame, Notice, PROTOCOL_VERSION, Reason, Request, RoomCode, Token, Welcome, decode,
    encode,
};

const MAX_FRAME_SIZE: usize = 256 * 1024 * 1024;
/// Longest wait to reach the relay, then for its welcome: an unreachable relay is an error, not a
/// frozen caller
const HANDSHAKE_TIMEOUT: Duration = Duration::from_secs(5);

/// How to take a place in a room
#[derive(Debug, Clone)]
pub enum Hello {
    /// Create a room, with this code if any (else the relay chooses it)
    Create(Option<RoomCode>),
    Join(RoomCode),
    Reconnect(Token),
}

impl Hello {
    fn request(self) -> Request {
        let version = PROTOCOL_VERSION;
        match self {
            Hello::Create(code) => Request::Create { version, code },
            Hello::Join(code) => Request::Join { version, code },
            Hello::Reconnect(token) => Request::Reconnect { version, token },
        }
    }
}

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("network: {0}")]
    Io(#[from] io::Error),
    #[error("closed by relay: {0}")]
    Closed(Reason),
    #[error(transparent)]
    Invalid(#[from] InvalidFrame),
    #[error("unexpected answer: {0:?}")]
    Unexpected(Notice),
}

/// One connection to the relay. Receives with [`Link::recv`], sends with its [`Writer`].
pub struct Link {
    reader: BufReader<TcpStream>,
    writer: Writer,
}

/// Sending side of a connection, shareable between threads
#[derive(Clone)]
pub struct Writer(Arc<Mutex<TcpStream>>);

impl Link {
    pub fn open(relay: SocketAddr, hello: Hello) -> Result<(Self, Welcome), Error> {
        let stream = TcpStream::connect_timeout(&relay, HANDSHAKE_TIMEOUT)?;
        stream.set_nodelay(true)?;
        stream.set_read_timeout(Some(HANDSHAKE_TIMEOUT))?;
        let mut link = Self {
            writer: Writer(Arc::new(Mutex::new(stream.try_clone()?))),
            reader: BufReader::new(stream),
        };

        link.writer.send(&hello.request(), &[])?;
        match link.recv()? {
            (Notice::Welcome(welcome), _) => {
                // Once in the room, waits between notices have no limit
                link.reader.get_ref().set_read_timeout(None)?;
                Ok((link, welcome))
            }
            (notice, _) => Err(Error::Unexpected(notice)),
        }
    }

    pub fn writer(&self) -> Writer {
        self.writer.clone()
    }

    /// Next notice and its payload. Pings are answered here.
    pub fn recv(&mut self) -> Result<(Notice, Bytes), Error> {
        loop {
            match decode::<Notice>(self.read_frame()?)? {
                (Notice::Ping, _) => self.writer.send(&Request::Pong, &[])?,
                (Notice::Closed(reason), _) => return Err(Error::Closed(reason)),
                received => return Ok(received),
            }
        }
    }

    fn read_frame(&mut self) -> io::Result<BytesMut> {
        let mut length = [0; 4];
        self.reader.read_exact(&mut length)?;
        let length = u32::from_be_bytes(length) as usize;
        if length > MAX_FRAME_SIZE {
            return Err(io::Error::new(io::ErrorKind::InvalidData, "frame too big"));
        }
        let mut frame = BytesMut::zeroed(length);
        self.reader.read_exact(&mut frame)?;
        Ok(frame)
    }
}

impl Writer {
    pub fn send(&self, request: &Request, payload: &[u8]) -> io::Result<()> {
        let content = encode(request, payload);
        let length = u32::try_from(content.len())
            .map_err(|_| io::Error::new(io::ErrorKind::InvalidInput, "message too big"))?;
        let mut stream = self.stream();
        stream.write_all(&length.to_be_bytes())?;
        stream.write_all(&content)
    }

    /// Cut the connection (the receiving side gets an error)
    pub fn shutdown(&self) {
        let _ = self.stream().shutdown(Shutdown::Both);
    }

    /// Send through the connection of another writer from now on
    pub(crate) fn switch_to(&self, other: &Writer) -> io::Result<()> {
        let stream = other.stream().try_clone()?;
        *self.stream() = stream;
        Ok(())
    }

    fn stream(&self) -> MutexGuard<'_, TcpStream> {
        self.0.lock().expect("writer lock is never poisoned")
    }
}

#[cfg(test)]
mod tests {
    use std::{net::TcpListener, time::Instant};

    use super::*;

    #[test]
    fn silent_relay_is_an_error_not_a_freeze() {
        // Accepts connections, never answers
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let relay = listener.local_addr().unwrap();

        let start = Instant::now();
        let result = Link::open(relay, Hello::Create(None));

        assert!(matches!(result, Err(Error::Io(_))));
        assert!(start.elapsed() < HANDSHAKE_TIMEOUT * 2);
    }
}
