// derive_more::Constructor triggers a false positive
#![allow(clippy::redundant_field_names)]

use oc_utils::index::AtIndex;
use std::{collections::HashSet, path::Path};

use anyhow::Context;
use derive_more::Constructor;
use oc_root::{
    alter::Alter,
    files::{self, Roots},
    physics::Meters,
};
use thiserror::Error;

use crate::{
    ammunition::{Ammunition, AmmunitionIndex, IndexedAmmunition},
    grenade::{GrenadeIndex, IndexedGrenade},
    illustration::{IllustrationIndex, IllustrationKind, IndexedIllustration},
    indexed::{index_all, read_ron},
    magazine::{IndexedMagazine, MagazineIndex},
    nature::{Nature, NatureIndex},
    shell::{IndexedShell, ShellIndex},
    sound::{IndexedSound, SoundIndex},
    vehicle::{IndexedVehicle, VehicleIndex},
    weapons::{IndexedWeapon, WeaponIndex},
};

pub mod ammunition;
pub mod armament;
pub mod explosion;
pub mod grenade;
pub mod illustration;
pub mod indexed;
pub mod magazine;
pub mod nature;
pub mod outline;
pub mod ricochet;
pub mod shell;
pub mod sound;
pub mod squad;
pub mod support;
pub mod vehicle;
pub mod weapons;

pub const MOD_RON: &str = "mod.ron";

pub const DEFAULT_HUMAN_DEFAULT_STAND_UP_FIRE_METERS: Meters = Meters(1.5);

#[oc_derive::archivable(serde)]
#[derive(Debug, Clone, PartialEq, Constructor)]
#[allow(clippy::too_many_arguments)]
pub struct Mod {
    pub name: String,
    pub version: u32,
    pub a_name: String,
    pub b_name: String,
    pub a_color: [u8; 3],
    pub b_color: [u8; 3],
    #[serde(skip, default)]
    pub natures: Vec<nature::IndexedNature>,
    /// Matching NatureIndex of `Alter`
    #[serde(skip, default)]
    pub alter_natures: [nature::NatureIndex; Alter::COUNT],
    #[serde(skip, default)]
    pub sounds: Vec<sound::IndexedSound>,
    #[serde(default, rename = "sound_groups")]
    pub sound_groups_names: sound::SoundGroupsNames,
    #[serde(skip, default)]
    pub sound_groups: sound::SoundGroups,
    #[serde(skip, default)]
    pub ammunitions: Vec<ammunition::IndexedAmmunition>,
    #[serde(skip, default)]
    pub magazines: Vec<magazine::IndexedMagazine>,
    #[serde(skip, default)]
    pub weapons: Vec<weapons::IndexedWeapon>,
    #[serde(skip, default)]
    pub illustrations: illustration::IndexedIllustrations,
    #[serde(skip, default)]
    pub shells: Vec<shell::IndexedShell>,
    #[serde(skip, default)]
    pub grenades: Vec<grenade::IndexedGrenade>,
    #[serde(skip, default)]
    pub supports: Vec<support::Support>,
    #[serde(skip, default)]
    pub vehicles: Vec<vehicle::IndexedVehicle>,
    #[serde(skip, default)]
    pub squads: Vec<squad::SquadPreset>,
    // Below game specs
    #[serde(default = "default_human_default_stand_up_fire_meters")]
    pub human_default_stand_up_fire_meters: Meters,
}

impl Mod {
    pub fn load(path: &Path, cache_: Option<&Roots>) -> Result<Self, Error> {
        let mut mod_ = load_mod(path)?;

        mod_.natures = nature::load(path)?;
        mod_.alter_natures = nature::alter_natures(&mod_.natures)?;
        mod_.sounds = sound::load(path)?;
        mod_.sound_groups = mod_.resolve_sound_groups()?;
        // Shells before ammunitions: warheads reference them
        mod_.shells = shell::load(path, &mod_)?;
        mod_.ammunitions = ammunition::load(path, &mod_)?;
        mod_.magazines = magazine::load(path)?;
        mod_.weapons = weapons::load(path, &mod_)?;
        mod_.illustrations = illustration::load(path)?;
        mod_.grenades = grenade::load(path, &mod_)?;
        mod_.supports = support::load(path)?
            .into_iter()
            .map(|raw| mod_.resolve_support(raw))
            .collect::<Result<_, _>>()?;
        mod_.vehicles = index_all(
            vehicle::load(path)?
                .into_iter()
                .map(|raw| mod_.resolve_vehicle(raw))
                .collect::<Result<Vec<_>, _>>()?,
        );
        mod_.squads = squad::load(path)?;
        for preset in &mod_.squads {
            mod_.check_squad_preset(preset)?;
        }

        // TODO: centralize caching at server startup
        if let Some(cache_) = cache_ {
            cache(&mod_, path, cache_)?;
        }

        Ok(mod_)
    }

