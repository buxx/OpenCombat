//! End-to-end: a basecamp hosts a local multiplayer game, another basecamp joins it. Both choose
//! their squads, play a battle (ended by the guest battle gui), then come back to squads choice.
//!
//! Needs a display, the debug battle gui and the debug world server (searched in `target/debug`)
//! built first. Run with `just test-basecamp-multiplayer` (or as part of `just test-e2e`).
#![cfg(feature = "e2e")]

mod common;

use std::time::{Duration, Instant};

use eframe::egui::{Key, Modifiers, accesskit::Role};
use egui_kittest::{Harness, kittest::Queryable};
use oc_basecamp::{app::App, page::Page};

/// Maximum time for a step involving the network (lobby messages, battle guis)
const TIMEOUT: Duration = Duration::from_secs(300);
const POLL_INTERVAL: Duration = Duration::from_millis(100);

type Basecamp = Harness<'static, App>;

#[test]
fn local_multiplayer_battle_test1_is_played_then_continued() {
    // Guest battle gui ends the battle, host battle gui exits at its end
    let mut host = common::start_with(|app| {
        app.with_battle_args(vec!["--debug-exit-at-end".into()])
            .with_local_relay_port(0)
    });
    let mut guest = common::start_with(|app| app.with_battle_args(vec!["--debug-auto-end".into()]));
    let (host, guest) = (&mut host.harness, &mut guest.harness);

    let (code, relay_port) = host_game(host);
    join_game(guest, &format!("127.0.0.1:{relay_port}"), &code);

    wait(host, guest, "guest receives the game", |_, guest| {
        guest.query_by_label("Ready").is_some()
    });
    click(guest, "Ready", Page::MultiplayerSquads);
    wait(host, guest, "host sees the guest ready", |host, _| {
        host.query_by_label("Player ready").is_some()
    });
    click(host, "Start battle", Page::MultiplayerBattle);

    wait(host, guest, "battle end", |host, guest| {
        host.state().page() == Page::MultiplayerSquads
            && guest.state().page() == Page::MultiplayerSquads
            && guest.query_by_label("Fights played: 1").is_some()
    });
    for basecamp in [&mut *host, &mut *guest] {
        // Render the page shown since the battle end (the last frame can still be the battle one)
        basecamp.run_ok();
        assert_eq!(basecamp.state().error_messages(), &[] as &[String]);
        decline_comment(basecamp);
    }
    // Battle can be continued: the guest chooses its squads again
    host.get_by_label("Continue battle");
    guest.get_by_label("Ready");
}

/// Ended battle invites the player to comment it: decline
fn decline_comment(basecamp: &mut Basecamp) {
    assert!(
        basecamp.state().is_commenting(),
        "no comment invite after battle"
    );
    basecamp.get_by_label("Not now").click();
    basecamp.run_ok();
    assert!(!basecamp.state().is_commenting());
}

/// Host a local battle of scenario "Test1: Scenario 1": returns lobby code and relay port
fn host_game(host: &mut Basecamp) -> (String, u16) {
    common::select_mod(host, "tests1");
    common::click_through(
        host,
        &[
            ("Multiplayer", Page::Multiplayer),
            ("Host game", Page::HostGame),
        ],
    );
    host.get_by_value("Choose a scenario").click();
    host.run_ok();
    host.get_by_label("Test1: Scenario 1").click();
    host.run_ok();
    click_and_wait(host, "Host", Page::MultiplayerSquads);

    let (code, relay) = host.state_mut().hosted_lobby().expect("hosted game");
    (code, relay.port())
}

fn join_game(guest: &mut Basecamp, relay: &str, code: &str) {
    common::click_through(
        guest,
        &[
            ("Multiplayer", Page::Multiplayer),
            ("Join game", Page::JoinGame),
        ],
    );
    replace_text(guest, "Relay address", relay);
    replace_text(guest, "Code", code);
    click_and_wait(guest, "Join", Page::MultiplayerSquads);
}

fn replace_text(basecamp: &mut Basecamp, label: &str, text: &str) {
    basecamp
        .get_by_role_and_label(Role::TextInput, label)
        .focus();
    basecamp.run_ok();
    basecamp.key_press_modifiers(Modifiers::COMMAND, Key::A);
    basecamp
        .get_by_role_and_label(Role::TextInput, label)
        .type_text(text);
    basecamp.run_ok();
}

fn click(basecamp: &mut Basecamp, label: &str, page: Page) {
    basecamp.get_by_label(label).click();
    basecamp.run_ok();
    assert_eq!(
        basecamp.state().page(),
        page,
        "after clicking '{label}' (errors: {:?}, multiplayer error: {:?})",
        basecamp.state().error_messages(),
        basecamp.state().multiplayer_error(),
    );
}

/// Click, then run until `page` is shown (the relay is reached from a background thread)
fn click_and_wait(basecamp: &mut Basecamp, label: &str, page: Page) {
    basecamp.get_by_label(label).click();
    let started = Instant::now();
    while basecamp.state().page() != page && basecamp.state().multiplayer_error().is_none() {
        assert!(
            started.elapsed() < TIMEOUT,
            "timeout after clicking '{label}'"
        );
        std::thread::sleep(POLL_INTERVAL);
        basecamp.step();
    }
    assert_eq!(
        basecamp.state().page(),
        page,
        "after clicking '{label}' (errors: {:?}, multiplayer error: {:?})",
        basecamp.state().error_messages(),
        basecamp.state().multiplayer_error(),
    );
}

/// Run both basecamps until `done`
fn wait(
    host: &mut Basecamp,
    guest: &mut Basecamp,
    what: &str,
    done: impl Fn(&Basecamp, &Basecamp) -> bool,
) {
    let started = Instant::now();
    while !done(host, guest) {
        for (name, basecamp) in [("host", &*host), ("guest", &*guest)] {
            let errors = basecamp.state().error_messages();
            assert!(
                errors.is_empty(),
                "{name} errors while waiting for {what}: {errors:?}"
            );
        }
        assert!(started.elapsed() < TIMEOUT, "timeout waiting for {what}");
        std::thread::sleep(POLL_INTERVAL);
        host.step();
        guest.step();
    }
}
