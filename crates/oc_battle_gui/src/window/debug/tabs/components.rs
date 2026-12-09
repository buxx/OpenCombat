use std::fmt::Display;

use bevy::prelude::*;
use bevy_egui::egui;
use oc_geo::region::RegionXy;
use oc_root::{WcfgInto, WorldConfig, geo::WorldVec2};
use oc_utils::let_some;

use crate::{
    ingame::{
        camera::{GoToPoint, region::Region},
        state::State,
    },
    window::debug::snapshot::{ComponentDetails, DebugSnapshot, Subject},
    world::World,
};

#[derive(Debug, Clone, Copy, Default)]
enum View {
    #[default]
    None,
    Regions,
    Individuals,
    Projectiles,
    Details(ComponentDetails),
}

#[derive(Resource, Default)]
pub struct ComponentsTab {
    view: View,
}

enum Action {
    GoTo(WorldVec2),
    ViewDetails(ComponentDetails),
}

impl ComponentsTab {
    pub fn ui(
        &mut self,
        ui: &mut egui::Ui,
        commands: &mut Commands,
        w: &WorldConfig,
        snapshot: &DebugSnapshot,
        world: &World,
        ingame: &State,
    ) {
        ui.horizontal(|ui| {
            if ui.button("x").clicked() {
                self.view = View::None;
            }
            let regions = format!("Regions ({})", snapshot.regions.len());
            if ui.button(regions).clicked() {
                self.view = View::Regions;
            }
            let individuals = format!("Individuals ({})", snapshot.individuals.len());
            if ui.button(individuals).clicked() {
                self.view = View::Individuals;
            }
            let projectiles = format!("Projectiles ({})", snapshot.projectiles.len());
            if ui.button(projectiles).clicked() {
                self.view = View::Projectiles;
            }
        });

        let action = match self.view {
            View::None => None,
            View::Regions => {
                regions(ui, w, &snapshot.regions);
                None
            }
            View::Individuals => subjects(ui, &snapshot.individuals, ingame),
            View::Projectiles => subjects(ui, &snapshot.projectiles, ingame),
            View::Details(details_) => {
                details(ui, details_, world);
                None
            }
        };

        match action {
            Some(Action::GoTo(point)) => commands.trigger(GoToPoint(point)),
            Some(Action::ViewDetails(details)) => self.view = View::Details(details),
            None => {}
        }
    }
}

fn regions(ui: &mut egui::Ui, w: &WorldConfig, regions: &[Region]) {
    ui.vertical(|ui| {
        for region in regions {
            let region: RegionXy = region.0.into_(w);
            ui.label(format!("{}.{}", region.0.0, region.0.1));
        }
    });
}

fn subjects<I: Display>(
    ui: &mut egui::Ui,
    subjects: &[Subject<I>],
    ingame: &State,
) -> Option<Action> {
    let squads_individuals = ingame.selected_squads_individuals();
    let individuals = ingame.selected_individuals();
    let mut action = None;

    ui.vertical(|ui| {
        for subject in subjects {
            let selected = match subject.details {
                ComponentDetails::Individual(_) if squads_individuals.is_empty() => false,
                ComponentDetails::Individual(i) => {
                    if !individuals.is_empty() {
                        individuals.contains(&i)
                    } else {
                        squads_individuals.contains(&i)
                    }
                }
                ComponentDetails::Projectile(_) => false,
            };

            ui.horizontal(|ui| {
                if ui.button("⏵").clicked() {
                    action = Some(Action::GoTo(subject.position.into()));
                }
                if ui.button("*").clicked() {
                    action = Some(Action::ViewDetails(subject.details));
                }
                let infos = subject
                    .infos
                    .iter()
                    .map(|(k, v)| format!("{k}={v}"))
                    .collect::<Vec<_>>()
                    .join(" ");
                let (position, region) = (subject.position, subject.region);
                let text = egui::RichText::new(format!(
                    "{} {}.{} ({}.{}) {}",
                    subject.i, position.x, position.y, region.0.0, region.0.1, infos
                ));
                ui.label(if selected { text.strong() } else { text });
            });
        }
    });

    action
}

fn details(ui: &mut egui::Ui, details: ComponentDetails, world: &World) {
    match details {
        ComponentDetails::Individual(i) => {
            let_some!(individual = world.individual(i), return);
            egui::ScrollArea::vertical().show(ui, |ui| {
                ui.add(egui::Label::new(format!("{individual:#?}")).wrap());
            });
        }
        ComponentDetails::Projectile(id) => {
            ui.label(format!("No details for projectile {id}"));
        }
    }
}
