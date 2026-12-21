use std::net::SocketAddr;

use eframe::egui;

use oc_game::{BattleStatus, Game};
use oc_root::side::Side;

use crate::{
    battle::Battle,
    game,
    multiplayer::{
        self, Connecting, Host, HostedGame, Hosting, Mode, Network, Session, lobby::HostLobby,
    },
    page::Page,
};

use super::{PageContext, battle::is_compatible};

pub fn show(ui: &mut egui::Ui, ctx: &mut PageContext) -> Option<Page> {
    if ctx.multiplayer.hosting.is_some() {
        return connecting(ui, ctx);
    }

    let mut host = false;
    egui::Grid::new("host_game").num_columns(2).show(ui, |ui| {
        network_row(ui, ctx);
        mode_row(ui, ctx);
        if ctx.multiplayer.host_form.mode == Mode::Battle {
            game_row(ui, ctx);
            if ctx.multiplayer.host_form.resume {
                saved_game_row(ui, ctx);
            } else {
                scenario_row(ui, ctx);
                side_row(ui, ctx);
                name_row(ui, ctx);
            }
        }
    });
    ui.add_space(8.0);

    match ctx.multiplayer.host_form.mode {
        Mode::Campaign => {
            ui.label("Not implemented yet");
        }
        Mode::Battle => {
            let (ready, hint) = match ctx.multiplayer.host_form.resume {
                true => (resumed_game(ctx).is_some(), "Choose a game"),
                false => (ctx.selected().is_some(), "Choose a scenario"),
            };
            host = ui
                .add_enabled(ready, egui::Button::new("Host"))
                .on_disabled_hover_text(hint)
                .clicked();
        }
    }
    if let Some(error) = &ctx.multiplayer.error {
        ui.colored_label(ui.visuals().error_fg_color, error);
    }

    if host && let Err(error) = start_hosting(ctx) {
        ctx.multiplayer.error = Some(error);
    }
    None
}

/// Wait for the lobby, then create the game
fn connecting(ui: &mut egui::Ui, ctx: &mut PageContext) -> Option<Page> {
    if super::connecting_row(ui, "Opening game on the relay…") {
        ctx.multiplayer.hosting = None;
        return None;
    }
    let hosting = ctx.multiplayer.hosting.as_ref()?;
    let opened = hosting.lobby.poll()?;
    let hosting = ctx.multiplayer.hosting.take()?;
    match opened.and_then(|(relay, lobby)| create_game(ctx, hosting, relay, lobby)) {
        Ok(()) => {
            ctx.multiplayer.error = None;
            Some(Page::MultiplayerSquads)
        }
        Err(error) => {
            ctx.multiplayer.error = Some(error);
            None
        }
    }
}

fn network_row(ui: &mut egui::Ui, ctx: &mut PageContext) {
    let form = &mut ctx.multiplayer.host_form;
    ui.label("Network");
    ui.horizontal(|ui| {
        ui.radio_value(&mut form.network, Network::Local, "Local");
        ui.radio_value(&mut form.network, Network::Relay, "Relay");
        if form.network == Network::Relay {
            let label = ui.label("Relay address");
            ui.text_edit_singleline(&mut form.relay)
                .labelled_by(label.id)
                .on_hover_text(super::RELAY_ADDRESS_HINT);
        }
    });
    ui.end_row();
}

fn mode_row(ui: &mut egui::Ui, ctx: &mut PageContext) {
    let form = &mut ctx.multiplayer.host_form;
    ui.label("Mode");
    ui.horizontal(|ui| {
        ui.radio_value(&mut form.mode, Mode::Battle, "Battle");
        ui.radio_value(&mut form.mode, Mode::Campaign, "Campaign");
    });
    ui.end_row();
}

/// Create a new game or resume a saved one
fn game_row(ui: &mut egui::Ui, ctx: &mut PageContext) {
    let form = &mut ctx.multiplayer.host_form;
    ui.label("Game");
    ui.horizontal(|ui| {
        ui.radio_value(&mut form.resume, false, "New");
        ui.radio_value(&mut form.resume, true, "Resume");
    });
    ui.end_row();
}

/// Name of the new game
fn name_row(ui: &mut egui::Ui, ctx: &mut PageContext) {
    let form = &mut ctx.multiplayer.host_form;
    let label = ui.label("Game name");
    ui.add(
        egui::TextEdit::singleline(&mut form.name)
            .hint_text("Optional")
            .char_limit(64),
    )
    .labelled_by(label.id);
    ui.end_row();
}

/// Saved games (solo or hosted) of the selected mod which can be continued (most recent first)
fn resumable_games<'a>(ctx: &'a PageContext) -> impl Iterator<Item = &'a Game> {
    let selected_mod = ctx.selected_mod;
    ctx.games.iter().filter(move |Game::Battle(game)| {
        game.mod_name == selected_mod && !matches!(game.status, BattleStatus::Finished(_))
    })
}

/// Saved game chosen to be resumed, if still resumable
fn resumed_game<'a>(ctx: &'a PageContext) -> Option<&'a Game> {
    let id = ctx.multiplayer.host_form.resumed?;
    resumable_games(ctx).find(|game| game.id() == id)
}

fn resumed_label(game: &Game, ctx: &PageContext) -> String {
    let Game::Battle(battle_game) = game;
    format!(
        "{} - {}",
        game::label(game, ctx.selected_mod_info()),
        scenario_label(&battle_game.battle_name, &battle_game.scenario_name)
    )
}

