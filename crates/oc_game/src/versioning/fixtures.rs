use std::path::{Path, PathBuf};

use chrono::{DateTime, Utc};
use oc_root::side::{BySide, Side};

use super::{VERSION, read, upgrade, write};
use crate::{BattleGame, BattleStatus, Game};

const GAME_FILE: &str = "game.ron";

fn fixtures_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("fixtures/versioning/game")
}

fn fixture_dir(version: u32) -> PathBuf {
    fixtures_dir().join(format!("v{version}"))
}

fn current_fixture() -> PathBuf {
    fixture_dir(VERSION).join(GAME_FILE)
}

/// Version of the game file at `path`
fn file_version(path: &Path) -> Result<u32, String> {
    super::version(&std::fs::read_to_string(path).unwrap())
}

/// The game described by v0 fixture, as read with current version (no spawns: the fixture has
/// no `world.ocws` file)
fn expected_v0() -> Game {
    expected(None)
}

/// The game described by current version fixture
fn expected_current() -> Game {
    expected(Some(BySide::new(
        vec!["A1".to_string(), "A2".to_string()],
        vec!["B1".to_string()],
    )))
}

/// The game described by fixtures, as read with current version
fn expected(spawns: Option<BySide<Vec<String>>>) -> Game {
    let date = |value: &str| value.parse::<DateTime<Utc>>().unwrap();
    Game::Battle(BattleGame {
        id: "6f1c5a3e-3f0a-4c4e-9a52-1d1f6b0c2a11".parse().unwrap(),
        name: Some("Fixture".to_string()),
        mod_name: "std1".to_string(),
        battle_name: "Demo2".to_string(),
        scenario_name: "Scenario 1".to_string(),
        side: Side::B,
        created: date("2026-01-01T10:00:00Z"),
        modified: date("2026-01-02T10:00:00Z"),
        status: BattleStatus::InProgress(2),
        deaths: BySide::new(1, 2),
        spawns,
    })
}

/// Copy of v0 fixture folder in a temporary folder (reading an old version rewrites it)
fn copy_v0() -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    for entry in std::fs::read_dir(fixture_dir(0)).unwrap() {
        let path = entry.unwrap().path();
        std::fs::copy(&path, dir.path().join(path.file_name().unwrap())).unwrap();
    }
    dir
}

#[test]
fn v0_fixture_is_read_as_current_game() {
    let dir = copy_v0();
    let path = dir.path().join(GAME_FILE);

    let game = read(&path).unwrap_or_else(|error| {
        panic!(
            "Read fixture v0: {error}. If game types changed, create a new revision \
             (see `oc_game::versioning`)"
        )
    });

    assert_eq!(game, expected_v0(), "Fixture v0");
    assert_eq!(upgrade(&path).unwrap(), Some(0), "Fixture v0 upgraded");
    assert_eq!(file_version(&path), Ok(VERSION), "Fixture v0 rewritten");
    assert_eq!(read(&path).unwrap(), expected_v0(), "Fixture v0 rewritten");
}

#[test]
fn current_fixture_exists() {
    let path = current_fixture();
    assert!(
        path.is_file(),
        "Missing fixture '{}': delete previous current version fixture and run \
         `cargo test -p oc_game -- --ignored write_current_fixture`",
        path.display()
    );
    assert_eq!(file_version(&path), Ok(VERSION));
}

#[test]
fn current_fixture_is_read() {
    let game = read(&current_fixture()).unwrap_or_else(|error| {
        panic!(
            "Read fixture v{VERSION}: {error}. If game types changed, create a new revision \
             (see `oc_game::versioning`)"
        )
    });

    assert_eq!(game, expected_current(), "Fixture v{VERSION}");
}

/// Write fixture of current version (never overwrites an existing one)
#[test]
#[ignore]
fn write_current_fixture() {
    let path = current_fixture();
    assert!(
        !path.exists(),
        "Fixture '{}' already exists",
        path.display()
    );
    write(&path, &expected_current()).unwrap();
}

#[test]
fn current_fixture_is_not_upgraded() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join(GAME_FILE);
    std::fs::copy(current_fixture(), &path).unwrap();

    assert_eq!(upgrade(&path).unwrap(), None);

    assert_eq!(
        std::fs::read_dir(dir.path()).unwrap().count(),
        1,
        "No backup"
    );
}
