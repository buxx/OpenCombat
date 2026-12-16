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

#[test]
fn replays_page_lists_records() {
    let mut basecamp = common::start();
    let records = basecamp._app_dir.path().join("Records");
    std::fs::create_dir_all(&records).unwrap();
    let header = oc_replay::Header {
        side: oc_root::side::Side::A,
        source: oc_replay::Source::Server("127.0.0.1:6589".parse().unwrap()),
        recorded: 1_700_000_000,
        mod_: oc_replay::Named {
            name: "std1".into(),
            version: 1,
        },
        map: oc_replay::Named {
            name: "demo2".into(),
            version: 3,
        },
        game_version: None,
    };
    oc_replay::Writer::create(&records.join("a.ocrec"), &header)
        .unwrap()
        .flush()
        .unwrap();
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

    harness.get_by_role(Role::ComboBox).click();
    harness.run_ok();
    harness.get_by_label("tests1").click();
    harness.run_ok();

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
    use eframe::egui::accesskit::Role;

    let mut basecamp = common::start();
    let harness = &mut basecamp.harness;

    harness.get_by_role(Role::ComboBox).click();
    harness.run_ok();
    harness.get_by_label("tests1").click();
    harness.run_ok();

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