    pub fn name(&self) -> &str {
        &self.name
    }

    pub fn version(&self) -> u32 {
        self.version
    }

    pub fn set_version(&mut self, version: u32) {
        self.version = version;
    }

    pub fn a_name(&self) -> &str {
        &self.a_name
    }

    pub fn b_name(&self) -> &str {
        &self.b_name
    }

    pub fn canonical(&self) -> String {
        format!("{}_{}", self.name, self.version)
    }

    pub fn archive(&self) -> String {
        format!("{}.tar.gz", self.canonical())
    }

    pub fn ammunitions_from_model_names(&self, models: &Vec<String>) -> Vec<&IndexedAmmunition> {
        let mut ammunitions: HashSet<&IndexedAmmunition> = HashSet::default();

        for model in models {
            for ammunition_ in self
                .ammunitions
                .iter()
                .filter(|a| a.model() == model)
                .collect::<Vec<_>>()
            {
                ammunitions.insert(ammunition_);
            }
        }

        ammunitions.into_iter().collect()
    }

    // fn amunitions_from_names(
    //     &self,
    //     amunitions: Vec<String>,
    // ) -> Result<Vec<&IndexedAmmunition>, Error> {
    //     amunitions
    //         .iter()
    //         .map(|amunition| {
    //             self.ammunitions
    //                 .iter()
    //                 .find(|a| a.name() == amunition)
    //                 .ok_or(Error::UnknownAmunitionName(amunition.clone()))
    //         })
    //         .collect::<Result<Vec<&IndexedAmmunition>, Error>>()
    // }

    pub fn ammunition_from_name(&self, name: &str) -> Result<&IndexedAmmunition, Error> {
        self.ammunitions
            .iter()
            .find(|a| a.name() == name)
            .ok_or(Error::UnknownAmmunitionName(name.to_string()))
    }

    pub fn shell_from_name(&self, name: &str) -> Result<&IndexedShell, Error> {
        self.shells
            .iter()
            .find(|s| s.name == name)
            .ok_or(Error::UnknownShellName(name.to_string()))
    }

    pub fn grenade_from_name(&self, name: &str) -> Result<&IndexedGrenade, Error> {
        self.grenades
            .iter()
            .find(|g| g.name == name)
            .ok_or(Error::UnknownGrenadeName(name.to_string()))
    }

    pub fn grenade(&self, index: GrenadeIndex) -> &IndexedGrenade {
        self.grenades.at(index)
    }

    pub fn vehicle_from_name(&self, name: &str) -> Result<&IndexedVehicle, Error> {
        self.vehicles
            .iter()
            .find(|v| v.name == name)
            .ok_or(Error::UnknownVehicleName(name.to_string()))
    }

    pub fn vehicle(&self, index: VehicleIndex) -> &IndexedVehicle {
        self.vehicles.at(index)
    }

    pub fn shell(&self, index: ShellIndex) -> &IndexedShell {
        self.shells.at(index)
    }

    fn resolve_support(&self, raw: support::SupportRaw) -> Result<support::Support, Error> {
        Ok(support::Support {
            shell: self.shell_from_name(&raw.shell)?.index(),
            name: raw.name,
            series: raw.series,
            shells_by_serie: raw.shells_by_serie,
            radius: raw.radius,
            prepare: raw.prepare,
            serie_interval: raw.serie_interval,
            shell_interval: raw.shell_interval,
            between_wait: raw.between_wait,
        })
    }

    fn resolve_vehicle(&self, raw: vehicle::VehicleRaw) -> Result<vehicle::Vehicle, Error> {
        let cannons = raw
            .weapons
            .iter()
            .filter(|w| matches!(w.kind, vehicle::VehicleWeaponKind::Cannon(_)))
            .count();
        if cannons > 1 {
            return Err(Error::SeveralCannons(raw.name));
        }

        let weapons = raw
            .weapons
            .into_iter()
            .map(|weapon| self.resolve_vehicle_weapon(&raw.name, weapon))
            .collect::<Result<_, Error>>()?;

        Ok(vehicle::Vehicle {
            name: raw.name,
            row: raw.row,
            crew: raw.crew,
            size: raw.size,
            height: raw.height,
            speed: raw.speed,
            chassis_rotation_speed: raw.chassis_rotation_speed,
            turret_rotation_speed: raw.turret_rotation_speed,
            structure: raw.structure,
            ricochet: raw.ricochet,
            weapons,
        })
    }

