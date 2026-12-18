use std::{io, net::SocketAddr, time::Duration};

use bytes::Bytes;

use super::{Error, Hello, Link, Writer};
use crate::protocol::{Notice, Token, Welcome};

/// Time between two attempts to take back a place
const RETRY_INTERVAL: Duration = Duration::from_secs(1);
/// Attempts to take back a place (longer than any reasonable relay grace period)
const RETRY_COUNT: u32 = 120;

/// A place in a room, taken back after connection losses
pub struct Member {
    relay: SocketAddr,
    token: Token,
    link: Link,
    /// Kept across connections
    writer: Writer,
}

impl Member {
    pub fn join(relay: SocketAddr, hello: Hello) -> Result<(Self, Welcome), Error> {
        let (link, welcome) = Link::open(relay, hello)?;
        let member = Self {
            relay,
            token: welcome.token,
            writer: link.writer(),
            link,
        };
        Ok((member, welcome))
    }

    pub fn writer(&self) -> Writer {
        self.writer.clone()
    }

    /// Next notice and its payload. When the connection is lost, `lost` is called, then the place
    /// is taken back (notices follow on the new connection).
    pub fn recv(&mut self, mut lost: impl FnMut(&io::Error)) -> Result<(Notice, Bytes), Error> {
        loop {
            match self.link.recv() {
                Err(Error::Io(error)) => {
                    lost(&error);
                    self.take_back_place()?;
                }
                received => return received,
            }
        }
    }

    fn take_back_place(&mut self) -> Result<(), Error> {
        let mut attempt = 0;
        let link = loop {
            std::thread::sleep(RETRY_INTERVAL);
            match Link::open(self.relay, Hello::Reconnect(self.token)) {
                Ok((link, _)) => break link,
                Err(Error::Io(error)) if attempt < RETRY_COUNT => {
                    tracing::debug!(%error, attempt, "Can't take back place in room yet");
                    attempt += 1;
                }
                Err(error) => return Err(error),
            }
        };
        self.writer.switch_to(&link.writer())?;
        self.link = link;
        Ok(())
    }
}
