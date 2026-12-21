use std::path::PathBuf;

use eframe::egui;

use crate::{page::Page, replays};

use super::{PageContext, delete_button, filter_row, matches_filter};

pub fn show(ui: &mut egui::Ui, ctx: &mut PageContext) -> Option<Page> {
    if ctx.records.is_none() || ui.button("Refresh").clicked() {
        let (records, errors) = replays::load_all(ctx.app_dir);
        ctx.errors.extend(errors);
        *ctx.records = Some(records);
    }
    let records = ctx.records.as_deref().unwrap_or_default();

    ui.separator();

    if records.is_empty() {
        ui.label("No replay yet: check \"Record for replay\" before starting a battle.");
        return None;
    }

    let (filter, delete_displayed) = filter_row(ui, "replays", |filter| {
        records
            .iter()
            .filter(|record| matches_filter(&record.name(), filter))
            .count()
    });
    let displayed: Vec<_> = records
        .iter()
        .filter(|record| matches_filter(&record.name(), &filter))
        .collect();

    ui.separator();

    let mut play = None;
    let mut delete: Vec<PathBuf> = vec![];
    if displayed.is_empty() {
        ui.weak("No replay matches the filter");
    }
    egui::ScrollArea::vertical().show(ui, |ui| {
        for record in &displayed {
            ui.horizontal(|ui| {
                if delete_button(ui) {
                    delete.push(record.path.clone());
                }
                let button = egui::Button::selectable(false, record.name());
                if ui
                    .add(button)
                    .on_hover_text(record.path.display().to_string())
                    .clicked()
                {
                    play = Some(*record);
                }
            });
        }
    });
    if delete_displayed {
        delete = displayed.iter().map(|record| record.path.clone()).collect();
    }

    if let Some(record) = play {
        match replays::play(record, ctx.battle_args) {
            Ok(child) => ctx.replay_processes.push(child),
            Err(error) => {
                ctx.errors.push(format!("Play replay: {error}"));
                *ctx.show_errors = true;
            }
        }
    }

    if !delete.is_empty() {
        delete_records(ctx, &delete);
    }

    None
}

fn delete_records(ctx: &mut PageContext, paths: &[PathBuf]) {
    let Some(records) = ctx.records.as_mut() else {
        return;
    };
    records.retain(|record| {
        if !paths.contains(&record.path) {
            return true;
        }
        match replays::delete(record) {
            Ok(()) => false,
            Err(error) => {
                ctx.errors.push(error);
                *ctx.show_errors = true;
                true
            }
        }
    });
}