    fn resolve_vehicle_weapon(
        &self,
        vehicle: &str,
        raw: vehicle::VehicleWeaponRaw,
    ) -> Result<vehicle::VehicleWeapon, Error> {
        let kind = match raw.kind {
            vehicle::VehicleWeaponKind::Cannon(cannon) => {
                vehicle::VehicleWeaponKind::Cannon(vehicle::Cannon {
                    reload_duration: cannon.reload_duration,
                    aim_duration: cannon.aim_duration,
                    inaccuracy: cannon.inaccuracy,
                    compatible_shell: cannon
                        .compatible_shell
                        .iter()
                        .map(|name| Ok(self.shell_from_name(name)?.index()))
                        .collect::<Result<_, Error>>()?,
                    fire_sounds: self.find_sound_indexes(&cannon.fire_sounds)?,
                })
            }
            vehicle::VehicleWeaponKind::Gun { weapon, rounds } => {
                let weapon_ = self.weapon_from_name(&weapon)?;
                // Vehicle guns are filled from magazines and fire ammunitions
                if weapon_.magazines().is_empty() || weapon_.ammunitions().is_empty() {
                    return Err(Error::GunWithoutMagazine(vehicle.to_string(), weapon));
                }
                vehicle::VehicleWeaponKind::Gun {
                    weapon: weapon_.index(),
                    rounds,
                }
            }
        };

        Ok(vehicle::VehicleWeapon {
            operator: raw.operator,
            kind,
        })
    }

    pub fn squad_preset(&self, label: &str) -> Result<&squad::SquadPreset, Error> {
        self.squads
            .iter()
            .find(|s| s.label == label)
            .ok_or(Error::UnknownSquadPreset(label.to_string()))
    }

    /// Check squad preset weapons consistency: `support` weapon must be a mortar
    pub fn check_squad_preset(&self, preset: &squad::SquadPreset) -> Result<(), Error> {
        for individual in &preset.individuals {
            if let Some(name) = &individual.weapons.support
                && !self.weapon_from_name(name)?.is_mortar()
            {
                return Err(Error::SupportNotMortar(name.clone()));
            }
        }
        Ok(())
    }

    pub fn support(&self, name: &str) -> Option<&support::Support> {
        self.supports.iter().find(|s| s.name == name)
    }

    pub fn weapon_from_name(&self, name: &str) -> Result<&IndexedWeapon, Error> {
        self.weapons
            .iter()
            .find(|w| w.name() == name)
            .ok_or(Error::UnknownWeaponName(name.to_string()))
    }

    fn magazines_from_names(&self, magazines: Vec<String>) -> Result<Vec<&IndexedMagazine>, Error> {
        magazines
            .iter()
            .map(|magazine| {
                self.magazines
                    .iter()
                    .find(|a| a.name() == magazine)
                    .ok_or(Error::UnknownMagazineName(magazine.clone()))
            })
            .collect::<Result<Vec<&IndexedMagazine>, Error>>()
    }

    pub fn magazine_from_name(&self, name: &str) -> Result<&IndexedMagazine, Error> {
        self.magazines
            .iter()
            .find(|m| m.name() == name)
            .ok_or(Error::UnknownMagazineName(name.to_string()))
    }

    pub fn ammunition(&self, index: AmmunitionIndex) -> &Ammunition {
        self.ammunitions.at(index)
    }

    pub fn weapon(&self, index: WeaponIndex) -> &IndexedWeapon {
        self.weapons.at(index)
    }

    pub fn magazine(&self, index: MagazineIndex) -> &IndexedMagazine {
        self.magazines.at(index)
    }

    fn find_sounds(&self, sounds: &[String]) -> Result<Vec<&IndexedSound>, Error> {
        sounds
            .iter()
            .map(|name| {
                self.sounds
                    .iter()
                    .find(|s| &s.name == name)
                    .ok_or(Error::UnknownSoundName(name.clone()))
            })
            .collect()
    }

