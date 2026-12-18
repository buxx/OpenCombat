use std::{path::Path, process::Child};

use eframe::egui;

use oc_deployment::deployment::Deployment;
use oc_game::Game;
use oc_root::side::{BySide, Side};

pub mod battle;
pub mod battle_finished;
pub mod battle_in_progress;
pub mod campaign;
pub mod choose_squads;
pub mod home;
pub mod host_game;
pub mod join_game;
pub mod multiplayer;
pub mod multiplayer_battle;
pub mod multiplayer_squads;
pub mod new_battle;
pub mod prepare_battle;
pub mod replays;
pub mod solo;

/// Hover text of relay address fields
const RELAY_ADDRESS_HINT: &str = "Host name or IP, with ':port' (7100 when none)";

use crate::{
    battle::{Battle, Scenario},
    launch::AiChoice,
    map::Map,
    mods::ModInfo,
    multiplayer::Multiplayer,
    page::Page,
    replays::Record,
};

pub struct PageContext<'a> {
    pub app_dir: &'a Path,
    pub battles: &'a [Battle],
    pub maps: &'a [Map],
    pub selected_battle: &'a mut Option<usize>,
    pub selected_scenario: &'a mut Option<usize>,
    pub games: &'a mut Vec<Game>,
    pub current_game: &'a mut Option<Game>,
    pub game_name: &'a mut String,
    pub errors: &'a mut Vec<String>,
    pub show_errors: &'a mut bool,
    pub show_all_battles: &'a mut bool,
    pub mods: &'a [ModInfo],
    pub selected_mod: &'a str,
    pub selected_side: &'a mut Option<Side>,
    pub deployment: &'a mut Option<Deployment>,
    pub squad_slots: &'a mut Vec<Option<usize>>,
    pub deaths: &'a mut BySide<usize>,
    pub battle_process: &'a mut Option<Child>,
    pub battle_args: &'a [String],
    pub record: &'a mut bool,
    /// AI playing each side (debug feature)
    pub ais: &'a mut BySide<AiChoice>,
    pub records: &'a mut Option<Vec<Record>>,
    pub replay_processes: &'a mut Vec<Child>,
    pub multiplayer: &'a mut Multiplayer,
}

impl<'a> PageContext<'a> {
    pub fn selected_mod_info(&self) -> Option<&'a ModInfo> {
        let mods: &'a [ModInfo] = self.mods;
        mods.iter().find(|m| m.name == self.selected_mod)
    }

    pub fn selected(&self) -> Option<(&'a Battle, &'a Scenario)> {
        let battles: &'a [Battle] = self.battles;
        let battle = battles.get((*self.selected_battle)?)?;
        let scenario = battle.scenarios().get((*self.selected_scenario)?)?;
        Some((battle, scenario))
    }
}

/// Spinner while a host or join attempt waits for the relay. Returns true when cancelled.
pub fn connecting_row(ui: &mut egui::Ui, what: &str) -> bool {
    // Polled again soon: the result comes from another thread
    ui.ctx()
        .request_repaint_after(std::time::Duration::from_millis(100));
    ui.horizontal(|ui| {
        ui.spinner();
        ui.label(what);
        ui.button("Cancel").clicked()
    })
    .inner
}

pub fn button_row(ui: &mut egui::Ui, items: [(&str, Page); 2]) -> Option<Page> {
    let mut clicked = None;
    let spacing = ui.spacing().item_spacing;
    let avail = ui.available_size();
    let size = egui::vec2(((avail.x - spacing.x) / 2.0).max(50.0), avail.y.min(200.0));

    ui.horizontal(|ui| {
        for (label, page) in items {
            let button = egui::Button::new(egui::RichText::new(label).size(28.0));
            if ui.add_sized(size, button).clicked() {
                clicked = Some(page);
            }
        }
    });

    clicked
}

pub fn not_implemented(ui: &mut egui::Ui) -> Option<Page> {
    ui.label("not yet implemented");
    None
}
