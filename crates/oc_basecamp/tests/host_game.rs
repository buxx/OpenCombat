//! Host page: a new hosted game is named and saved, then it can be resumed.
//! No battle is played (local relay only, no battle gui).

mod common;

use std::time::{Duration, Instant};

use eframe::egui::accesskit::Role;
use egui_kittest::{Harness, kittest::Queryable};
use oc_basecamp::{app::App, page::Page};
use oc_game::Game;

const TIMEOUT: Duration = Duration::from_secs(30);
const POLL_INTERVAL: Duration = Duration::from_millis(50);

type Basecamp = Harness<'static, App>;

#[test]
fn hosted_game_is_named_then_resumed() {
    let mut basecamp = common::start_with(|app| app.with_local_relay_port(0));
    let harness = &mut basecamp.harness;
    common::select_mod(harness, "tests1");
    common::click_through(
        harness,
        &[
            ("Multiplayer", Page::Multiplayer),
            ("Host game", Page::HostGame),
        ],
    );

    // New game
    harness.get_by_value("Choose a scenario").click();
    harness.run_ok();
    harness.get_by_label("Test1: Scenario 1").click();
    harness.run_ok();
    harness
        .get_by_role_and_label(Role::TextInput, "Game name")
        .focus();
    harness.run_ok();
    harness
        .get_by_role_and_label(Role::TextInput, "Game name")
        .type_text("Friday game");
    harness.run_ok();
    host(harness);

    let hosted = harness
        .state()
        .current_game()
        .cloned()
        .expect("hosted game");
    let Game::Battle(battle_game) = &hosted;
    assert_eq!(battle_game.name.as_deref(), Some("Friday game"));
    assert_eq!(harness.state().games(), std::slice::from_ref(&hosted));

    // Leave, then host it again
    common::click_through(
        harness,
        &[
            ("Multiplayer", Page::Multiplayer),
            ("Leave game", Page::Multiplayer),
            ("Host game", Page::HostGame),
            ("Resume", Page::HostGame),
        ],
    );
    harness.get_by_value("Choose a game").click();
    harness.run_ok();
    harness
        .get_by(|node| {
            node.label()
                .is_some_and(|label| label.starts_with("Friday game ("))
        })
        .click();
    harness.run_ok();
    host(harness);

    assert_eq!(harness.state().current_game(), Some(&hosted));
    assert_eq!(harness.state().error_messages(), &[] as &[String]);
}

/// Click "Host", then run until the squads page is shown (lobby is opened from a thread)
fn host(harness: &mut Basecamp) {
    harness.get_by_label("Host").click();
    let started = Instant::now();
    while harness.state().page() != Page::MultiplayerSquads
        && harness.state().multiplayer_error().is_none()
    {
        assert!(started.elapsed() < TIMEOUT, "timeout while hosting");
        std::thread::sleep(POLL_INTERVAL);
        harness.step();
    }
    assert_eq!(
        harness.state().page(),
        Page::MultiplayerSquads,
        "multiplayer error: {:?}",
        harness.state().multiplayer_error()
    );
    harness.run_ok();
}