    fn find_sound_indexes(&self, names: &[String]) -> Result<Vec<SoundIndex>, Error> {
        Ok(self.find_sounds(names)?.iter().map(|s| s.index()).collect())
    }

    pub fn find_sound(&self, name: &str) -> Result<SoundIndex, Error> {
        self.sounds
            .iter()
            .find(|s| s.name == name)
            .map(|s| s.index())
            .ok_or(Error::UnknownSoundName(name.to_string()))
    }

    fn resolve_sound_groups(&self) -> Result<sound::SoundGroups, Error> {
        let names = &self.sound_groups_names;
        let many = |names: &Vec<String>| -> Result<Vec<SoundIndex>, Error> {
            Ok(self
                .find_sounds(names)?
                .into_iter()
                .map(|s| s.index())
                .collect())
        };
        let one = |name: &Option<String>| -> Result<Option<SoundIndex>, Error> {
            name.as_deref()
                .map(|name| self.find_sound(name))
                .transpose()
        };

        Ok(sound::SoundGroups {
            die: many(&names.die)?,
            main_click: one(&names.main_click)?,
            secondary_click: one(&names.secondary_click)?,
            deployment_start: one(&names.deployment_start)?,
            fight_start: one(&names.fight_start)?,
            bullet_impact_ground: many(&names.bullet_impact_ground)?,
            bullet_wall_impact: many(&names.bullet_wall_impact)?,
            bullet_metal_impact: many(&names.bullet_metal_impact)?,
            unpin_grenade: many(&names.unpin_grenade)?,
            incoming: many(&names.incoming)?,
            ambient: many(&names.ambient)?,
            melee_hit: many(&names.melee_hit)?,
            melee_shout: many(&names.melee_shout)?,
        })
    }

    /// Pick randomly a bullet impact sound according to impacted nature
    pub fn pick_impact_sound(&self, kind: nature::ImpactKind) -> Option<SoundIndex> {
        let groups = &self.sound_groups;
        match kind {
            nature::ImpactKind::Ground => sound::pick(&groups.bullet_impact_ground),
            nature::ImpactKind::Wall => sound::pick(&groups.bullet_wall_impact),
            nature::ImpactKind::Metal => sound::pick(&groups.bullet_metal_impact),
        }
    }

    pub fn pick_unpin_grenade_sound(&self) -> Option<SoundIndex> {
        sound::pick(&self.sound_groups.unpin_grenade)
    }

    /// Sound played before an indirect fire (mortar) bomb lands
    pub fn pick_incoming_sound(&self) -> Option<SoundIndex> {
        sound::pick(&self.sound_groups.incoming)
    }

    pub fn pick_die_sound(&self) -> Option<SoundIndex> {
        sound::pick(&self.sound_groups.die)
    }

    pub fn pick_melee_hit_sound(&self) -> Option<SoundIndex> {
        sound::pick(&self.sound_groups.melee_hit)
    }

    pub fn pick_melee_shout_sound(&self) -> Option<SoundIndex> {
        sound::pick(&self.sound_groups.melee_shout)
    }

    pub fn pick_ambient_sound(&self) -> Option<SoundIndex> {
        sound::pick(&self.sound_groups.ambient)
    }

    pub fn illustration_from_name(
        &self,
        kind: IllustrationKind,
        name: &str,
    ) -> Result<&IndexedIllustration, Error> {
        match kind {
            IllustrationKind::IngameSquad => self
                .illustrations
                .ingame_squads
                .iter()
                .find(|i| i.name == name)
                .ok_or(Error::UnknownIllustrationName(name.to_string())),
            IllustrationKind::IngameIndividual => self
                .illustrations
                .ingame_individuals
                .iter()
                .find(|i| i.name == name)
                .ok_or(Error::UnknownIllustrationName(name.to_string())),
        }
    }

    pub fn illustration(
        &self,
        kind: IllustrationKind,
        index: IllustrationIndex,
    ) -> &IndexedIllustration {
        match kind {
            IllustrationKind::IngameSquad => self.illustrations.ingame_squads.at(index),
            IllustrationKind::IngameIndividual => self.illustrations.ingame_individuals.at(index),
        }
    }

    pub fn sound(&self, sound: sound::SoundIndex) -> &IndexedSound {
        self.sounds.at(sound)
    }

    pub fn nature(&self, index: NatureIndex) -> &Nature {
        self.natures.at(index)
    }

    pub fn alter_nature(&self, alter: Alter) -> NatureIndex {
        self.alter_natures[alter.index()]
    }

