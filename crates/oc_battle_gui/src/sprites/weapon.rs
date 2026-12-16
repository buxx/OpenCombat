use bevy::prelude::*;
use oc_mod::weapons::WeaponType;
use oc_projectile::Projectile;
use oc_root::files::AssetDir;
use oc_utils::bevy::EntityMapping;
use oc_utils::{let_ok, let_some, true_};

use crate::{
    entity::individual::IndividualIndex,
    fx::VehicleFireLightEvent,
    ingame::{individual::Weapons, input::projectile::InsertProjectileEvent},
    states::GameConfig,
    world::World,
};

const FLASH_DURATION: f32 = 0.08;
const VEHICLE_FLASH_DURATION: f32 = 0.12;
// TODO: if new weapon with barrel at other pixel, must use matching coordinates
/// Muzzle flash position relative to the individual: approximately the end of the barrel whatever the pose
pub const FLASH_X: f32 = 1.5;
pub const FLASH_Y: f32 = 16.;

#[derive(Debug, Resource)]
pub struct WeaponAnimations {
    rifle: Sprite,
    machine_gun: Sprite,
    rocket_launcher: Sprite,
    spigot_mortar: Sprite,
    recoilless_launcher: Sprite,
    mortar: Sprite,
    flash: Sprite,
}

impl WeaponAnimations {
    pub fn init(sprites: &AssetDir, soldier: &Sprite, assets: &AssetServer) -> Self {
        let load = |name: &str| Sprite {
            image: assets.load(sprites.join(name)),
            texture_atlas: soldier.texture_atlas.clone(),
            ..default()
        };

        Self {
            rifle: load("weapon_rifle.png"),
            machine_gun: load("weapon_machinegun.png"),
            rocket_launcher: load("weapon_rocket_launcher.png"),
            spigot_mortar: load("weapon_spigot_mortar.png"),
            recoilless_launcher: load("weapon_recoilless_launcher.png"),
            mortar: load("weapon_mortar.png"),
            flash: Sprite::from_image(assets.load(sprites.join("muzzle_flash.png"))),
        }
    }

    pub fn sprite(&self, type_: WeaponType) -> Sprite {
        match type_ {
            WeaponType::Rifle => self.rifle.clone(),
            WeaponType::MachineGun => self.machine_gun.clone(),
            WeaponType::RocketLauncher => self.rocket_launcher.clone(),
            WeaponType::SpigotMortar => self.spigot_mortar.clone(),
            WeaponType::RecoillessLauncher => self.recoilless_launcher.clone(),
            WeaponType::Mortar => self.mortar.clone(),
        }
    }

    pub fn flash_sprite(&self) -> Sprite {
        self.flash.clone()
    }
}

#[derive(Debug, Component)]
pub struct IndividualWeapon;

/// Muzzle flash sprite, hidden once its timer is finished
#[derive(Debug, Component)]
pub struct MuzzleFlash(pub Timer);

impl MuzzleFlash {
    fn new(duration: f32) -> Self {
        let mut timer = Timer::from_seconds(duration, TimerMode::Once);
        timer.tick(timer.duration());
        Self(timer)
    }

    pub fn vehicle() -> Self {
        Self::new(VEHICLE_FLASH_DURATION)
    }
}

/// Muzzle flash of the vehicle (child of its turret)
#[derive(Debug, Component)]
pub struct VehicleMuzzleFlash(pub oc_vehicle::VehicleIndex);

/// Key of the muzzle flash entity of an individual (see `EntityMapping<MuzzleFlashOf>`)
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct MuzzleFlashOf(pub oc_individual::IndividualIndex);

impl Default for MuzzleFlash {
    fn default() -> Self {
        Self::new(FLASH_DURATION)
    }
}

