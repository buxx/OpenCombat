use std::time::Duration;

use bevy::prelude::*;
use bevy_egui::egui;
use oc_mod::{
    DEFAULT_HUMAN_DEFAULT_STAND_UP_FIRE_METERS, Mod,
    ammunition::IndexedAmmunition,
    armament::IndexedShotMode,
    weapons::{IndexedWeapon, WeaponType},
};
use oc_root::{physics::Meters, side::Side};
use strum::IntoEnumIterator;

use crate::ingame::{
    debug::projectile::SpawnProjectileProfile,
    input::left_click::{
        LeftClickMode, LeftClickModeType, SetLeftClick, explosion::DebugExplosive,
    },
    lov::{LovClickMode, SpawnLovConfig, SpawnProjectileClickMode},
};

/// Left click mode chosen from debug window, and its parameters
#[derive(Resource)]
pub struct LeftClickTool {
    mode: LeftClickModeType,
    spawn_weapon_type: WeaponType,
    spawn_weapon: Option<IndexedWeapon>,
    spawn_ammunition: Option<IndexedAmmunition>,
    spawn_shot: Option<IndexedShotMode>,
    spawn_projectile_click_mode: SpawnProjectileClickMode,
    spawn_repeat: u8,
    spawn_projectile_plus_z: Meters,
    spawn_projectile_side: Side,
    explosive: Option<DebugExplosive>,
    lov_click_mode: LovClickMode,
    lov_start_plus_z: Meters,
    lov_end_plus_z: Meters,
}

impl Default for LeftClickTool {
    fn default() -> Self {
        Self {
            mode: LeftClickModeType::Select,
            spawn_weapon_type: Default::default(),
            spawn_weapon: None,
            spawn_ammunition: None,
            spawn_shot: None,
            spawn_projectile_click_mode: Default::default(),
            spawn_repeat: 1,
            spawn_projectile_plus_z: DEFAULT_HUMAN_DEFAULT_STAND_UP_FIRE_METERS,
            spawn_projectile_side: Side::A,
            explosive: None,
            lov_click_mode: Default::default(),
            lov_start_plus_z: DEFAULT_HUMAN_DEFAULT_STAND_UP_FIRE_METERS,
            lov_end_plus_z: Meters(0.),
        }
    }
}

impl LeftClickTool {
    /// Prepare projectile spawn with first rifle of the mod
    pub fn fire_with_first_rifle(&mut self, mod_: &Mod) {
        self.mode = LeftClickModeType::SpawnProjectile;
        self.spawn_weapon_type = WeaponType::Rifle;
        self.spawn_weapon = mod_
            .weapons
            .iter()
            .find(|weapon| weapon.is_type(WeaponType::Rifle))
            .cloned();
        self.spawn_ammunition = self.spawn_weapon.as_ref().and_then(|weapon| {
            mod_.ammunitions
                .iter()
                .find(|ammunition| weapon.ammunitions().contains(ammunition))
                .cloned()
        });
        self.spawn_shot = self
            .spawn_weapon
            .as_ref()
            .and_then(|weapon| weapon.shots().first().cloned());
    }

    pub fn line_of_view(&mut self, commands: &mut Commands) {
        self.mode = LeftClickModeType::LineOfView;
        commands.trigger(SetLeftClick(LeftClickMode::LineOfView(
            SpawnLovConfig::default(),
        )));
    }

    pub fn ui(&mut self, ui: &mut egui::Ui, commands: &mut Commands, mod_: &Mod) {
        let mode_before = self.mode;

        egui::ComboBox::from_label("Left click mode")
            .selected_text(self.mode.name())
            .show_ui(ui, |ui| {
                for item in LeftClickModeType::iter() {
                    ui.selectable_value(&mut self.mode, item, item.name());
                }
            });
        let mode_changed = mode_before != self.mode;

        match self.mode {
            LeftClickModeType::Dragging
            | LeftClickModeType::Order // TODO: must have OrderType list too
            | LeftClickModeType::Support => {}
            LeftClickModeType::Select => {
                commands.trigger(SetLeftClick(LeftClickMode::Select));
            }
            LeftClickModeType::LineOfView => self.ui_line_of_view(ui, commands),
            LeftClickModeType::SpawnProjectile => self.ui_spawn_projectile(ui, commands, mod_),
            LeftClickModeType::Explosion => self.ui_explosion(ui, commands, mod_, mode_changed),
        }

        if mode_changed && self.mode == LeftClickModeType::LineOfView {
            let lov = LeftClickMode::LineOfView(SpawnLovConfig::default());
            commands.trigger(SetLeftClick(lov));
        }
    }

    fn ui_line_of_view(&mut self, ui: &mut egui::Ui, commands: &mut Commands) {
        let before = (
            self.lov_click_mode,
            self.lov_start_plus_z,
            self.lov_end_plus_z,
        );

        egui::ComboBox::new("click_mode", "")
            .selected_text(self.lov_click_mode.to_string())
            .show_ui(ui, |ui| {
                for item in LovClickMode::iter() {
                    ui.selectable_value(&mut self.lov_click_mode, item, item.to_string());
                }
            });

        ui.horizontal(|ui| {
            plus_z(ui, &mut self.lov_start_plus_z, "+ start z");
            ui.separator();
            plus_z(ui, &mut self.lov_end_plus_z, "+ end z");
        });

        if before
            != (
                self.lov_click_mode,
                self.lov_start_plus_z,
                self.lov_end_plus_z,
            )
        {
            commands.trigger(SetLeftClick(LeftClickMode::LineOfView(SpawnLovConfig {
                click: self.lov_click_mode,
                start_plus_z: self.lov_start_plus_z,
                stop_plus_z: self.lov_end_plus_z,
            })));
        }
    }

