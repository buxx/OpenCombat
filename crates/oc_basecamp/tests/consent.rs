mod common;

use egui_kittest::kittest::Queryable;
use oc_game::settings::Settings;

#[test]
fn not_asked_player_answers_at_start() {
    let mut basecamp = common::start_with(|app| app.asking_metrics());
    let harness = &mut basecamp.harness;
    assert!(harness.state().is_asking_metrics());

    harness.get_by_label("Don't send").click();
    harness.run();

    assert!(!harness.state().is_asking_metrics());
    assert_eq!(harness.state().settings().metrics, Some(false));
    let saved = Settings::load(basecamp._app_dir.path()).unwrap();
    assert_eq!(saved.metrics, Some(false));
}

#[test]
fn answered_player_is_not_asked_again() {
    let app_dir = tempfile::TempDir::new().unwrap();
    Settings {
        metrics: Some(true),
        ..Default::default()
    }
    .save(app_dir.path())
    .unwrap();

    let basecamp = common::start_in(app_dir, |app| app.asking_metrics());

    assert!(!basecamp.harness.state().is_asking_metrics());
    assert!(basecamp.harness.state().settings().metrics_allowed());
}
