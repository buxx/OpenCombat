//! Each player chooses its squads; the host starts the battle once the guest is ready
use std::{path::PathBuf, time::Duration};

use eframe::egui;

use oc_deployment::deployment::Deployment;
use oc_game::{BattleStatus, Game};
use oc_metrics::event::Mode;
use oc_relay::protocol::RoomCode;
use oc_root::side::BySide;

use crate::{
    battle::{Battle, Scenario},
    game, launch, map_view, metrics, minimap,
    mods::ModInfo,
    multiplayer::{
        Host, HostBattle, Session,
        lobby::GuestStatus,
        protocol::{LobbyState, Slots},
        stop,
        versions::Versions,
    },
    page::Page,
};

use super::{
    PageContext,
    choose_squads::{deaths, slots, squads_panel},
};

/// Delay between two lobby checks
pub const POLL_INTERVAL: Duration = Duration::from_millis(250);

/// What the player asked on this page
enum Action {
    Leave,
    StartBattle,
    /// Guest is ready with its chosen squads (or not ready anymore, to change them)
    Ready(bool),
}

/// What the squads screen shows
struct Screen<'a> {
    deployment: &'a Deployment,
    fights: usize,
    deaths: BySide<usize>,
    map: PathBuf,
    mod_info: Option<&'a ModInfo>,
    finished: bool,
    /// Squads can be changed
    editable: bool,
}

pub fn show(ui: &mut egui::Ui, ctx: &mut PageContext) -> Option<Page> {
    ui.ctx().request_repaint_after(POLL_INTERVAL);
    match &ctx.multiplayer.session {
        Some(Session::Host(_)) => host(ui, ctx),
        Some(Session::Guest(_)) => guest(ui, ctx),
        None => Some(Page::Multiplayer),
    }
}

fn host(ui: &mut egui::Ui, ctx: &mut PageContext) -> Option<Page> {
    if let Some(reason) = update_host_lobby(ctx) {
        return leave(ctx, format!("Lobby closed: {reason}"));
    }

    let (Some(deployment), Some(current)) = (ctx.deployment.as_ref(), ctx.current_game.as_ref())
    else {
        ui.label("No current game");
        return None;
    };
    let Game::Battle(battle_game) = current;
    let finished = matches!(battle_game.status, BattleStatus::Finished(_));
    let screen = Screen {
        deployment,
        fights: battle_game.status.fights(),
        deaths: battle_game.deaths,
        map: game::minimap_path(ctx.app_dir, current),
        mod_info: ctx.selected_mod_info(),
        finished,
        editable: !finished,
    };
    let host = ctx.multiplayer.host()?;

    egui::Panel::top("lobby_info").show(ui, |ui| lobby_info(ui, host));
    let can_start =
        host.lobby.guest_slots().is_some() && ctx.squad_slots.iter().any(Option::is_some);
    let action = squads_screen(ui, &screen, ctx.squad_slots, |ui| {
        start_button(ui, screen.fights, can_start).then_some(Action::StartBattle)
    });

    match action? {
        Action::Leave => leave(ctx, None),
        Action::StartBattle => match start_host_battle(ctx) {
            Ok(()) => Some(Page::MultiplayerBattle),
            Err(error) => report(ctx, format!("Start battle: {error}")),
        },
        Action::Ready(_) => None,
    }
}

fn guest(ui: &mut egui::Ui, ctx: &mut PageContext) -> Option<Page> {
    let (mods, maps) = (ctx.mods, ctx.maps);
    let guest = ctx.multiplayer.guest()?;
    guest.lobby.update();
    if let Some(reason) = guest.lobby.closed.clone() {
        return back_to_join(ctx, format!("Left game: {reason}"));
    }
    // Nothing is downloaded: the guest must have the same game, mod and map as the host
    if let Some(versions) = &guest.lobby.versions
        && let Err(error) = versions.check(crate::GAME_VERSION, mods, maps)
    {
        return back_to_join(ctx, error);
    }
    if let Some(room) = guest.lobby.battle.take() {
        return match join_guest_battle(ctx, room) {
            Ok(()) => Some(Page::MultiplayerBattle),
            Err(error) => report(ctx, format!("Join battle: {error}")),
        };
    }

    let (battles, mods, app_dir) = (ctx.battles, ctx.mods, ctx.app_dir);
    let guest = ctx.multiplayer.guest()?;
    let Some(state) = &guest.lobby.state else {
        ui.horizontal(|ui| {
            ui.spinner();
            ui.label("Waiting for the host ...");
        });
        return leave_button(ui, ctx);
    };
    let Some((battle, scenario)) = find_scenario(battles, state) else {
        ui.label(format!(
            "Scenario '{}' of battle '{}' not found: install the same game version as the host",
            state.scenario_name, state.battle_name
        ));
        return leave_button(ui, ctx);
    };
    if std::mem::take(&mut guest.lobby.renewed) {
        guest.slots = default_slots(state, scenario);
    }

    if guest.lobby.host_lost {
        ui.colored_label(ui.visuals().warn_fg_color, "Host connection lost ...");
    }
    let screen = Screen {
        deployment: &state.deployment,
        fights: state.fights,
        deaths: state.deaths,
        map: minimap::scenario_path(app_dir, battle, scenario, &state.mod_name),
        mod_info: mods.iter().find(|m| m.name == state.mod_name),
        finished: state.finished,
        editable: !guest.lobby.ready && !state.finished,
    };
    let ready = guest.lobby.ready;
    let can_be_ready = guest.slots.iter().any(Option::is_some);
    let action = squads_screen(ui, &screen, &mut guest.slots, |ui| {
        ready_button(ui, ready, can_be_ready)
    });

    match action? {
        Action::Leave => leave(ctx, None),
        Action::Ready(ready) => {
            let guest = ctx.multiplayer.guest()?;
            let slots = ready.then(|| guest.slots.clone());
            guest.lobby.set_ready(slots);
            None
        }
        Action::StartBattle => None,
    }
}

