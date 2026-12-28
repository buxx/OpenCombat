use eframe::egui;

use oc_deployment::deployment::Deployment;
use oc_game::{BattleStatus, Game};

use oc_metrics::event::Mode;

use crate::{game, launch, map_view, metrics, page::Page};

use super::PageContext;

pub fn show(ui: &mut egui::Ui, ctx: &mut PageContext) -> Option<Page> {
    let Some(deployment) = ctx.deployment.as_ref() else {
        ui.label("No deployment loaded");
        return None;
    };

    let Some(current) = ctx.current_game.as_ref() else {
        ui.label("No current game");
        return None;
    };
    let Game::Battle(battle_game) = current;
    if let BattleStatus::Finished(_) = battle_game.status {
        return Some(Page::BattleFinished);
    }
    let fights = battle_game.status.fights();
    let map_path = game::minimap_path(ctx.app_dir, current);
    let mod_info = ctx.selected_mod_info();

    squads_panel(ui, deployment, ctx.squad_slots, true);

    #[cfg(feature = "debug")]
    let (player, scenario) = (*ctx.selected_side, ctx.selected().map(|(_, s)| s));
    let mut start = false;
    egui::Panel::bottom("choose_squads_actions").show(ui, |ui| {
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            let ready = ctx.squad_slots.iter().any(Option::is_some);
            let text = if fights > 0 {
                "Continue battle"
            } else {
                "Start battle"
            };
            let button = egui::Button::new(egui::RichText::new(text).size(20.0));
            let response = ui
                .add_enabled(ready, button)
                .on_disabled_hover_text("Choose at least one squad");
            start = response.clicked();
            #[cfg(feature = "debug")]
            ai_choices(ui, ctx.ais, player, scenario);
            ui.checkbox(ctx.record, "⟳ Replay")
                .on_hover_text("Replay it later from the Replays page");
        });
    });

    egui::CentralPanel::default().show(ui, |ui| {
        ui.label(format!("Fights played: {fights}"));
        ui.separator();

        map_view::right_panel(ui, "choose_squads", &map_path, |ui| {
            deaths(ui, *ctx.deaths, mod_info);
        });

        slots(ui, deployment, ctx.squad_slots, true);
    });

    if !start {
        return None;
    }

    match launch::start(ctx) {
        Ok(child) => {
            *ctx.battle_process = Some(child);
            if let Some((battle, scenario)) = ctx.selected() {
                metrics::battle_started(
                    ctx.feedback,
                    Mode::Solo,
                    ctx.selected_mod,
                    battle,
                    scenario,
                );
            }
            Some(Page::BattleInProgress)
        }
        Err(error) => {
            ctx.errors.push(format!("Start battle: {error}"));
            *ctx.show_errors = true;
            None
        }
    }
}

/// Debug lists to choose AI playing each side (shown right to left, so B before A)
#[cfg(feature = "debug")]
fn ai_choices(
    ui: &mut egui::Ui,
    ais: &mut oc_root::side::BySide<launch::AiChoice>,
    player: Option<oc_root::side::Side>,
    scenario: Option<&crate::battle::Scenario>,
) {
    use oc_root::side::Side;

    for side in [Side::B, Side::A] {
        let choice = ais.get_mut(side);
        let text = |choice: launch::AiChoice| match (choice, player, scenario) {
            (launch::AiChoice::Default, Some(player), Some(scenario)) => {
                let resolved = choice.resolve(side, player, scenario);
                let resolved = resolved.map_or("None", |kind| kind.label());
                format!("Default ({resolved})")
            }
            _ => choice.label().to_string(),
        };
        egui::ComboBox::from_id_salt(("ai_choice", side))
            .selected_text(text(*choice))
            .show_ui(ui, |ui| {
                for value in launch::AiChoice::all() {
                    ui.selectable_value(choice, value, text(value));
                }
            });
        ui.label(format!("Side {side:?} AI"));
    }
}

/// Dead individuals count of each side (named by mod when known)
pub fn deaths(
    ui: &mut egui::Ui,
    deaths: oc_root::side::BySide<usize>,
    mod_info: Option<&crate::mods::ModInfo>,
) {
    use oc_root::side::Side;

    ui.add_space(4.0);
    ui.strong("Deaths");
    for (side, count) in deaths {
        let name = mod_info.map_or_else(
            || side.letter().to_string(),
            |m| match side {
                Side::A => m.a_name.clone(),
                Side::B => m.b_name.clone(),
            },
        );
        ui.label(format!("{name}: {count}"));
    }
}

/// Left panel listing `deployment` squads: a click puts the squad in the first empty slot
pub fn squads_panel(
    ui: &mut egui::Ui,
    deployment: &Deployment,
    slots: &mut [Option<usize>],
    editable: bool,
) {
    egui::Panel::left("squads_list")
        .resizable(true)
        .default_size(220.0)
        .show(ui, |ui| {
            ui.strong("Squads");
            ui.separator();

            egui::ScrollArea::vertical().show(ui, |ui| {
                for (index, squad) in deployment.squads.iter().enumerate() {
                    let placed = slots.contains(&Some(index));
                    ui.horizontal(|ui| {
                        let button = egui::Button::selectable(false, &squad.label);
                        let response = ui.add_enabled(editable && !placed, button);
                        ui.label(soldiers_text(squad.individuals.len()));
                        if response.clicked()
                            && let Some(slot) = slots.iter_mut().find(|s| s.is_none())
                        {
                            *slot = Some(index);
                        }
                    });
                }
            });
        });
}

/// Squads in slots, removable
pub fn slots(
    ui: &mut egui::Ui,
    deployment: &Deployment,
    slots: &mut [Option<usize>],
    editable: bool,
) {
    ui.strong("Slots");
    ui.separator();

    for (number, slot) in slots.iter_mut().enumerate() {
        ui.horizontal(|ui| {
            ui.label(format!("{}.", number + 1));
            match slot.and_then(|index| deployment.squads.get(index)) {
                Some(squad) => {
                    ui.label(&squad.label);
                    ui.label(soldiers_text(squad.individuals.len()));
                    if ui
                        .add_enabled(editable, egui::Button::new("Remove"))
                        .clicked()
                    {
                        *slot = None;
                    }
                }
                None => {
                    ui.weak("empty");
                }
            }
        });
    }
}

/// One "o" by soldier
fn soldiers_text(soldiers: usize) -> String {
    "o".repeat(soldiers)
}