    pub fn nature_index(&self, name: &str) -> Option<NatureIndex> {
        self.natures
            .iter()
            .find(|nature| nature.name == name)
            .map(|nature| nature.index())
    }
}

fn load_mod(path: &Path) -> Result<Mod, ModError> {
    read_ron(path, MOD_RON)
}

// TODO: centralize caching at server startup
fn cache(mod_: &Mod, path: &Path, roots: &Roots) -> Result<(), CacheError> {
    let files = files::Files::derived_only(roots.clone(), &mod_.canonical(), "");
    let cache = files.fs(files::File::ModArchive);
    if let Some(parent) = cache.parent() {
        std::fs::create_dir_all(parent).context(format!("Create dir {}", parent.display()))?;
    }
    if !std::fs::exists(&cache).context(format!("Test if {} exists", cache.display()))? {
        tracing::info!("Caching {} to {}", &mod_.name, cache.display());

        // Archive content at its root: clients extract it under their own mod directory
        oc_utils::archive::tar_gz_dir(path, &cache).context(format!(
            "Create archive {} from '{}' ({})",
            cache.display(),
            path.display(),
            mod_.name
        ))?;
    }

    Ok(())
}

pub trait PickSound<S> {
    fn pick_sound(&self, specs: S) -> Option<sound::SoundIndex>;
}

