use std::path::Path;

use chrono::{DateTime, Utc};
use oc_root::side::{BySide, Side};
use serde::{Deserialize, de::IgnoredAny};
use uuid::Uuid;

use super::v1;

const DEATHS_FILE: &str = "deaths.yml";
const WORLD_STATE_FILE: &str = "world.ocws";

#[derive(Deserialize)]
pub enum Game {
    Battle(BattleGame),
}

#[derive(Deserialize)]
pub struct BattleGame {
    id: Uuid,
    #[serde(default)]
    name: Option<String>,
    mod_name: String,
    battle_name: String,
    scenario_name: String,
    side: Side,
    created: DateTime<Utc>,
    modified: DateTime<Utc>,
    #[serde(default)]
    status: BattleStatus,
}

#[derive(Default, Deserialize)]
enum BattleStatus {
    #[default]
    Fresh,
    InProgress(usize),
    Finished(BattleResult),
}

#[derive(Deserialize)]
enum BattleResult {
    Victory,
    Defeat,
}

impl Game {
    /// Upgrade to version 1, reading deaths and spawns from game folder `dir`
    pub fn upgrade(self, dir: &Path) -> v1::Game {
        let Game::Battle(game) = self;
        v1::Game::Battle(v1::BattleGame {
            id: game.id,
            name: game.name,
            mod_name: game.mod_name,
            battle_name: game.battle_name,
            scenario_name: game.scenario_name,
            side: game.side,
            created: game.created,
            modified: game.modified,
            status: game.status.upgrade(),
            deaths: deaths(dir),
            spawns: spawns(dir),
        })
    }
}

impl BattleStatus {
    fn upgrade(self) -> v1::BattleStatus {
        match self {
            BattleStatus::Fresh => v1::BattleStatus::Fresh,
            BattleStatus::InProgress(fights) => v1::BattleStatus::InProgress(fights),
            BattleStatus::Finished(BattleResult::Victory) => {
                v1::BattleStatus::Finished(v1::BattleResult::Victory)
            }
            BattleStatus::Finished(BattleResult::Defeat) => {
                v1::BattleStatus::Finished(v1::BattleResult::Defeat)
            }
        }
    }
}

/// Dead individuals count of each side in `deaths.yml` (none when missing or unreadable)
fn deaths(dir: &Path) -> BySide<usize> {
    let path = dir.join(DEATHS_FILE);
    if !path.is_file() {
        return BySide::default();
    }
    oc_root::format::read_yaml::<BySide<Vec<IgnoredAny>>>(&path)
        .map(|deaths| deaths.as_ref().map(Vec::len))
        .unwrap_or_default()
}

/// Spawn zones owned at last battle end in `world.ocws` (`None` when missing or unreadable:
/// next battle uses scenario start spawn zones)
fn spawns(dir: &Path) -> Option<BySide<Vec<String>>> {
    let path = dir.join(WORLD_STATE_FILE);
    if !path.is_file() {
        return None;
    }
    let state = oc_world::versioning::read(&path).ok()?;
    let names = |zones: &Vec<oc_world::spawn::SpawnZoneName>| -> Vec<String> {
        zones.iter().map(|zone| zone.0.clone()).collect()
    };
    Some(BySide::new(names(&state.spawns.a), names(&state.spawns.b)))
}
