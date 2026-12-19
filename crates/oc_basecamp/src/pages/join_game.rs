use eframe::egui;

use crate::{
    multiplayer::{self, Connecting, Guest, Network, Session, lobby::GuestLobby},
    page::Page,
};

use super::PageContext;

pub fn show(ui: &mut egui::Ui, ctx: &mut PageContext) -> Option<Page> {
    if ctx.multiplayer.joining.is_some() {
        return connecting(ui, ctx);
    }

    let form = &mut ctx.multiplayer.join_form;
    egui::Grid::new("join_game").num_columns(2).show(ui, |ui| {
        ui.label("Network");
        ui.horizontal(|ui| {
            for (network, label) in [(Network::Local, "Local"), (Network::Relay, "Relay")] {
                if ui.radio(form.network == network, label).clicked() {
                    form.set_network(network);
                }
            }
        });
        ui.end_row();

        let label = ui.label("Relay address");
        ui.text_edit_singleline(&mut form.relay)
            .labelled_by(label.id)
            .on_hover_text(super::RELAY_ADDRESS_HINT);
        ui.end_row();

        let label = ui.label("Code");
        ui.text_edit_singleline(&mut form.code)
            .labelled_by(label.id);
        ui.end_row();
    });
    ui.add_space(8.0);

    let ready = !form.code.trim().is_empty();
    let join = ui
        .add_enabled(ready, egui::Button::new("Join"))
        .on_disabled_hover_text("Enter the code given by the host")
        .clicked();
    if let Some(error) = &ctx.multiplayer.error {
        ui.colored_label(ui.visuals().error_fg_color, error);
    }

    if join {
        start_joining(ctx);
    }
    None
}

/// Join the lobby from a background thread
fn start_joining(ctx: &mut PageContext) {
    let address = ctx.multiplayer.join_form.relay.clone();
    let code = ctx.multiplayer.join_code();
    ctx.multiplayer.error = None;
    ctx.multiplayer.joining = Some(Connecting::start(move || {
        let relay = multiplayer::resolve(&address)?;
        let lobby =
            GuestLobby::join(relay, code).map_err(|e| format!("Join game on {relay}: {e}"))?;
        Ok((relay, lobby))
    }));
}

/// Wait for the lobby, then take part in the game
fn connecting(ui: &mut egui::Ui, ctx: &mut PageContext) -> Option<Page> {
    if super::connecting_row(ui, "Joining game on the relay…") {
        ctx.multiplayer.joining = None;
        return None;
    }
    let joined = ctx.multiplayer.joining.as_ref()?.poll()?;
    ctx.multiplayer.joining = None;
    match joined {
        Ok((relay, lobby)) => {
            ctx.multiplayer.error = None;
            ctx.multiplayer.session = Some(Session::Guest(Guest {
                relay,
                lobby,
                slots: vec![],
                gui: None,
            }));
            Some(Page::MultiplayerSquads)
        }
        Err(error) => {
            ctx.multiplayer.error = Some(error);
            None
        }
    }
}
