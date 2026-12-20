//! Messages between host and guest basecamps, in the lobby room of the relay
use oc_deployment::deployment::Deployment;
use oc_relay::protocol::RoomCode;
use oc_root::side::{BySide, Side};
use serde::{Deserialize, Serialize, de::DeserializeOwned};

use super::versions::Versions;

/// Squads engaged in battle: indexes in the side deployment (empty slot: `None`)
pub type Slots = Vec<Option<usize>>;

#[derive(Serialize, Deserialize, Debug)]
pub enum ToGuest {
    /// Game as the guest sees it: sent when it joins and after each battle
    Lobby(Box<LobbyState>),
    /// Join the battle hosted in this relay room
    Battle(RoomCode),
    /// Another guest already plays
    Full,
}

#[derive(Serialize, Deserialize, Debug, Clone, PartialEq, Eq)]
pub enum ToHost {
    /// Guest engages these squads
    Ready(Slots),
    /// Guest changes its squads
    NotReady,
}

#[derive(Serialize, Deserialize, Debug)]
pub struct LobbyState {
    /// Game, mod and map versions of the host: the guest must have the same
    pub versions: Versions,
    pub mod_name: String,
    pub battle_name: String,
    pub scenario_name: String,
    /// Side played by the guest
    pub side: Side,
    /// Available squads of the guest side
    pub deployment: Deployment,
    pub fights: usize,
    pub deaths: BySide<usize>,
    pub finished: bool,
}

/// Versions of a lobby state sent by a host whose game version may differ (its other fields may
/// not be readable): to tell the guest which versions are needed
#[derive(Deserialize, Debug)]
pub enum VersionsProbe {
    Lobby { versions: Versions },
}

pub fn encode(message: &impl Serialize) -> Vec<u8> {
    serde_yaml::to_string(message)
        .expect("lobby messages are serializable")
        .into_bytes()
}

pub fn decode<T: DeserializeOwned>(payload: &[u8]) -> Result<T, String> {
    serde_yaml::from_slice(payload).map_err(|e| format!("Invalid lobby message: {e}"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::multiplayer::versions::Named;

    fn versions() -> Versions {
        Versions {
            game: "1.0.0".into(),
            mod_: Named {
                name: "mod".into(),
                version: 2,
            },
            map: Named {
                name: "map".into(),
                version: 3,
            },
        }
    }

    #[test]
    fn versions_are_read_from_lobby_state_of_another_game_version() {
        // Lobby state of a game version which changed every other field
        #[derive(Serialize)]
        struct OtherLobbyState {
            versions: Versions,
            other_field: u32,
        }
        #[derive(Serialize)]
        enum OtherToGuest {
            Lobby(OtherLobbyState),
        }
        let payload = encode(&OtherToGuest::Lobby(OtherLobbyState {
            versions: versions(),
            other_field: 42,
        }));

        assert!(decode::<ToGuest>(&payload).is_err());
        let VersionsProbe::Lobby { versions: decoded } = decode(&payload).unwrap();
        assert_eq!(decoded, versions());
    }

    #[test]
    fn ready_message_round_trips() {
        let message = ToHost::Ready(vec![Some(2), None, Some(0)]);

        assert_eq!(decode::<ToHost>(&encode(&message)), Ok(message));
    }

    #[test]
    fn lobby_state_round_trips() {
        let state = LobbyState {
            versions: versions(),
            mod_name: "mod".into(),
            battle_name: "battle".into(),
            scenario_name: "scenario".into(),
            side: Side::B,
            deployment: Deployment::default(),
            fights: 2,
            deaths: BySide::new(3, 4),
            finished: false,
        };

        let ToGuest::Lobby(decoded) = decode(&encode(&ToGuest::Lobby(Box::new(state)))).unwrap()
        else {
            panic!("lobby state expected");
        };

        assert_eq!(
            (decoded.side, decoded.fights, decoded.deaths),
            (Side::B, 2, BySide::new(3, 4))
        );
    }
}
