//! Battle guis are running: back to squads choice when the player battle gui exits
use std::process::{Child, ExitStatus};

use eframe::egui;

use oc_root::battle::ABORTED_EXIT_CODE;

use oc_metrics::event::Mode;

use crate::{metrics, multiplayer::Session, page::Page};

use super::{
    PageContext, battle_in_progress,
    multiplayer_squads::{POLL_INTERVAL, report, send_lobby_state, update_host_lobby},
};

pub fn show(ui: &mut egui::Ui, ctx: &mut PageContext) -> Option<Page> {
    ui.ctx().request_repaint_after(POLL_INTERVAL);
    ui.centered_and_justified(|ui| {
        ui.horizontal(|ui| {
            ui.spinner();
            ui.label("Battle in progress ...");
        });
    });

    match &ctx.multiplayer.session {
        Some(Session::Host(_)) => host(ui, ctx),
        Some(Session::Guest(_)) => guest(ctx),
        None => Some(Page::Multiplayer),
    }
}

/// When the host battle gui exits, the world server is stopped. The game is updated if the
/// battle went to its end, then sent again to the guest.
fn host(ui: &egui::Ui, ctx: &mut PageContext) -> Option<Page> {
    // Lobby keeps working (a guest back after a connection loss needs the game state)
    update_host_lobby(ctx);
    let host = ctx.multiplayer.host()?;
    let exit = exited(&mut host.battle.as_mut()?.gui)?;
    host.battle = None;

    if went_to_end(ctx, Mode::MultiplayerHost, exit) {
        battle_in_progress::update_deployments(ui, ctx);
    }
    send_lobby_state(ctx);
    Some(Page::MultiplayerSquads)
}

fn guest(ctx: &mut PageContext) -> Option<Page> {
    let guest = ctx.multiplayer.guest()?;
    guest.lobby.update();
    let exit = exited(guest.gui.as_mut()?)?;
    guest.gui = None;

    went_to_end(ctx, Mode::MultiplayerGuest, exit);
    Some(Page::MultiplayerSquads)
}

/// Exit of `process`, if it exited
fn exited(process: &mut Child) -> Option<Result<ExitStatus, String>> {
    match process.try_wait() {
        Ok(None) => None,
        Ok(Some(status)) => Some(Ok(status)),
        Err(error) => Some(Err(format!("Wait battle: {error}"))),
    }
}

/// Whether the battle gui exited at battle end (an abort is not reported, an error is)
fn went_to_end(ctx: &mut PageContext, mode: Mode, exit: Result<ExitStatus, String>) -> bool {
    metrics::battle_ended(ctx.feedback, mode, &exit);
    match exit {
        Ok(status) if status.success() => return true,
        Ok(status) if status.code() == Some(ABORTED_EXIT_CODE.into()) => {}
        Ok(status) => {
            report(ctx, format!("Battle exited with error ({status})"));
        }
        Err(error) => {
            report(ctx, error);
        }
    }
    false
}
