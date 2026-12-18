//! Messages between host and guest basecamps, in the lobby room of the relay
use oc_deployment::deployment::Deployment;
use oc_relay::protocol::RoomCode;
use oc_root::side::{BySide, Side};
use serde::{Deserialize, Serialize, de::DeserializeOwned};

/// Squads engaged in battle: indexes in the side deployment (empty slot: `None`)
pub type Slots = Vec<Option<usize>>;

#[derive(Serialize, Deserialize, Debug)]
pub enum ToGuest {
    /// Game as the guest sees it: sent when it joins and after each battle
    Lobby(LobbyState),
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

    #[test]
    fn ready_message_round_trips() {
        let message = ToHost::Ready(vec![Some(2), None, Some(0)]);

        assert_eq!(decode::<ToHost>(&encode(&message)), Ok(message));
    }

    #[test]
    fn lobby_state_round_trips() {
        let state = LobbyState {
            mod_name: "mod".into(),
            battle_name: "battle".into(),
            scenario_name: "scenario".into(),
            side: Side::B,
            deployment: Deployment::default(),
            fights: 2,
            deaths: BySide::new(3, 4),
            finished: false,
        };

        let ToGuest::Lobby(decoded) = decode(&encode(&ToGuest::Lobby(state))).unwrap() else {
            panic!("lobby state expected");
        };

        assert_eq!(
            (decoded.side, decoded.fights, decoded.deaths),
            (Side::B, 2, BySide::new(3, 4))
        );
    }
}
