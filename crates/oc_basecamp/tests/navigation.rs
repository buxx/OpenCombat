mod common;

use egui_kittest::kittest::Queryable;
use oc_basecamp::page::Page;

#[test]
fn starts_on_home_without_errors() {
    let basecamp = common::start();

    assert_eq!(basecamp.harness.state().page(), Page::Home);
    assert_eq!(basecamp.harness.state().error_messages(), &[] as &[String]);
}

#[test]
fn navigate_to_battle_and_back_home() {
    let mut basecamp = common::start();
    let harness = &mut basecamp.harness;

    harness.get_by_label("Solo").click();
    harness.run();
    assert_eq!(harness.state().page(), Page::Solo);

    harness.get_by_label("Battle").click();
    harness.run();
    assert_eq!(harness.state().page(), Page::Battle);

    // Breadcrumb link
    harness.get_by_label("Home").click();
    harness.run();
    assert_eq!(harness.state().page(), Page::Home);
}

/// Write a fake record `file` in `records` folder, of map `map` (version 3)
fn write_record(records: &std::path::Path, file: &str, map: &str, recorded: u64) {
    std::fs::create_dir_all(records).unwrap();
    let header = oc_replay::Header {
        side: oc_root::side::Side::A,
        source: oc_replay::Source::Server("127.0.0.1:6589".parse().unwrap()),
        recorded,
        mod_: oc_replay::Named {
            name: "std1".into(),
            version: 1,
        },
        map: oc_replay::Named {
            name: map.into(),
            version: 3,
        },
        game_version: None,
    };
    oc_replay::Writer::create(&records.join(file), &header)
        .unwrap()
        .flush()
        .unwrap();
}

/// Type `text` in the (only) text field
fn type_in_field(harness: &mut egui_kittest::Harness<'static, oc_basecamp::app::App>, text: &str) {
    use eframe::egui::accesskit::Role;
    harness.get_by_role(Role::TextInput).focus();
    harness.run_ok();
    harness.get_by_role(Role::TextInput).type_text(text);
    harness.run_ok();
}

#[test]
fn replays_page_lists_records() {
    let mut basecamp = common::start();
    let records = basecamp._app_dir.path().join("Records");
    write_record(&records, "a.ocrec", "demo2", 1_700_000_000);
    // Not a record: ignored
    std::fs::write(records.join("notes.txt"), "").unwrap();
    let harness = &mut basecamp.harness;

    harness.get_by_label("Replays").click();
    harness.run();
    assert_eq!(harness.state().page(), Page::Replays);

    let date = chrono::DateTime::from_timestamp(1_700_000_000, 0)
        .unwrap()
        .with_timezone(&chrono::Local)
        .format("%Y-%m-%d %H:%M:%S");
    harness.get_by_label(&format!("std1@1 demo2@3 {date}"));
    assert_eq!(harness.state().error_messages(), &[] as &[String]);
}

#[test]
fn new_named_game_skips_prepare_battle_once_created() {
    use eframe::egui::accesskit::Role;

    let mut basecamp = common::start();
    let harness = &mut basecamp.harness;

    common::select_mod(harness, "tests1");

    for label in ["Solo", "Battle", "Test1", "Scenario 1", "New game"] {
        harness.get_by_label(label).click();
        harness.run_ok();
    }
    assert_eq!(harness.state().page(), Page::NewBattle);

    harness.get_by_role(Role::TextInput).focus();
    harness.run_ok();
    harness.get_by_role(Role::TextInput).type_text("My game");
    harness.run_ok();
    harness.get_by_label("Start").click();
    harness.run_ok();
    assert_eq!(harness.state().page(), Page::PrepareBattle);

    harness.get_by_label("Choose Allied").click();
    harness.run_ok();
    assert_eq!(
        harness.state().page(),
        Page::ChooseSquads,
        "errors: {:?}",
        harness.state().error_messages()
    );

    // Game name replaces "New Battle" in breadcrumb, prepare battle is no more reachable
    harness.get_by_label("My game (Allied)");
    assert!(harness.query_by_label("Prepare Battle").is_none());
    harness.get_by_label("Start battle");

    // Game is listed with its name
    harness.get_by_label("Battle").click();
    harness.run_ok();
    harness.get_by_label("My game (Allied)");
}

