use eframe::egui;

use crate::page::Page;

use super::PageContext;

pub fn show(ui: &mut egui::Ui, ctx: &mut PageContext) -> Option<Page> {
    // Back from the host or join page: a pending attempt is abandoned
    ctx.multiplayer.hosting = None;
    ctx.multiplayer.joining = None;

    if ctx.multiplayer.session.is_none() {
        return super::button_row(
            ui,
            [("Host game", Page::HostGame), ("Join game", Page::JoinGame)],
        );
    }

    // Game in progress (left through navigation)
    let next = super::button_row(
        ui,
        [
            ("Return to game", Page::MultiplayerSquads),
            ("Leave game", Page::Multiplayer),
        ],
    );
    if next == Some(Page::Multiplayer) {
        ctx.multiplayer.session = None;
    }
    next
}
