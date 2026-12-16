use std::{
    path::{Path, PathBuf},
    time::Duration,
};

use oc_geo::{region::WorldRegionIndex, tile::WorldTileIndex};
use oc_network::ToClient;
use oc_root::{
    battle::BattlePhase,
    craters::CraterType,
    geo::{WorldVec2, WorldVec3},
    side::Side,
};
use oc_utils::percent::Percent;
use oc_world::{crater::Crater, decor::Decor, support::SupportType};

use super::{OLDEST_READABLE_VERSION, VERSION, file_version, upgrade};
use crate::{Header, Named, Reader, Source, Writer};

/// Oldest readable version fixture
fn fixture() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join(format!(
        "fixtures/versioning/record/v{OLDEST_READABLE_VERSION}.ocrec"
    ))
}

/// Header of every fixture (game version is not checked: it is the one which wrote the fixture)
fn header() -> Header {
    Header {
        side: Side::B,
        source: Source::Server("127.0.0.1:4255".parse().unwrap()),
        recorded: 1_700_000_000,
        mod_: Named {
            name: "std1".into(),
            version: 3,
        },
        map: Named {
            name: "Demo2".into(),
            version: 7,
        },
        game_version: None,
    }
}

/// Recorded messages of every fixture
fn messages() -> Vec<ToClient> {
    let mortar = || SupportType::new("Mortar");
    vec![
        ToClient::SetBattlePhase(BattlePhase::Deployment),
        ToClient::SetBattlePhase(BattlePhase::Fight),
        ToClient::Elapsed(Duration::from_secs(1), Duration::from_secs(60)),
        ToClient::SetSupportCount(mortar(), 3),
        ToClient::SupportExecuted(mortar()),
        ToClient::Collision(WorldVec3::new(1., 2., 3.), Duration::from_millis(15)),
        ToClient::RemovedDecor(
            WorldRegionIndex(4),
            vec![WorldTileIndex(10), WorldTileIndex(11)],
        ),
        ToClient::Craters(
            WorldRegionIndex(4),
            vec![Crater::new(
                WorldVec2::new(10., 20.),
                CraterType::Mud,
                2,
                5.,
            )],
        ),
        ToClient::Decor(
            WorldRegionIndex(5),
            vec![Decor {
                i: WorldTileIndex(12),
                tile: 7,
                destruction_resistance: 0.5,
            }],
        ),
        ToClient::Smoke(
            WorldRegionIndex(6),
            vec![(WorldTileIndex(13), Percent::new(0.4))],
        ),
    ]
}

fn elapsed(i: usize) -> Duration {
    Duration::from_millis(i as u64 * 10)
}

/// Recorded frames of every fixture: messages and their elapsed time
fn frames() -> Vec<(Duration, ToClient)> {
    messages()
        .into_iter()
        .enumerate()
        .map(|(i, message)| (elapsed(i), message))
        .collect()
}

/// Check `reader` header and frames are the fixture ones
fn assert_expected(reader: Reader, context: &str) {
    assert_header(reader.header(), context);
    assert_frames(reader, context);
}

fn assert_header(header: &Header, context: &str) {
    let expected = self::header();
    assert_eq!(header.side, expected.side, "{context}");
    assert!(
        matches!(header.source, Source::Server(address) if address.to_string() == "127.0.0.1:4255"),
        "{context}"
    );
    assert_eq!(header.recorded, expected.recorded, "{context}");
    assert_eq!(header.mod_, expected.mod_, "{context}");
    assert_eq!(header.map, expected.map, "{context}");
    // Fixture records no game version (none in version 4 header)
    assert_eq!(header.game_version, None, "{context}");
}

fn assert_frames(reader: Reader, context: &str) {
    let frames = reader
        .map(|frame| frame.map(|frame| (frame.elapsed, frame.message)))
        .collect::<Result<Vec<_>, _>>()
        .unwrap_or_else(|error| panic!("{context}: {error}"));
    // Messages are not comparable: compare their debug representation
    assert_eq!(
        format!("{frames:#?}"),
        format!("{:#?}", self::frames()),
        "{context}"
    );
}

#[test]
fn oldest_fixture_exists() {
    let path = fixture();
    assert!(
        path.is_file(),
        "Missing fixture '{}': run `cargo test -p oc_replay -- --ignored write_oldest_fixture`",
        path.display()
    );
    assert_eq!(file_version(&path).unwrap(), OLDEST_READABLE_VERSION);
}

#[test]
fn oldest_fixture_is_read() {
    let context = format!("Fixture v{OLDEST_READABLE_VERSION}");
    let reader = Reader::open(&fixture()).unwrap_or_else(|error| {
        panic!(
            "{context}: {error}. If record layout changed, create a new revision \
             (see `oc_replay::versioning`)"
        )
    });

    assert_expected(reader, &context);
}

#[test]
fn oldest_fixture_is_rewritten_in_current_version() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("record.ocrec");
    std::fs::copy(fixture(), &path).unwrap();

    let expected = (OLDEST_READABLE_VERSION < VERSION).then_some(OLDEST_READABLE_VERSION);
    assert_eq!(upgrade(&path).unwrap(), expected);
    assert_eq!(upgrade(&path).unwrap(), None, "Already upgraded");

    assert_eq!(file_version(&path).unwrap(), VERSION);
    let context = format!("Fixture v{OLDEST_READABLE_VERSION} rewritten in v{VERSION}");
    assert_expected(Reader::open(&path).unwrap(), &context);
}

/// Write the oldest readable version fixture, when it is the current version (after messages
/// layout changed). Never overwrites an existing one.
#[test]
#[ignore]
fn write_oldest_fixture() {
    let path = fixture();
    assert!(
        !path.exists(),
        "Fixture '{}' already exists",
        path.display()
    );
    assert_eq!(
        OLDEST_READABLE_VERSION, VERSION,
        "Only current version fixture can be written"
    );
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();

    let mut writer = Writer::create(&path, &header()).unwrap();
    for (elapsed, message) in frames() {
        writer.write(elapsed, &message).unwrap();
    }
    writer.flush().unwrap();
}