/// Guest leaves the game, back to the join page showing why
fn back_to_join(ctx: &mut PageContext, error: String) -> Option<Page> {
    ctx.multiplayer.session = None;
    ctx.multiplayer.error = Some(error);
    Some(Page::JoinGame)
}

/// Squads list, slots and map, with `actions` (and Leave) at the bottom
fn squads_screen(
    ui: &mut egui::Ui,
    screen: &Screen,
    squad_slots: &mut [Option<usize>],
    actions: impl FnOnce(&mut egui::Ui) -> Option<Action>,
) -> Option<Action> {
    squads_panel(ui, screen.deployment, squad_slots, screen.editable);

    let mut action = None;
    egui::Panel::bottom("multiplayer_squads_actions").show(ui, |ui| {
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            if screen.finished {
                ui.heading("Battle finished");
            } else {
                action = actions(ui);
            }
            if ui.button("Leave").clicked() {
                action = Some(Action::Leave);
            }
        });
    });

    egui::CentralPanel::default().show(ui, |ui| {
        ui.label(format!("Fights played: {}", screen.fights));
        ui.separator();
        map_view::right_panel(ui, "multiplayer_squads", &screen.map, |ui| {
            deaths(ui, screen.deaths, screen.mod_info);
        });
        slots(ui, screen.deployment, squad_slots, screen.editable);
    });

    action
}

/// Apply lobby events, and send the lobby state to a guest who needs it. Returns why the lobby
/// is closed, if it is.
pub fn update_host_lobby(ctx: &mut PageContext) -> Option<String> {
    let host = ctx.multiplayer.host()?;
    let needs_state = host.lobby.update();
    if let Some(reason) = host.lobby.closed.clone() {
        return Some(reason);
    }
    if needs_state {
        send_lobby_state(ctx);
    }
    None
}

/// Send the guest its view of the game
pub fn send_lobby_state(ctx: &mut PageContext) {
    match lobby_state(ctx) {
        Ok(state) => {
            if let Some(host) = ctx.multiplayer.host() {
                host.lobby.send_state(state);
            }
        }
        Err(error) => {
            report(ctx, format!("Send game to player: {error}"));
        }
    }
}

fn lobby_state(ctx: &PageContext) -> Result<LobbyState, String> {
    let game = ctx.current_game.as_ref().ok_or("No current game")?;
    let Game::Battle(battle_game) = game;
    let side = battle_game.side.opposite();
    let battle = ctx
        .battles
        .iter()
        .find(|battle| battle.name() == battle_game.battle_name)
        .ok_or_else(|| format!("Battle '{}' not found", battle_game.battle_name))?;
    Ok(LobbyState {
        versions: Versions::local(ctx.mods, ctx.maps, &battle_game.mod_name, battle.map())?,
        mod_name: battle_game.mod_name.clone(),
        battle_name: battle_game.battle_name.clone(),
        scenario_name: battle_game.scenario_name.clone(),
        side,
        deployment: launch::load_deployment(&game.dir(ctx.app_dir), side)?,
        fights: battle_game.status.fights(),
        deaths: battle_game.deaths,
        finished: matches!(battle_game.status, BattleStatus::Finished(_)),
    })
}

