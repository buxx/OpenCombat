//! Game file version 1 (frozen: never modify these types).
//!
//! Same content as version 2: this revision is an example showing how a version is added.

use chrono::{DateTime, Utc};
use oc_root::side::{BySide, Side};
use serde::Deserialize;
use uuid::Uuid;

#[derive(Deserialize)]
pub enum Game {
    Battle(BattleGame),
}

#[derive(Deserialize)]
pub struct BattleGame {
    pub id: Uuid,
    #[serde(default)]
    pub name: Option<String>,
    pub mod_name: String,
    pub battle_name: String,
    pub scenario_name: String,
    pub side: Side,
    pub created: DateTime<Utc>,
    pub modified: DateTime<Utc>,
    #[serde(default)]
    pub status: BattleStatus,
    #[serde(default)]
    pub deaths: BySide<usize>,
    #[serde(default)]
    pub spawns: Option<BySide<Vec<String>>>,
}

#[derive(Default, Deserialize)]
pub enum BattleStatus {
    #[default]
    Fresh,
    InProgress(usize),
    Finished(BattleResult),
}

#[derive(Deserialize)]
pub enum BattleResult {
    Victory,
    Defeat,
}

impl Game {
    /// Upgrade to version 2 (current)
    pub fn upgrade(self) -> crate::Game {
        let Game::Battle(game) = self;
        crate::Game::Battle(crate::BattleGame {
            id: game.id,
            name: game.name,
            mod_name: game.mod_name,
            battle_name: game.battle_name,
            scenario_name: game.scenario_name,
            side: game.side,
            created: game.created,
            modified: game.modified,
            status: game.status.upgrade(),
            deaths: game.deaths,
            spawns: game.spawns,
        })
    }
}

impl BattleStatus {
    fn upgrade(self) -> crate::BattleStatus {
        match self {
            BattleStatus::Fresh => crate::BattleStatus::Fresh,
            BattleStatus::InProgress(fights) => crate::BattleStatus::InProgress(fights),
            BattleStatus::Finished(BattleResult::Victory) => {
                crate::BattleStatus::Finished(crate::BattleResult::Victory)
            }
            BattleStatus::Finished(BattleResult::Defeat) => {
                crate::BattleStatus::Finished(crate::BattleResult::Defeat)
            }
        }
    }
}