pub fn sync_individual_weapons(
    g: Res<GameConfig>,
    world: Res<World>,
    animations: Option<Res<WeaponAnimations>>,
    individuals: Query<(&Sprite, &Weapons, &IndividualIndex), Without<IndividualWeapon>>,
    mut overlays: Query<(&ChildOf, &mut Sprite, &mut Visibility), With<IndividualWeapon>>,
) {
    let_some!(g = &g.0, return);
    let_some!(animations = animations, return);

    for (parent, mut overlay, mut visibility) in &mut overlays {
        let weapons = individuals.get(parent.parent());
        let_ok!(weapons = weapons, continue);
        let (sprite, weapons, i) = weapons;

        let type_ =
            displayed_weapon(&world, i.0, weapons).map(|weapon| g.mod_.weapon(weapon.i).type_());

        let visibility_ = match type_ {
            Some(_) => Visibility::Inherited,
            None => Visibility::Hidden,
        };
        if *visibility != visibility_ {
            *visibility = visibility_;
        }

        if let Some(type_) = type_ {
            let image = animations.sprite(type_).image;
            if overlay.image != image {
                overlay.image = image;
            }
        }

        let index = sprite.texture_atlas.as_ref().map(|atlas| atlas.index);
        if let (Some(index), Some(atlas)) = (index, overlay.texture_atlas.as_mut())
            && atlas.index != index
        {
            atlas.index = index;
        }
    }
}

/// Weapon in the individual hands: the mortar when serving it, the anti-tank one when firing on an
/// individual embarked in a vehicle (as the server does, see `oc_world_server` individual
/// `weapon`), else the primary one.
fn displayed_weapon<'a>(
    world: &World,
    i: oc_individual::IndividualIndex,
    weapons: &'a oc_individual::Weapons,
) -> Option<&'a oc_individual::Weapon> {
    let on_vehicle = world
        .individual(i)
        .and_then(|individual| individual.behavior.target())
        .and_then(|target| world.individual(target))
        .is_some_and(|target| target.is_embarked());

    let on_mortar = world.individual(i).is_some_and(|individual| {
        matches!(
            individual.behavior,
            oc_individual::behavior::Behavior::Mortar(_)
        )
    });
    if on_mortar && let Some(support) = &weapons.support {
        return Some(support);
    }

    match (on_vehicle, &weapons.anti_tank) {
        (true, Some(anti_tank)) => Some(anti_tank),
        _ => weapons
            .primary
            .as_ref()
            .or(weapons.anti_tank.as_ref())
            .or(weapons.support.as_ref()),
    }
}

pub fn on_fire(
    projectile: On<InsertProjectileEvent>,
    world: Res<World>,
    mapping: Res<EntityMapping<MuzzleFlashOf>>,
    mut flashes: Query<(&mut MuzzleFlash, &mut Visibility)>,
) {
    let_some!(shooter = projectile.1.shooter(), return);
    // Embarked shooter: its (hidden, not oriented) sprite must not flash, the vehicle one does (see
    // `on_vehicle_fire`)
    true_!(
        !world
            .individual(shooter)
            .is_some_and(|individual| individual.is_embarked()),
        return
    );
    let_some!(entity = mapping.get(&MuzzleFlashOf(shooter)), return);
    let_ok!((mut flash, mut visibility) = flashes.get_mut(*entity), return);

    flash.0.reset();
    *visibility = Visibility::Visible;
}

pub fn on_vehicle_fire(
    projectile: On<InsertProjectileEvent>,
    world: Res<World>,
    mut commands: Commands,
    mut flashes: Query<(
        &VehicleMuzzleFlash,
        &mut MuzzleFlash,
        &mut Visibility,
        &GlobalTransform,
    )>,
) {
    true_!(matches!(projectile.1, Projectile::Shell(_)), return);
    let_some!(shooter = projectile.1.shooter(), return);
    let_some!(individual = world.individual(shooter), return);
    let_some!((vehicle, _) = individual.embarked, return);

    for (of, mut flash, mut visibility, transform) in &mut flashes {
        if of.0 == vehicle {
            flash.0.reset();
            // Visible (not Inherited): flash is seen even if the (enemy) vehicle is not visible
            *visibility = Visibility::Visible;
            commands.trigger(VehicleFireLightEvent(transform.translation().truncate()));
        }
    }
}

pub fn hide_muzzle_flashes(
    time: Res<Time>,
    mut flashes: Query<(&mut MuzzleFlash, &mut Visibility)>,
) {
    for (mut flash, mut visibility) in &mut flashes {
        if flash.0.is_finished() {
            continue;
        }
        if flash.0.tick(time.delta()).is_finished() {
            *visibility = Visibility::Hidden;
        }
    }
}
