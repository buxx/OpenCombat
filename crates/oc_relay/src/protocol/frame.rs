//! Frame content: a postcard encoded control message, then the raw payload

use bytes::{Bytes, BytesMut};
use serde::{Serialize, de::DeserializeOwned};

#[derive(Debug, thiserror::Error)]
#[error("invalid frame: {0}")]
pub struct InvalidFrame(#[from] postcard::Error);

/// Frame content: the control message, then the payload
pub fn encode<T: Serialize>(message: &T, payload: &[u8]) -> Bytes {
    let mut content = postcard::to_stdvec(message).expect("control message is serializable");
    content.extend_from_slice(payload);
    Bytes::from(content)
}

/// Split a frame content into its control message and its payload (without copy)
pub fn decode<T: DeserializeOwned>(mut content: BytesMut) -> Result<(T, Bytes), InvalidFrame> {
    let (message, rest) = postcard::take_from_bytes(&content)?;
    let header_len = content.len() - rest.len();
    let payload = content.split_off(header_len).freeze();
    Ok((message, payload))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::protocol::{Header, Notice, PlayerId, Request, Seq, Target};

    #[test]
    fn test_payload_follows_control_message() {
        let header = Header {
            from: PlayerId(1),
            to: Target::All,
            seq: Seq(42),
        };

        let content = encode(&Notice::Message(header), b"game");
        let (notice, payload) = decode::<Notice>(BytesMut::from(&content[..])).unwrap();

        assert_eq!(notice, Notice::Message(header));
        assert_eq!(&payload[..], b"game");
    }

    #[test]
    fn test_garbage_is_invalid() {
        assert!(decode::<Request>(BytesMut::from(&[0xFF_u8, 0xFF][..])).is_err());
    }
}