    fn ui_spawn_projectile(&mut self, ui: &mut egui::Ui, commands: &mut Commands, mod_: &Mod) {
        let weapon_type_before = self.spawn_weapon_type;
        let weapon_before = self.spawn_weapon.clone();

        ui.horizontal(|ui| {
            egui::ComboBox::new("weapon_type", "")
                .selected_text(self.spawn_weapon_type.name())
                .show_ui(ui, |ui| {
                    for item in WeaponType::iter() {
                        ui.selectable_value(&mut self.spawn_weapon_type, item, item.name());
                    }
                });

            egui::ComboBox::new("weapon", "")
                .selected_text(name_of(&self.spawn_weapon, |w| w.name()))
                .show_ui(ui, |ui| {
                    let items = mod_
                        .weapons
                        .iter()
                        .filter(|w| w.is_type(self.spawn_weapon_type));
                    for item in items {
                        ui.selectable_value(
                            &mut self.spawn_weapon,
                            Some(item.clone()),
                            item.name(),
                        );
                    }
                });

            if let Some(weapon) = &self.spawn_weapon {
                egui::ComboBox::new("ammunition", "")
                    .selected_text(name_of(&self.spawn_ammunition, |a| a.name()))
                    .show_ui(ui, |ui| {
                        for item in weapon.ammunitions() {
                            let name = item.name();
                            ui.selectable_value(
                                &mut self.spawn_ammunition,
                                Some(item.clone()),
                                name,
                            );
                        }
                    });

                egui::ComboBox::new("shot_mode", "")
                    .selected_text(name_of(&self.spawn_shot, |s| s.name()))
                    .show_ui(ui, |ui| {
                        for item in weapon.shots() {
                            ui.selectable_value(
                                &mut self.spawn_shot,
                                Some(item.clone()),
                                item.name(),
                            );
                        }
                    });
            }

            egui::ComboBox::new("click_mode", "")
                .selected_text(self.spawn_projectile_click_mode.to_string())
                .show_ui(ui, |ui| {
                    for item in SpawnProjectileClickMode::iter() {
                        let name = item.to_string();
                        ui.selectable_value(&mut self.spawn_projectile_click_mode, item, name);
                    }
                });
        });

        ui.horizontal(|ui| {
            ui.add(
                egui::DragValue::new(&mut self.spawn_repeat)
                    .range(1..=255)
                    .speed(1),
            );
            ui.label("count");
            ui.separator();
            plus_z(ui, &mut self.spawn_projectile_plus_z, "+z");
            ui.separator();
            egui::ComboBox::new("side", "")
                .selected_text(self.spawn_projectile_side.letter().to_string())
                .show_ui(ui, |ui| {
                    ui.selectable_value(&mut self.spawn_projectile_side, Side::A, "A");
                    ui.selectable_value(&mut self.spawn_projectile_side, Side::B, "B");
                });
            ui.label("side");
        });

        if weapon_type_before != self.spawn_weapon_type {
            self.spawn_weapon = None;
        }
        if weapon_before != self.spawn_weapon {
            self.spawn_ammunition = None;
            self.spawn_shot = None;
        }

        if let (Some(weapon), Some(ammunition), Some(shot)) =
            (&self.spawn_weapon, &self.spawn_ammunition, &self.spawn_shot)
        {
            let spawn = SpawnProjectileProfile::new(
                weapon.index(),
                ammunition.index(),
                shot.index(),
                self.spawn_repeat,
                self.spawn_projectile_plus_z,
                self.spawn_projectile_side,
                Duration::ZERO,
            );
            commands.trigger(SetLeftClick(LeftClickMode::SpawnProjectile(spawn)));
        }
    }

    fn ui_explosion(
        &mut self,
        ui: &mut egui::Ui,
        commands: &mut Commands,
        mod_: &Mod,
        mode_changed: bool,
    ) {
        let before = self.explosive;
        let selected = self
            .explosive
            .map(|explosive| explosive.name(mod_))
            .unwrap_or_default();

        egui::ComboBox::new("explosion_explosive", "Explosive")
            .selected_text(selected)
            .show_ui(ui, |ui| {
                ui.label("Shells");
                for item in &mod_.shells {
                    let value = Some(DebugExplosive::Shell(item.index()));
                    ui.selectable_value(&mut self.explosive, value, item.name.as_str());
                }
                ui.separator();
                ui.label("Grenades");
                for item in &mod_.grenades {
                    let value = Some(DebugExplosive::Grenade(item.index()));
                    ui.selectable_value(&mut self.explosive, value, item.name.as_str());
                }
            });

        if let Some(explosive) = self.explosive
            && (Some(explosive) != before || mode_changed)
        {
            commands.trigger(SetLeftClick(LeftClickMode::Explosion(explosive)));
        }
    }
}

fn plus_z(ui: &mut egui::Ui, value: &mut Meters, label: &str) {
    ui.add(
        egui::DragValue::new(&mut value.0)
            .range(0.0..=5.0)
            .speed(0.1),
    );
    ui.label(label);
}

fn name_of<T>(value: &Option<T>, name: impl Fn(&T) -> &str) -> String {
    value.as_ref().map(name).unwrap_or_default().to_string()
}
