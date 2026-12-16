use std::path::{Path, PathBuf};

use crate::{launch::WORLD_STATE_FILE, replays::RECORD_EXTENSION};

/// What [`upgrade_all`] did
#[derive(Debug, Default)]
pub struct Report {
    /// Upgraded (or emptied) files, as messages
    pub upgraded: Vec<String>,
    /// Files which couldn't be upgraded, as messages
    pub errors: Vec<String>,
}

/// Upgrade every player file of application folder `app_dir`
pub fn upgrade_all(app_dir: &Path) -> Report {
    let mut report = Report::default();

    upgrade_cache(app_dir, &mut report);
    upgrade_games(app_dir, &mut report);
    upgrade_records(app_dir, &mut report);

    report
}

impl Report {
    /// Add the `result` (original version when upgraded) of upgrading the `kind` file at `path` to
    /// version `to`
    fn add(&mut self, kind: &str, path: &Path, result: Result<Option<u32>, String>, to: u32) {
        match result {
            Ok(Some(from)) => self.upgraded.push(format!(
                "{kind} '{}' upgraded from version {from} to {to}",
                path.display()
            )),
            Ok(None) => {}
            Err(error) => self.errors.push(format!(
                "Upgrade {} '{}': {error}",
                kind.to_lowercase(),
                path.display()
            )),
        }
    }
}

/// Empty the cache when filled by another game version
fn upgrade_cache(app_dir: &Path, report: &mut Report) {
    let dir = oc_game::cache_dir(app_dir);
    match oc_root::cache::ensure_version(&dir) {
        Ok(true) => report.upgraded.push(format!(
            "Cache '{}' emptied (filled by another game version)",
            dir.display()
        )),
        Ok(false) => {}
        Err(error) => report.errors.push(format!(
            "Check cache version of '{}': {error}",
            dir.display()
        )),
    }
}

/// Upgrade every game file, and its world state if any
fn upgrade_games(app_dir: &Path, report: &mut Report) {
    let (games, errors) = oc_game::game_files(app_dir);
    report.errors.extend(errors);

    for game in games {
        upgrade_game(&game, report);
        if let Some(world_state) = world_state_file(&game) {
            upgrade_world_state(&world_state, report);
        }
    }
}

fn upgrade_game(path: &Path, report: &mut Report) {
    let result = oc_game::versioning::upgrade(path).map_err(|e| e.to_string());
    report.add("Game", path, result, oc_game::versioning::VERSION);
}

/// World state file beside the game file `game` (none before first battle end)
fn world_state_file(game: &Path) -> Option<PathBuf> {
    game.parent()
        .map(|dir| dir.join(WORLD_STATE_FILE))
        .filter(|path| path.is_file())
}

fn upgrade_world_state(path: &Path, report: &mut Report) {
    let result = oc_world::versioning::upgrade(path)
        .map(|from| from.map(u32::from))
        // Not fatal: next battle starts from the pristine map
        .map_err(|e| format!("{e} (next battle will start from the pristine map)"));
    report.add(
        "World state",
        path,
        result,
        oc_world::versioning::VERSION.into(),
    );
}

fn upgrade_records(app_dir: &Path, report: &mut Report) {
    for record in record_files(app_dir, report) {
        upgrade_record(&record, report);
    }
}

fn upgrade_record(path: &Path, report: &mut Report) {
    let result = oc_replay::versioning::upgrade(path)
        .map(|from| from.map(u32::from))
        .map_err(|e| e.to_string());
    report.add(
        "Record",
        path,
        result,
        oc_replay::versioning::VERSION.into(),
    );
}

/// Record files of the records folder (none if it does not exist yet)
fn record_files(app_dir: &Path, report: &mut Report) -> Vec<PathBuf> {
    let dir = oc_game::records_dir(app_dir);
    match std::fs::read_dir(&dir) {
        Ok(entries) => entries
            .filter_map(Result::ok)
            .map(|entry| entry.path())
            .filter(|path| is_record(path))
            .collect(),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => vec![],
        Err(error) => {
            report
                .errors
                .push(format!("Read '{}': {error}", dir.display()));
            vec![]
        }
    }
}

fn is_record(path: &Path) -> bool {
    path.extension().is_some_and(|e| e == RECORD_EXTENSION)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Fixture of `crate_` (oldest version of its versioned files)
    fn fixture(crate_: &str, path: &str) -> PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("..")
            .join(crate_)
            .join("fixtures/versioning")
            .join(path)
    }

    /// Copy `fixture` file to `destination` (creating its folder)
    fn copy(fixture: PathBuf, destination: PathBuf) {
        std::fs::create_dir_all(destination.parent().unwrap()).unwrap();
        std::fs::copy(fixture, destination).unwrap();
    }

    /// Game (with its deaths and world state) of version 0
    fn add_v0_game(app_dir: &Path) {
        let game = oc_game::games_dir(app_dir).join("Battle/std1/Demo2/Scenario 1/game1");
        for file in ["game.ron", "deaths.yml"] {
            copy(
                fixture("oc_game", &format!("game/v0/{file}")),
                game.join(file),
            );
        }
        copy(
            fixture("oc_world", "world_state/v0.ocws"),
            game.join(WORLD_STATE_FILE),
        );
    }

    fn add_v4_record(app_dir: &Path) {
        copy(
            fixture("oc_replay", "record/v4.ocrec"),
            oc_game::records_dir(app_dir).join("record.ocrec"),
        );
    }

    /// Cache filled by an unknown game version (no stamp)
    fn add_outdated_cache(app_dir: &Path) {
        let cache = oc_game::cache_dir(app_dir);
        std::fs::create_dir_all(&cache).unwrap();
        std::fs::write(cache.join("minimap.png"), "").unwrap();
    }

    /// Application folder with old versions of every versioned file
    fn app_dir() -> tempfile::TempDir {
        let app = tempfile::tempdir().unwrap();
        add_v0_game(app.path());
        add_v4_record(app.path());
        add_outdated_cache(app.path());
        app
    }

    #[test]
    fn every_file_is_upgraded_once() {
        let app = app_dir();

        let report = upgrade_all(app.path());

        assert!(report.errors.is_empty(), "{:?}", report.errors);
        assert_eq!(report.upgraded.len(), 4, "{:?}", report.upgraded);
        let (games, errors) = oc_game::load_all(app.path());
        assert!(errors.is_empty(), "{errors:?}");
        assert_eq!(games.len(), 1);
        assert!(!oc_game::cache_dir(app.path()).join("minimap.png").exists());

        let report = upgrade_all(app.path());

        assert!(report.errors.is_empty(), "{:?}", report.errors);
        assert!(report.upgraded.is_empty(), "{:?}", report.upgraded);
    }

    #[test]
    fn empty_app_dir() {
        let app = tempfile::tempdir().unwrap();

        let report = upgrade_all(app.path());

        assert!(report.errors.is_empty(), "{:?}", report.errors);
        assert!(report.upgraded.is_empty(), "{:?}", report.upgraded);
    }
}
