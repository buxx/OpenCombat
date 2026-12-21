use crate::states::{GameConfig, GuiFiles};
use bevy::prelude::*;
use bevy_spritesheet_animation::prelude::*;
use oc_root::files::File;
use oc_utils::let_some;

use crate::{
    ingame::GameConfigReceived,
    sprites::{
        altered::AlteredSprites, crater::CraterSprites, soldier::SoldierAnimations,
        vehicle::VehicleSprites, weapon::WeaponAnimations,
    },
};

pub mod altered;
pub mod crater;
pub mod decor;
pub mod order;
pub mod outline;
pub mod soldier;
pub mod vehicle;
pub mod weapon;

#[derive(Debug, Default)]
pub struct Animations;

impl Plugin for Animations {
    fn build(&self, app: &mut App) {
        app.init_resource::<oc_utils::bevy::EntityMapping<weapon::MuzzleFlashOf>>()
            .add_observer(on_game_config_received)
            .add_observer(weapon::on_fire)
            .add_observer(weapon::on_vehicle_fire)
            .add_systems(
                Update,
                (
                    outline::sync_individual_outlines,
                    weapon::sync_individual_weapons,
                    weapon::hide_muzzle_flashes,
                ),
            );
    }
}

#[allow(clippy::too_many_arguments)]
fn on_game_config_received(
    _: On<GameConfigReceived>,
    mut commands: Commands,
    assets: Res<AssetServer>,
    files: Res<GuiFiles>,
    g: Res<GameConfig>,
    mut animations: ResMut<Assets<Animation>>,
    mut atlas_layouts: ResMut<Assets<TextureAtlasLayout>>,
    mut images: ResMut<Assets<Image>>,
) {
    let_some!(files = &files.0, return);
    let_some!(g = &g.0, return);

    // FIXME: find solution to initialize that before (dowloading)
    // Sprites are needed as soon as individuals are received, before the download step
    if let Err(e) = crate::downloading::ensure_file(files, File::ModArchive) {
        tracing::error!("Unable to get {}: {e}", File::ModArchive);
        return;
    }
    let sprites = files.sprites();
    let outline = files.fs(File::IndividualOutline);
    if !outline.exists() {
        tracing::error!(
            "Soldiers outline file {} not found (generate it with oc_mod_outline)",
            outline.display()
        );
    }
    let soldier = SoldierAnimations::init(
        &sprites,
        &files.asset(File::IndividualOutline),
        &assets,
        &mut animations,
        &mut atlas_layouts,
    );
    let weapons = WeaponAnimations::init(&sprites, &soldier.sprite(), &assets);
    let altereds = AlteredSprites::init(&sprites, &assets, &mut atlas_layouts);
    let craters = CraterSprites::init(&sprites, &assets, &mut atlas_layouts);

    let vehicle_rows = g.mod_.vehicles.iter().map(|v| v.row as u32 + 1).max();
    let vehicles_png = files.mod_dir().join("sprites").join(vehicle::VEHICLES_PNG);
    let vehicles = match VehicleSprites::init(
        &sprites,
        &vehicles_png,
        vehicle_rows.unwrap_or(1),
        &assets,
        &mut images,
        &mut atlas_layouts,
    ) {
        Ok(vehicles) => vehicles,
        Err(e) => {
            tracing::error!("Unable to init vehicle sprites: {e}");
            return;
        }
    };

    commands.insert_resource(vehicles);
    commands.insert_resource(craters);
    commands.insert_resource(altereds);
    commands.insert_resource(soldier);
    commands.insert_resource(weapons);
}

pub trait IntoAnimation<A> {
    fn animation(&self, animations: &A) -> Handle<Animation>;
}

pub trait SpriteRect {
    fn rect(&self) -> Rect;
}

pub trait IntoSprite<T> {
    fn sprite(&self) -> T;
}

pub trait IntoIndividualSprite<T> {
    fn individual_sprite(&self) -> T;
}
