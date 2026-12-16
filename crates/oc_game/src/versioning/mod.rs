use std::path::{Path, PathBuf};

use oc_root::format::{FileError, Ron, TextFormat};
use serde::{Deserialize, Serialize};

use crate::Game;

#[cfg(test)]
mod fixtures;
mod v0;
mod v1;

/// Current version of the game file
pub const VERSION: u32 = 2;

const FILE_STRUCT_NAME: &str = "GameFile";

#[derive(Debug, thiserror::Error)]
pub enum VersionError {
    #[error(
        "'{path}' was saved by a more recent game version (file version {found}, supported {VERSION})"
    )]
    TooRecent { path: PathBuf, found: u32 },
    #[error("Upgrade '{path}' from version {from}: {message}")]
    Upgrade {
        path: PathBuf,
        from: u32,
        message: String,
    },
}

/// Game file content
#[derive(Serialize)]
#[serde(rename = "GameFile")]
struct GameFile<'a> {
    version: u32,
    game: &'a Game,
}

#[derive(Deserialize)]
#[serde(rename = "GameFile")]
struct OwnedGameFile<T> {
    #[allow(dead_code)]
    version: u32,
    game: T,
}

/// Version only (the game is ignored)
#[derive(Deserialize)]
#[serde(rename = "GameFile")]
struct Probe {
    version: u32,
}

/// Write `game` in current version at `path` (creating parent directories)
pub fn write(path: &Path, game: &Game) -> Result<(), FileError> {
    let file = GameFile {
        version: VERSION,
        game,
    };
    oc_root::format::write::<Ron, _>(path, &file)
}

/// Read game at `path`, converted (in memory) to the current version when saved with an older
/// one (see [`upgrade`] to rewrite the file)
pub fn read(path: &Path) -> Result<Game, crate::Error> {
    read_versioned(path).map(|(game, _)| game)
}

/// Rewrite game file at `path` in current version when saved with an older one, keeping the
/// original as `game.ron.v<version>.bak`. Returns the original version when upgraded.
pub fn upgrade(path: &Path) -> Result<Option<u32>, crate::Error> {
    let (game, version) = read_versioned(path)?;
    if version == VERSION {
        return Ok(None);
    }

    backup(path, version)?;
    write(path, &game)?;

    Ok(Some(version))
}

/// Game at `path` (converted to the current version) and the version of the file
fn read_versioned(path: &Path) -> Result<(Game, u32), crate::Error> {
    let content = std::fs::read_to_string(path).map_err(|e| FileError::io(path, e))?;
    let version = version(&content).map_err(|e| FileError::format(path, e))?;
    refuse_too_recent(path, version)?;

    let game = if version == VERSION {
        parse_current(path, &content)?
    } else {
        parse_and_upgrade(path, version, &content)?
    };

    Ok((game, version))
}

/// Version of game file `content`
fn version(content: &str) -> Result<u32, String> {
    if !content.trim_start().starts_with(FILE_STRUCT_NAME) {
        return Ok(0);
    }
    Ron::parse::<Probe>(content).map(|probe| probe.version)
}

/// Fail if game file at `path` was saved by a more recent game version
fn refuse_too_recent(path: &Path, version: u32) -> Result<(), VersionError> {
    if version > VERSION {
        return Err(VersionError::TooRecent {
            path: path.to_path_buf(),
            found: version,
        });
    }
    Ok(())
}

/// Game from `content` of game file at `path` saved in current version
fn parse_current(path: &Path, content: &str) -> Result<Game, FileError> {
    Ron::parse::<OwnedGameFile<Game>>(content)
        .map(|file| file.game)
        .map_err(|e| FileError::format(path, e))
}

/// Current game from `content` of game file at `path` saved in (older) `version`
fn parse_and_upgrade(path: &Path, version: u32, content: &str) -> Result<Game, VersionError> {
    let dir = path.parent().unwrap_or(Path::new(""));
    upgrade_content(version, content, dir).map_err(|message| VersionError::Upgrade {
        path: path.to_path_buf(),
        from: version,
        message,
    })
}

// TODO: new workflow when more versions ?
/// Current game from `content` of file version `version` (older than [`VERSION`]) in game folder
/// `dir`: parsed with its version types, then upgraded version by version
fn upgrade_content(version: u32, content: &str, dir: &Path) -> Result<Game, String> {
    let v1 = match version {
        0 => Ron::parse::<v0::Game>(content)?.upgrade(dir),
        1 => Ron::parse::<OwnedGameFile<v1::Game>>(content)?.game,
        _ => return Err(format!("Unknown version {version}")),
    };
    Ok(v1.upgrade())
}

/// Copy game file at `path` (saved in `version`) to `game.ron.v<version>.bak`
fn backup(path: &Path, version: u32) -> Result<(), FileError> {
    let backup = path.with_extension(format!("ron.v{version}.bak"));
    std::fs::copy(path, &backup).map_err(|e| FileError::io(&backup, e))?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use oc_root::side::{BySide, Side};

    use super::*;
    use crate::{BattleGame, BattleStatus};

    const V0: &str = r#"Battle(BattleGame(
    id: "6f1c5a3e-3f0a-4c4e-9a52-1d1f6b0c2a11",
    name: Some("My game"),
    mod_name: "std1",
    battle_name: "Demo2",
    scenario_name: "Scenario 1",
    side: a,
    created: "2026-01-01T10:00:00Z",
    modified: "2026-01-02T10:00:00Z",
    status: InProgress(2),
))"#;

    #[test]
    fn current_version_is_written_and_read() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("game.ron");
        let game = Game::Battle(BattleGame::new("std1", "Demo2", "Scenario 1", Side::B));

        write(&path, &game).unwrap();

        let content = std::fs::read_to_string(&path).unwrap();
        assert!(content.starts_with("GameFile("), "{content}");
        assert_eq!(version(&content), Ok(VERSION));
        assert_eq!(read(&path).unwrap(), game);
    }

    #[test]
    fn v0_is_upgraded_and_rewritten() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("game.ron");
        std::fs::write(&path, V0).unwrap();
        std::fs::write(
            dir.path().join("deaths.yml"),
            "side_a: []\nside_b:\n- squad: Riffle\n  individual: {}\n- squad: Riffle\n  individual: {}\n",
        )
        .unwrap();

        assert_eq!(upgrade(&path).unwrap(), Some(0));
        let Game::Battle(game) = read(&path).unwrap();

        assert_eq!(game.name.as_deref(), Some("My game"));
        assert_eq!(game.status, BattleStatus::InProgress(2));
        assert_eq!(game.deaths, BySide::new(0, 2));
        assert_eq!(game.spawns, None);
        assert_eq!(
            std::fs::read_to_string(path.with_extension("ron.v0.bak")).unwrap(),
            V0
        );
        let content = std::fs::read_to_string(&path).unwrap();
        assert_eq!(version(&content), Ok(VERSION));
    }

    #[test]
    fn too_recent_version_is_refused() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("game.ron");
        std::fs::write(
            &path,
            format!("GameFile(version: {}, game: ())", VERSION + 1),
        )
        .unwrap();

        assert!(matches!(
            read(&path),
            Err(crate::Error::Version(VersionError::TooRecent { found, .. })) if found == VERSION + 1
        ));
    }
}
