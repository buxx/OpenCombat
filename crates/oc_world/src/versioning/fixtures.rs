use std::path::{Path, PathBuf};

use oc_root::format::encode;

use super::{LEGACY_VERSION, MAGIC, VERSION, read, upgrade};
use crate::snapshot::State;

/// Oldest readable version fixture
fn fixture() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join(format!(
        "fixtures/versioning/world_state/v{LEGACY_VERSION}.ocws"
    ))
}

/// Check the values of the (trimmed) real battle end state
fn assert_expected(state: &State, context: &str) {
    assert_altered_tiles(state, context);
    assert_decor(state, context);
    assert_craters(state, context);
    assert_eq!(state.wrecks.len(), 2, "{context}");
    assert_spawns(state, context);
    assert_individuals(state, context);
}

fn debug(value: &dyn std::fmt::Debug) -> String {
    format!("{value:?}")
}

fn assert_altered_tiles(state: &State, context: &str) {
    assert_eq!(state.altered_tiles.len(), 5, "{context}");
    let tile = state.altered_tiles[0].as_ref().expect(context);
    assert_eq!(debug(&tile.i), "WorldTileIndex(267084)", "{context}");
    assert_eq!(debug(&tile.nature), "NatureIndex(4)", "{context}");
    assert!(state.altered_tiles[4].is_none(), "{context}");
}

fn assert_decor(state: &State, context: &str) {
    assert_eq!(state.decor.len(), 5, "{context}");
    let decor = state.decor[0].as_ref().expect(context);
    assert_eq!(debug(&decor.i), "WorldTileIndex(500)", "{context}");
    assert_eq!(decor.tile, 6, "{context}");
    assert_eq!(decor.destruction_resistance, 0.5, "{context}");
}

fn assert_craters(state: &State, context: &str) {
    assert_eq!(state.craters.len(), 3, "{context}");
    let crater = &state.craters[0];
    assert_eq!(
        (crater.position.x, crater.position.y),
        (1622.2827, 2184.263),
        "{context}"
    );
    assert_eq!((crater.sprite, crater.size), (4, 5.0), "{context}");
}

fn assert_spawns(state: &State, context: &str) {
    let names = |zones: &Vec<crate::spawn::SpawnZoneName>| -> Vec<String> {
        zones.iter().map(|zone| zone.0.clone()).collect()
    };
    assert_eq!(
        names(&state.spawns.a),
        [
            "SouthRoad",
            "SouthEstCorner",
            "SouthWestCorner",
            "WestRoad",
            "WoodsEnd"
        ],
        "{context}"
    );
    assert_eq!(state.spawns.b.len(), 7, "{context}");
}

fn assert_individuals(state: &State, context: &str) {
    assert_eq!(state.individuals.len(), 3, "{context}");
    assert_eq!(
        state.individuals[0].uuid.to_string(),
        "75ad4972-81dc-49de-b1d6-be08c3a30ed8",
        "{context}"
    );
}

#[test]
fn v0_fixture_is_read_as_current_state() {
    let state = read(&fixture()).unwrap_or_else(|error| {
        panic!(
            "Read fixture v{LEGACY_VERSION}: {error}. If State layout changed, create a new \
             revision (see `oc_world::versioning`)"
        )
    });

    assert_expected(&state, &format!("Fixture v{LEGACY_VERSION}"));
}

#[test]
fn v0_fixture_is_rewritten_in_current_version() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("world.ocws");
    std::fs::copy(fixture(), &path).unwrap();
    let upgraded = read(&path).unwrap();

    assert_eq!(upgrade(&path).unwrap(), Some(LEGACY_VERSION));
    assert_eq!(upgrade(&path).unwrap(), None, "Already upgraded");

    let content = std::fs::read(&path).unwrap();
    assert_eq!(&content[..MAGIC.len()], MAGIC);
    assert_eq!(content[MAGIC.len()], VERSION);
    let state = read(&path).unwrap();
    assert_expected(
        &state,
        &format!("Fixture v{LEGACY_VERSION} rewritten in v{VERSION}"),
    );
    assert_eq!(
        encode(&state).unwrap().as_slice(),
        encode(&upgraded).unwrap().as_slice()
    );
}
