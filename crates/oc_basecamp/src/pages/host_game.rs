use std::net::SocketAddr;

use eframe::egui;

use oc_root::side::Side;

use crate::{
    battle::Battle,
    game,
    multiplayer::{self, Connecting, Host, Hosting, Mode, Network, Session, lobby::HostLobby},
    page::Page,
};

use super::{PageContext, battle::is_compatible};

/// Name of games created to be hosted
const GAME_NAME: &str = "Multiplayer";

pub fn show(ui: &mut egui::Ui, ctx: &mut PageContext) -> Option<Page> {
    if ctx.multiplayer.hosting.is_some() {
        return connecting(ui, ctx);
    }

    let mut host = false;
    egui::Grid::new("host_game").num_columns(2).show(ui, |ui| {
        network_row(ui, ctx);
        mode_row(ui, ctx);
        if ctx.multiplayer.host_form.mode == Mode::Battle {
            scenario_row(ui, ctx);
            side_row(ui, ctx);
        }
    });
    ui.add_space(8.0);

    match ctx.multiplayer.host_form.mode {
        Mode::Campaign => {
            ui.label("Not implemented yet");
        }
        Mode::Battle => {
            let ready = ctx.selected().is_some();
            host = ui
                .add_enabled(ready, egui::Button::new("Host"))
                .on_disabled_hover_text("Choose a scenario")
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
    let (battle, scenario) = match (*ctx.selected_battle, *ctx.selected_scenario) {
        (Some(battle), Some(scenario)) => (battle, scenario),
        _ => return Err("Choose a scenario".into()),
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
        battle,
        scenario,
        side: ctx.multiplayer.host_form.side,
        lobby,
    });
    Ok(())
}

/// Create the game of the scenario chosen when "Host" was clicked, hosted in `lobby`
fn create_game(
    ctx: &mut PageContext,
    hosting: Hosting,
    relay: SocketAddr,
    lobby: HostLobby,
) -> Result<(), String> {
    let battles: &[Battle] = ctx.battles;
    let battle = battles.get(hosting.battle).ok_or("Scenario not found")?;
    let scenario = battle
        .scenarios()
        .get(hosting.scenario)
        .ok_or("Scenario not found")?;
    let mod_ = ctx
        .selected_mod_info()
        .ok_or_else(|| format!("Mod '{}' not found", ctx.selected_mod))?;
    let created = game::create(ctx.app_dir, battle, scenario, mod_, hosting.side, GAME_NAME)?;
    ctx.games.insert(0, created.clone());
    game::open(ctx, scenario, created)?;

    ctx.multiplayer.session = Some(Session::Host(Host {
        local_relay: hosting.local_relay,
        relay,
        lobby,
        battle: None,
    }));
    Ok(())
}
