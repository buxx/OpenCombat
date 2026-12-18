use std::collections::HashMap;

use crate::{
    protocol::{RoomCode, Token},
    room::Room,
};

/// Secret: not guessable
pub fn new_token() -> Token {
    Token(uuid::Uuid::new_v4().as_u128())
}

/// Random, and not used by another room
pub fn unused_code(rooms: &HashMap<RoomCode, Room>) -> RoomCode {
    loop {
        let code = RoomCode::random();
        if !rooms.contains_key(&code) {
            return code;
        }
    }
}
