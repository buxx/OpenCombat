use std::path::{Path, PathBuf};

use oc_root::format;
use serde::{Deserialize, Serialize};

use crate::Error;

const SETTINGS_FILE: &str = "settings.toml";

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    pub metrics: Option<bool>,
    /// Don't invite to comment the game after each battle
    pub skip_comment_invites: bool,
}

pub fn settings_path(app_dir: &Path) -> PathBuf {
    app_dir.join(SETTINGS_FILE)
}

impl Settings {
    pub fn load(app_dir: &Path) -> Result<Self, Error> {
        let path = settings_path(app_dir);
        if !path.exists() {
            return Ok(Self::default());
        }
        Ok(format::read_toml(&path)?)
    }

    pub fn save(&self, app_dir: &Path) -> Result<(), Error> {
        Ok(format::write_toml(&settings_path(app_dir), self)?)
    }

    pub fn metrics_allowed(&self) -> bool {
        self.metrics == Some(true)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn not_saved_settings_are_default_ones() {
        let dir = tempfile::tempdir().unwrap();

        let settings = Settings::load(dir.path()).unwrap();

        assert_eq!(settings.metrics, None);
        assert!(!settings.metrics_allowed());
    }

    #[test]
    fn saved_settings_are_loaded() {
        let dir = tempfile::tempdir().unwrap();
        let app_dir = dir.path().join("app");
        Settings {
            metrics: Some(true),
            ..Default::default()
        }
        .save(&app_dir)
        .unwrap();

        let settings = Settings::load(&app_dir).unwrap();

        assert!(settings.metrics_allowed());
    }

    #[test]
    fn malformed_settings_are_an_error() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(settings_path(dir.path()), "metrics = 3").unwrap();

        assert!(Settings::load(dir.path()).is_err());
    }
}