#[derive(Debug, Error)]
pub enum Error {
    #[error("Caching: {0}")]
    Cache(#[from] CacheError),
    #[error("mod.ron: {0}")]
    Mod(#[from] ModError),
    #[error("Amunitions: {0}")]
    Amunitions(#[from] ammunition::Error),
    #[error("Unknown amunitions name: {0}")]
    Magazine(#[from] magazine::Error),
    #[error("Unknown amunitions name: {0}")]
    UnknownAmunitionName(String),
    #[error("Unknown ammunition name: {0}")]
    UnknownAmmunitionName(String),
    #[error("Unknown weapon name: {0}")]
    UnknownWeaponName(String),
    #[error("Unknown magazine name: {0}")]
    UnknownMagazineName(String),
    #[error("Unknown sound name: {0}")]
    UnknownSoundName(String),
    #[error("Unknown shell name: {0}")]
    UnknownShellName(String),
    #[error("Unknown grenade name: {0}")]
    UnknownGrenadeName(String),
    #[error("Grenades: {0}")]
    Grenades(#[from] grenade::Error),
    #[error("Shells: {0}")]
    Shells(#[from] shell::Error),
    #[error("Support: {0}")]
    Support(#[from] support::Error),
    #[error("Squads: {0}")]
    Squads(#[from] squad::Error),
    #[error("Unknown squad preset: {0}")]
    UnknownSquadPreset(String),
    #[error("Squad support weapon {0} is not a mortar")]
    SupportNotMortar(String),
    #[error("Vehicle {0} has several cannons (at most one allowed)")]
    SeveralCannons(String),
    #[error("Vehicle {0} gun {1} has no magazine or ammunition")]
    GunWithoutMagazine(String, String),
    #[error("Unknown vehicle name: {0}")]
    UnknownVehicleName(String),
    #[error("Vehicles: {0}")]
    Vehicles(#[from] vehicle::Error),
    #[error("Unknown illustration name: {0}")]
    UnknownIllustrationName(String),
    #[error("Illustrations: {0}")]
    Illustrations(#[from] illustration::Error),
    #[error("Weapons: {0}")]
    Natures(#[from] nature::Error),
    #[error("Natures: {0}")]
    Weapons(#[from] weapons::Error),
    #[error("Sounds: {0}")]
    Sounds(#[from] sound::Error),
}

#[derive(Debug, Error)]
pub enum ModError {
    #[error(transparent)]
    File(#[from] oc_root::format::FileError),
}

#[derive(Debug, Error)]
pub enum CacheError {
    #[error("{0}")]
    Any(#[from] anyhow::Error),
}

fn default_human_default_stand_up_fire_meters() -> Meters {
    DEFAULT_HUMAN_DEFAULT_STAND_UP_FIRE_METERS
}

#[cfg(test)]
mod tests {
    use super::*;
    use oc_root::{WorldConfig, physics::Seconds};
    use std::path::PathBuf;

    #[test]
    fn std1_sound_groups() {
        let path = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../mods/std1");
        let mod_ = Mod::load(&path, None).unwrap();
        let groups = &mod_.sound_groups;

        assert_eq!(groups.die.len(), 13);
        assert_eq!(groups.unpin_grenade.len(), 2);
        assert_eq!(groups.incoming.len(), 4);
        assert!(mod_.pick_incoming_sound().is_some());
        assert_eq!(groups.ambient.len(), 3);
        assert!(mod_.pick_ambient_sound().is_some());
        assert!(mod_.pick_unpin_grenade_sound().is_some());
        assert!(groups.main_click.is_some());
        assert!(groups.secondary_click.is_some());
        assert!(groups.deployment_start.is_some());
        assert!(groups.fight_start.is_some());
        for kind in [
            nature::ImpactKind::Ground,
            nature::ImpactKind::Wall,
            nature::ImpactKind::Metal,
        ] {
            assert!(mod_.pick_impact_sound(kind).is_some());
        }
        assert!(mod_.weapons.iter().all(|w| w.reload_sound().is_some()));
        assert!(mod_.vehicles.iter().all(|v| {
            v.cannon()
                .is_some_and(|(_, c)| c.pick_fire_sound().is_some())
        }));
    }

    #[test]
    fn user_defined_supports() {
        for name in ["std1", "tests1"] {
            let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
                .join("../../mods")
                .join(name);
            let mod_ = Mod::load(&path, None).unwrap();

            assert!(mod_.support("Naval bombard").is_some());
            assert!(mod_.support("Artillery").is_some());
            assert!(mod_.support("Unknown").is_none());
        }
    }

    #[test]
    fn vehicles() {
        let path = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../mods/tests1");
        let mod_ = Mod::load(&path, None).unwrap();

        let tank = mod_.vehicle_from_name("Tank1").unwrap();
        assert_eq!(tank.row, 0);
        assert_eq!(tank.size, (Meters(2.7), Meters(6.5)));
        assert_eq!(tank.height, Meters(2.5));
        assert_eq!(mod_.vehicle(tank.index()), tank);
        assert!(tank.crew.contains(&vehicle::CrewRole::Commander));
        let shells: Vec<ShellIndex> = [
            "5/38 shell",
            "Kill & Stun only (no shrapnel & 0.1 destruction force)",
        ]
        .into_iter()
        .map(|n| mod_.shell_from_name(n).unwrap().index())
        .collect();
        assert_eq!(tank.cannon().unwrap().1.compatible_shell, shells);
        assert!(mod_.vehicle_from_name("Unknown").is_err());
    }

    fn tests1() -> Mod {
        let path = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../mods/tests1");
        Mod::load(&path, None).unwrap()
    }

    #[test]
    fn vehicle_weapons() {
        let mod_ = tests1();

        let tank = mod_.vehicle_from_name("Tank1").unwrap();
        let (i, cannon) = tank.cannon().unwrap();
        assert_eq!(i, vehicle::VehicleWeaponIndex(0));
        assert_eq!(cannon.reload_duration, Seconds(6.0));
        assert_eq!(tank.gun_of(vehicle::CrewRole::Gunner), None);

        let mg_tank = mod_.vehicle_from_name("MgTank1").unwrap();
        let mg = mod_.weapon_from_name("VehicleMg").unwrap().index();
        assert_eq!(
            mg_tank.gun_of(vehicle::CrewRole::Gunner),
            Some((vehicle::VehicleWeaponIndex(1), mg))
        );
        assert_eq!(
            mg_tank.gun_of(vehicle::CrewRole::Operator),
            Some((vehicle::VehicleWeaponIndex(2), mg))
        );
        assert_eq!(
            mg_tank.gun_of(vehicle::CrewRole::Commander),
            Some((vehicle::VehicleWeaponIndex(3), mg))
        );
    }

    fn raw_vehicle(weapons: Vec<vehicle::VehicleWeaponRaw>) -> vehicle::VehicleRaw {
        vehicle::VehicleRaw {
            name: "Raw".to_string(),
            row: 0,
            crew: vec![],
            size: (Meters(2.), Meters(4.)),
            height: Meters(2.),
            speed: oc_root::physics::MetersSeconds(1.),
            chassis_rotation_speed: oc_root::physics::DegreesPerSeconds(1.),
            turret_rotation_speed: oc_root::physics::DegreesPerSeconds(1.),
            structure: vehicle::VehicleStructure {
                front: 1.,
                left: 0.85,
                right: 0.85,
                rear: 0.8,
            },
            ricochet: ricochet::Ricochet::armor(),
            weapons,
        }
    }

    fn raw_cannon() -> vehicle::VehicleWeaponRaw {
        vehicle::VehicleWeapon {
            operator: vehicle::CrewRole::Gunner,
            kind: vehicle::VehicleWeaponKind::Cannon(vehicle::Cannon {
                reload_duration: Seconds(1.),
                aim_duration: Seconds(1.),
                inaccuracy: oc_root::inaccuracy::Inaccuracy::ZERO,
                compatible_shell: vec!["5/38 shell".to_string()],
                fire_sounds: vec![],
            }),
        }
    }

    #[test]
    fn vehicle_several_cannons_is_error() {
        let mod_ = tests1();
        let raw = raw_vehicle(vec![raw_cannon(), raw_cannon()]);
        assert!(matches!(
            mod_.resolve_vehicle(raw),
            Err(Error::SeveralCannons(name)) if name == "Raw"
        ));
    }

    #[test]
    fn vehicle_unknown_gun_is_error() {
        let mod_ = tests1();
        let gun = vehicle::VehicleWeapon {
            operator: vehicle::CrewRole::Commander,
            kind: vehicle::VehicleWeaponKind::Gun {
                weapon: "Unknown".to_string(),
                rounds: 1,
            },
        };
        let raw = raw_vehicle(vec![raw_cannon(), gun]);
        assert!(matches!(
            mod_.resolve_vehicle(raw),
            Err(Error::UnknownWeaponName(name)) if name == "Unknown"
        ));
    }

    #[test]
    fn std1_vehicles_secondary_guns() {
        use vehicle::CrewRole::{Commander, Gunner, Operator};
        let path = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../mods/std1");
        let mod_ = Mod::load(&path, None).unwrap();
        let weapon = |name| Some(mod_.weapon_from_name(name).unwrap().index());
        let gun = |vehicle: &str, role| {
            mod_.vehicle_from_name(vehicle)
                .unwrap()
                .gun_of(role)
                .map(|(_, w)| w)
        };

        for (vehicle, gunner, operator, commander) in [
            (
                "M4 Sherman",
                "Browning M1919A4",
                "Browning M1919A4",
                Some("Browning M2"),
            ),
            ("Tiger II Ausf. B", "Mg34", "Mg34", Some("Mg34")),
            ("T-34-85", "DT", "DT", None),
            ("Cromwell Mk IV", "BESA", "BESA", None),
            ("Panzer IV Ausf. H", "Mg34", "Mg34", None),
            ("Panther Ausf. G", "Mg34", "Mg34", Some("Mg34")),
            ("Tiger I", "Mg34", "Mg34", None),
        ] {
            assert_eq!(gun(vehicle, Gunner), weapon(gunner), "{vehicle}");
            assert_eq!(gun(vehicle, Operator), weapon(operator), "{vehicle}");
            assert_eq!(
                gun(vehicle, Commander),
                commander.and_then(weapon),
                "{vehicle}"
            );
            assert_eq!(
                mod_.vehicle_from_name(vehicle).unwrap().crew.len(),
                5,
                "{vehicle}"
            );
            assert!(mod_.vehicle_from_name(vehicle).unwrap().cannon().is_some());
        }
    }

    #[test]
    fn std1_anti_tank_weapons() {
        let path = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../mods/std1");
        let mod_ = Mod::load(&path, None).unwrap();

        for (name, type_, range, shell) in [
            (
                "M1A1 Bazooka",
                weapons::WeaponType::RocketLauncher,
                140.,
                "HEAT 60mm M6A3 rocket",
            ),
            (
                "PIAT",
                weapons::WeaponType::SpigotMortar,
                100.,
                "HEAT 83mm PIAT bomb",
            ),
            (
                "Panzerschreck RPzB 54",
                weapons::WeaponType::RocketLauncher,
                120.,
                "HEAT 88mm RPzB Gr. 4322 rocket",
            ),
            (
                "Panzerfaust 60",
                weapons::WeaponType::RecoillessLauncher,
                60.,
                "HEAT 149mm Panzerfaust 60 warhead",
            ),
        ] {
            let weapon = mod_.weapon_from_name(name).unwrap();
            assert!(weapon.is_type(type_), "{name}");
            assert!(weapon.is_anti_tank(), "{name}");
            assert_eq!(weapon.range(), Some(Meters(range)), "{name}");
            assert!(weapon.in_range(Meters(range)), "{name}");
            assert!(!weapon.in_range(Meters(range + 1.)), "{name}");

            let shell = mod_.shell_from_name(shell).unwrap();
            let ammunition = weapon.ammunitions().first().unwrap();
            assert_eq!(ammunition.shell(), Some(shell.index()), "{name}");
            // Penetrates at least medium tanks (heavy tanks resist to ~100mm penetration)
            let sherman = mod_.vehicle_from_name("M4 Sherman").unwrap();
            assert!(shell.penetration_force >= sherman.structure.front, "{name}");
            assert_eq!(weapon.magazines().len(), 1, "{name}");
            assert_eq!(weapon.magazines()[0].capacity(), 1, "{name}");
        }

        // Rifles are not anti-tank and have no range limit
        let rifle = mod_.weapon_from_name("M1 Garand").unwrap();
        assert!(!rifle.is_anti_tank());
        assert!(rifle.in_range(Meters(10_000.)));
    }

    #[test]
    fn mortar_in_range_respects_min_range() {
        let mod_ = tests1();
        let mortar = mod_.weapon_from_name("Mortar1").unwrap();
        assert!(mortar.is_mortar());
        assert!(!mortar.is_anti_tank());
        assert!(!mortar.in_range(Meters(5.0)));
        assert!(mortar.in_range(Meters(100.0)));
        assert!(!mortar.in_range(Meters(250.0)));
    }

    #[test]
    fn mortar_setup_scaled_by_speed() {
        let mod_ = tests1();
        let w = WorldConfig::new(100, 100).with_speed(2.0);
        let mortar = mod_.weapon_from_name("Mortar1").unwrap();
        assert_eq!(mortar.setup(&w), Some(Seconds(1.0)));
    }

    #[test]
    fn rifle_has_no_setup() {
        let mod_ = tests1();
        let w = WorldConfig::new(100, 100);
        let rifle = mod_.weapon_from_name("Weapon1").unwrap();
        assert_eq!(rifle.setup(&w), None);
        assert_eq!(rifle.min_range(), None);
    }

    fn preset_with_support(support: &str) -> squad::SquadPreset {
        squad::SquadPreset {
            label: "Team".to_string(),
            illustration: "default".to_string(),
            individuals: vec![squad::Individual {
                count: 1,
                illustration: "default".to_string(),
                xp: [128, 75],
                weapons: squad::Weapons {
                    main: Some("Weapon1".to_string()),
                    anti_tank: None,
                    support: Some(support.to_string()),
                    grenades: vec![],
                },
                magazines: vec![],
            }],
            vehicle: None,
            shells: vec![],
        }
    }

    #[test]
    fn squad_support_must_be_mortar() {
        let mod_ = tests1();
        assert!(
            mod_.check_squad_preset(&preset_with_support("Mortar1"))
                .is_ok()
        );
        assert!(matches!(
            mod_.check_squad_preset(&preset_with_support("Weapon1")),
            Err(Error::SupportNotMortar(name)) if name == "Weapon1"
        ));
    }

    #[test]
    fn std1_mortar_teams() {
        let path = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../mods/std1");
        let mod_ = Mod::load(&path, None).unwrap();

        for (label, mortar) in [
            ("Granatwerfer team", "8 cm Granatwerfer 34"),
            ("M2 mortar team", "M2 60mm mortar"),
            ("2-inch mortar team", "ML 2-inch mortar"),
        ] {
            let preset = mod_.squad_preset(label).unwrap();
            let weapon = mod_.weapon_from_name(mortar).unwrap();
            assert!(weapon.is_mortar());
            assert!(weapon.setup(&WorldConfig::new(100, 100)).is_some());
            let gunner = &preset.individuals[0];
            assert_eq!(gunner.weapons.support.as_deref(), Some(mortar));
            // Bombs carried by the team are compatible with the mortar
            let bombs: Vec<_> = preset
                .individuals
                .iter()
                .flat_map(|i| i.magazines.iter())
                .filter(|m| weapon.magazines().iter().any(|c| c.name() == m.name))
                .collect();
            assert!(bombs.len() >= 2, "{label}");
            mod_.illustration_from_name(
                illustration::IllustrationKind::IngameSquad,
                &preset.illustration,
            )
            .unwrap();
            for individual in &preset.individuals {
                mod_.illustration_from_name(
                    illustration::IllustrationKind::IngameIndividual,
                    &individual.illustration,
                )
                .unwrap();
            }
        }
    }
}