fn saved_game_row(ui: &mut egui::Ui, ctx: &mut PageContext) {
    let games: Vec<_> = resumable_games(ctx)
        .map(|game| (game.id(), resumed_label(game, ctx)))
        .collect();
    let selected = resumed_game(ctx).map(|game| game.id());
    let selected_text = games
        .iter()
        .find(|(id, _)| Some(*id) == selected)
        .map_or("Choose a game", |(_, label)| label.as_str())
        .to_string();

    ui.label("Saved game");
    if games.is_empty() {
        ui.weak("No saved game");
    } else {
        egui::ComboBox::from_id_salt("host_saved_game")
            .selected_text(selected_text)
            .show_ui(ui, |ui| {
                for (id, label) in games {
                    if ui.selectable_label(selected == Some(id), label).clicked() {
                        ctx.multiplayer.host_form.resumed = Some(id);
                    }
                }
            });
    }
    ui.end_row();
}

/// Scenarios of battles compatible with the selected mod
fn scenario_row(ui: &mut egui::Ui, ctx: &mut PageContext) {
    let selected = ctx
        .selected()
        .map_or("Choose a scenario".to_string(), |(battle, scenario)| {
            scenario_label(battle.name(), scenario.name())
        });
    ui.label("Scenario");
    egui::ComboBox::from_id_salt("host_scenario")
        .selected_text(selected)
        .show_ui(ui, |ui| {
            for (b, battle) in ctx.battles.iter().enumerate() {
                if !is_compatible(battle, ctx.maps, ctx.selected_mod) {
                    continue;
                }
                for (s, scenario) in battle.scenarios().iter().enumerate() {
                    let current =
                        *ctx.selected_battle == Some(b) && *ctx.selected_scenario == Some(s);
                    let label = scenario_label(battle.name(), scenario.name());
                    if ui.selectable_label(current, label).clicked() {
                        *ctx.selected_battle = Some(b);
                        *ctx.selected_scenario = Some(s);
                    }
                }
            }
        });
    ui.end_row();
}

fn scenario_label(battle: &str, scenario: &str) -> String {
    format!("{battle}: {scenario}")
}

fn side_row(ui: &mut egui::Ui, ctx: &mut PageContext) {
    let names = ctx
        .selected_mod_info()
        .map(|m| (m.a_name.clone(), m.b_name.clone()));
    let (a, b) = names.unwrap_or(("A".into(), "B".into()));
    let form = &mut ctx.multiplayer.host_form;
    ui.label("Your side");
    ui.horizontal(|ui| {
        ui.radio_value(&mut form.side, Side::A, a);
        ui.radio_value(&mut form.side, Side::B, b);
    });
    ui.end_row();
}

/// Start the relay of a local game, then open the lobby on the relay from a background thread
fn start_hosting(ctx: &mut PageContext) -> Result<(), String> {
    let form = &ctx.multiplayer.host_form;
    let game = if form.resume {
        let game = resumed_game(ctx).ok_or("Choose a game")?;
        HostedGame::Resume(Box::new(game.clone()))
    } else {
        match (*ctx.selected_battle, *ctx.selected_scenario) {
            (Some(battle), Some(scenario)) => HostedGame::New {
                battle,
                scenario,
                side: form.side,
                name: form.name.clone(),
            },
            _ => return Err("Choose a scenario".into()),
        }
    };
    let (local_relay, address) = ctx.multiplayer.host_relay()?;
    let lobby = Connecting::start(move || {
        let relay = multiplayer::resolve(&address)?;
        let lobby = HostLobby::open(relay).map_err(|e| format!("Open lobby on {relay}: {e}"))?;
        Ok((relay, lobby))
    });
    ctx.multiplayer.error = None;
    ctx.multiplayer.hosting = Some(Hosting {
        local_relay,
        game,
        lobby,
    });
    Ok(())
}

/// Create (or reopen) the game chosen when "Host" was clicked, hosted in `lobby`
fn create_game(
    ctx: &mut PageContext,
    hosting: Hosting,
    relay: SocketAddr,
    lobby: HostLobby,
) -> Result<(), String> {
    let battles: &[Battle] = ctx.battles;
    match hosting.game {
        HostedGame::New {
            battle,
            scenario,
            side,
            name,
        } => {
            let battle = battles.get(battle).ok_or("Scenario not found")?;
            let scenario = battle
                .scenarios()
                .get(scenario)
                .ok_or("Scenario not found")?;
            let mod_ = ctx
                .selected_mod_info()
                .ok_or_else(|| format!("Mod '{}' not found", ctx.selected_mod))?;
            let created = game::create(ctx.app_dir, battle, scenario, mod_, side, &name)?;
            ctx.games.insert(0, created.clone());
            game::open(ctx, scenario, created)?;
            ctx.multiplayer.host_form.name.clear();
        }
        HostedGame::Resume(saved) => {
            let (b, s) = game::find_scenario(battles, &saved).ok_or("Scenario not found")?;
            // Selection follows the hosted game (as for a new game)
            *ctx.selected_battle = Some(b);
            *ctx.selected_scenario = Some(s);
            game::open(ctx, &battles[b].scenarios()[s], *saved)?;
        }
    }

    ctx.multiplayer.session = Some(Session::Host(Host {
        local_relay: hosting.local_relay,
        relay,
        lobby,
        battle: None,
    }));
    Ok(())
}
