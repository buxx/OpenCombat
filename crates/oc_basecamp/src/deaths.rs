use std::path::Path;

use oc_deployment::deployment::individual::Individual;
use oc_root::side::BySide;
use serde::{Deserialize, Serialize};

/// Dead individuals of each side, in game folder
pub const DEATHS_FILE: &str = "deaths.yml";

#[derive(Debug, Default, Serialize, Deserialize)]
pub struct Deaths(pub BySide<Vec<Dead>>);

/// Individual killed in battle
#[derive(Debug, Serialize, Deserialize)]
pub struct Dead {
    /// Label of the squad the individual belonged to
    pub squad: String,
    pub individual: Individual,
}

impl Deaths {
    /// Deaths of game folder `dir` (none when file does not exist yet)
    pub fn load(dir: &Path) -> Result<Self, String> {
        let path = dir.join(DEATHS_FILE);
        if !path.is_file() {
            return Ok(Self::default());
        }
        oc_root::format::read_yaml(&path).map_err(|e| e.to_string())
    }

    pub fn save(&self, dir: &Path) -> Result<(), String> {
        oc_root::format::write_yaml(&dir.join(DEATHS_FILE), self).map_err(|e| e.to_string())
    }

    /// Dead individuals count of each side
    pub fn counts(&self) -> BySide<usize> {
        self.0.as_ref().map(Vec::len)
    }
}

#[cfg(test)]
mod tests {
    use oc_root::side::Side;

    use super::*;

    #[test]
    fn missing_file_means_no_deaths() {
        let dir = tempfile::tempdir().unwrap();

        let deaths = Deaths::load(dir.path()).unwrap();

        assert_eq!(deaths.counts(), BySide::new(0, 0));
    }

    #[test]
    fn saved_deaths_are_loaded() {
        let dir = tempfile::tempdir().unwrap();
        let mut deaths = Deaths::default();
        deaths.0[Side::B].push(Dead {
            squad: "Riffle".to_string(),
            individual: Individual::new(),
        });

        deaths.save(dir.path()).unwrap();

        assert_eq!(
            Deaths::load(dir.path()).unwrap().counts(),
            BySide::new(0, 1)
        );
    }
}