#[test]
fn click_on_selected_scenario_unselect_it() {
    let mut basecamp = common::start();
    let harness = &mut basecamp.harness;

    common::select_mod(harness, "tests1");

    for label in ["Solo", "Battle", "Test1", "Scenario 1"] {
        harness.get_by_label(label).click();
        harness.run_ok();
    }
    assert!(harness.query_by_label("Select a scenario").is_none());

    // Scenario name is both in list and in header: first one is the list item
    harness
        .get_all_by_label("Scenario 1")
        .next()
        .unwrap()
        .click();
    harness.run_ok();
    harness.get_by_label("Select a scenario");
}

#[test]
fn replays_filter_and_delete() {
    let mut basecamp = common::start();
    let records = basecamp._app_dir.path().join("Records");
    write_record(&records, "a.ocrec", "FakeMapA", 1_700_000_000);
    write_record(&records, "b.ocrec", "fakemapa", 1_700_000_100);
    write_record(&records, "c.ocrec", "FakeMapB", 1_700_000_200);
    write_record(&records, "d.ocrec", "FakeMapB", 1_700_000_300);
    let harness = &mut basecamp.harness;

    harness.get_by_label("Replays").click();
    harness.run_ok();
    harness.get_by_label("Delete displayed (4)");

    // Filter ignores case
    type_in_field(harness, "FAKEMAPA");
    harness.get_by_label("Delete displayed (2)").click();
    harness.run_ok();
    harness.get_by_label("Delete 2 displayed?");
    harness.get_by_label("Confirm").click();
    harness.run_ok();

    assert!(!records.join("a.ocrec").exists());
    assert!(!records.join("b.ocrec").exists());
    assert!(records.join("c.ocrec").exists());
    harness.get_by_label("No replay matches the filter");

    // Single delete
    harness.get_by_label("✖").click();
    harness.run_ok();
    harness.get_by_label("Delete displayed (2)");
    harness.get_all_by_label("🗑").next().unwrap().click();
    harness.run_ok();
    harness.get_by_label("Delete displayed (1)");
    let remaining = std::fs::read_dir(&records).unwrap().count();
    assert_eq!(remaining, 1);
    assert_eq!(harness.state().error_messages(), &[] as &[String]);
}

#[test]
fn saved_games_filter_and_delete() {
    use oc_game::{BattleGame, Game};
    use oc_root::side::Side;

    let app_dir = tempfile::TempDir::new().unwrap();
    let games: Vec<Game> = ["Alpha one", "alpha two", "Bravo", "Charlie"]
        .into_iter()
        .map(|name| {
            let game = BattleGame::new("tests1", "Test1", "Scenario 1", Side::A)
                .with_name(Some(name.into()));
            let game = Game::Battle(game);
            game.save(app_dir.path()).unwrap();
            game
        })
        .collect();
    let mut basecamp = common::start_in(app_dir, |app| app);
    let harness = &mut basecamp.harness;
    common::select_mod(harness, "tests1");
    for label in ["Solo", "Battle", "Test1", "Scenario 1"] {
        harness.get_by_label(label).click();
        harness.run_ok();
    }
    harness.get_by_label("Delete displayed (4)");

    type_in_field(harness, "ALPHA");
    assert!(harness.query_by_label("Bravo (Allied)").is_none());
    harness.get_by_label("Delete displayed (2)").click();
    harness.run_ok();
    // Cancel keeps games
    harness.get_by_label("Cancel").click();
    harness.run_ok();
    harness.get_by_label("Delete displayed (2)").click();
    harness.run_ok();
    harness.get_by_label("Confirm").click();
    harness.run_ok();

    let app_dir = basecamp._app_dir.path();
    let harness = &mut basecamp.harness;
    assert!(!games[0].dir(app_dir).exists());
    assert!(!games[1].dir(app_dir).exists());
    assert_eq!(harness.state().games().len(), 2);

    harness.get_by_label("✖").click();
    harness.run_ok();
    harness.get_by_label("Bravo (Allied)");
    harness.get_all_by_label("🗑").next().unwrap().click();
    harness.run_ok();
    assert_eq!(harness.state().games().len(), 1);
    assert_eq!(
        games[2].dir(app_dir).exists() as u8 + games[3].dir(app_dir).exists() as u8,
        1
    );
    assert_eq!(harness.state().error_messages(), &[] as &[String]);
}