/// Start the world server in a new room of the relay, then the host battle gui, and tell the
/// guest to join
fn start_host_battle(ctx: &mut PageContext) -> Result<(), String> {
    let side = (*ctx.selected_side).ok_or("No side selected")?;
    let host = ctx.multiplayer.host().ok_or("Not hosting")?;
    let guest_slots = host
        .lobby
        .guest_slots()
        .cloned()
        .ok_or("Player is not ready")?;
    let relay = host.relay;
    let slots = BySide::from_fn(|s| match s == side {
        true => ctx.squad_slots.clone(),
        false => guest_slots.clone(),
    });
    let room = RoomCode::random();

    let mut server = launch::start_relay_server(ctx, &slots, relay, &room)?;
    let gui = launch::join_relay_battle(ctx.app_dir, ctx.battle_args, side, relay, &room)
        .inspect_err(|_| stop(&mut server))?;

    let host = ctx.multiplayer.host().ok_or("Not hosting")?;
    host.lobby.send_battle(room);
    host.battle = Some(HostBattle { server, gui });
    if let Some((battle, scenario)) = ctx.selected() {
        metrics::battle_started(
            ctx.feedback,
            Mode::MultiplayerHost,
            ctx.selected_mod,
            battle,
            scenario,
        );
    }
    Ok(())
}

fn join_guest_battle(ctx: &mut PageContext, room: RoomCode) -> Result<(), String> {
    let (app_dir, battle_args) = (ctx.app_dir, ctx.battle_args);
    let guest = ctx.multiplayer.guest().ok_or("Not a guest")?;
    let side = guest.lobby.state.as_ref().ok_or("No game received")?.side;
    let gui = launch::join_relay_battle(app_dir, battle_args, side, guest.relay, &room)?;
    guest.gui = Some(gui);
    if let Some(state) = &guest.lobby.state
        && let Some((battle, scenario)) = find_scenario(ctx.battles, state)
    {
        metrics::battle_started(
            ctx.feedback,
            Mode::MultiplayerGuest,
            &state.mod_name,
            battle,
            scenario,
        );
    }
    Ok(())
}

/// Battle and scenario of the hosted game, in the guest battles
fn find_scenario<'a>(
    battles: &'a [Battle],
    state: &LobbyState,
) -> Option<(&'a Battle, &'a Scenario)> {
    let battle = battles
        .iter()
        .find(|battle| battle.name() == state.battle_name)?;
    let scenario = battle
        .scenarios()
        .iter()
        .find(|scenario| scenario.name() == state.scenario_name)?;
    Some((battle, scenario))
}

/// Scenario default squads of the guest side
fn default_slots(state: &LobbyState, scenario: &Scenario) -> Slots {
    let side = scenario.side(state.side);
    launch::default_slots(&state.deployment, &side.default, side.squad_count)
}

fn lobby_info(ui: &mut egui::Ui, host: &Host) {
    let code = &host.lobby.code.0;
    ui.horizontal(|ui| {
        ui.label("Code:");
        ui.label(egui::RichText::new(code).size(24.0).strong());
        if ui.button("Copy").clicked() {
            ui.ctx().copy_text(code.clone());
        }
    });
    if let Some(address) = host.local_address() {
        ui.label(format!("Address: {address}"));
    }
    ui.label(guest_status_text(&host.lobby.guest_status));
}

fn guest_status_text(status: &GuestStatus) -> &'static str {
    match status {
        GuestStatus::Absent => "Waiting for a player ...",
        GuestStatus::Choosing => "Player choosing squads",
        GuestStatus::Ready(_) => "Player ready",
    }
}

fn start_button(ui: &mut egui::Ui, fights: usize, enabled: bool) -> bool {
    let text = match fights {
        0 => "Start battle",
        _ => "Continue battle",
    };
    let button = egui::Button::new(egui::RichText::new(text).size(20.0));
    ui.add_enabled(enabled, button)
        .on_disabled_hover_text("Choose at least one squad, and wait for the player to be ready")
        .clicked()
}

/// Ready (once a squad is chosen), or Not ready to change squads
fn ready_button(ui: &mut egui::Ui, ready: bool, can_be_ready: bool) -> Option<Action> {
    if ready {
        let clicked = ui.button("Not ready").clicked();
        ui.label("Waiting for the host to start the battle");
        return clicked.then_some(Action::Ready(false));
    }
    let button = egui::Button::new(egui::RichText::new("Ready").size(20.0));
    ui.add_enabled(can_be_ready, button)
        .on_disabled_hover_text("Choose at least one squad")
        .clicked()
        .then_some(Action::Ready(true))
}

fn leave_button(ui: &mut egui::Ui, ctx: &mut PageContext) -> Option<Page> {
    match ui.button("Leave").clicked() {
        true => leave(ctx, None),
        false => None,
    }
}

/// Leave the multiplayer game (lobby, relay and battle processes are closed)
fn leave(ctx: &mut PageContext, error: impl Into<Option<String>>) -> Option<Page> {
    ctx.multiplayer.session = None;
    ctx.multiplayer.error = error.into();
    Some(Page::Multiplayer)
}

pub fn report(ctx: &mut PageContext, error: String) -> Option<Page> {
    ctx.errors.push(error);
    *ctx.show_errors = true;
    None
}
