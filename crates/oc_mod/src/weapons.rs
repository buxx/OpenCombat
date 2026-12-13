use oc_utils::index::AtIndex;
use std::path::Path;

use oc_root::{
    WorldConfig,
    inaccuracy::Inaccuracy,
    physics::{Grams, Meters, MetersSeconds, Seconds},
};

use strum_macros::EnumIter;
use thiserror::Error;

use crate::{
    Mod, PickSound,
    ammunition::IndexedAmmunition,
    armament::{IndexedShotMode, ShotMode, ShotModeIndex, ShotModeRaw},
    indexed::{ArchivedDebug, Indexed, index_all, read_ron},
    magazine::IndexedMagazine,
    sound::SoundIndex,
};

pub const WEAPONS_RON: &str = "weapons.ron";
pub const DEFAULT_RELOAD_SOUND: &str = "ReloadGeneric1.ogg";

oc_utils::index_type! {
    pub struct WeaponIndex(pub u32);
}

pub type IndexedWeapon = Indexed<WeaponIndex, Weapon>;

/// Kind of weapon, wrapping its data `G` (the same for each kind)
#[oc_derive::archivable(serde)]
#[derive(Debug, Clone, PartialEq)]
pub enum WeaponKind<G: ArchivedDebug> {
    /// Riffle like M1 Garand
    Rifle(G),
    /// Heavy like mg34
    MachineGun(G),
    /// Anti-tank rocket launcher (ex: M1A1 Bazooka, Panzerschreck)
    RocketLauncher(G),
    /// Anti-tank spigot mortar, launching a bomb (ex: PIAT)
    SpigotMortar(G),
    /// Anti-tank (single-shot) recoilless launcher, launching a warhead (ex: Panzerfaust)
    RecoillessLauncher(G),
}

pub type Weapon = WeaponKind<Gun>;

/// Weapon as written in weapons.ron (references by name)
pub type WeaponRaw = WeaponKind<GunRaw>;

impl<G: ArchivedDebug> WeaponKind<G> {
    pub fn gun(&self) -> &G {
        match self {
            Self::Rifle(gun)
            | Self::MachineGun(gun)
            | Self::RocketLauncher(gun)
            | Self::SpigotMortar(gun)
            | Self::RecoillessLauncher(gun) => gun,
        }
    }

    fn try_map<H: ArchivedDebug, E>(
        self,
        f: impl FnOnce(G) -> Result<H, E>,
    ) -> Result<WeaponKind<H>, E> {
        Ok(match self {
            Self::Rifle(gun) => WeaponKind::Rifle(f(gun)?),
            Self::MachineGun(gun) => WeaponKind::MachineGun(f(gun)?),
            Self::RocketLauncher(gun) => WeaponKind::RocketLauncher(f(gun)?),
            Self::SpigotMortar(gun) => WeaponKind::SpigotMortar(f(gun)?),
            Self::RecoillessLauncher(gun) => WeaponKind::RecoillessLauncher(f(gun)?),
        })
    }

    /// True for weapons made to fire on vehicles
    pub fn is_anti_tank(&self) -> bool {
        match self {
            Self::Rifle(_) | Self::MachineGun(_) => false,
            Self::RocketLauncher(_) | Self::SpigotMortar(_) | Self::RecoillessLauncher(_) => true,
        }
    }
}

impl Weapon {
    pub fn name(&self) -> &str {
        &self.gun().name
    }

    // TODO: derive (idem amunitions)
    pub fn is_type(&self, type_: WeaponType) -> bool {
        match self {
            Weapon::Rifle(_) => matches!(type_, WeaponType::Rifle),
            Weapon::MachineGun(_) => matches!(type_, WeaponType::MachineGun),
            Weapon::RocketLauncher(_) => matches!(type_, WeaponType::RocketLauncher),
            Weapon::SpigotMortar(_) => matches!(type_, WeaponType::SpigotMortar),
            Weapon::RecoillessLauncher(_) => matches!(type_, WeaponType::RecoillessLauncher),
        }
    }

    pub fn type_(&self) -> WeaponType {
        match self {
            Weapon::Rifle(_) => WeaponType::Rifle,
            Weapon::MachineGun(_) => WeaponType::MachineGun,
            Weapon::RocketLauncher(_) => WeaponType::RocketLauncher,
            Weapon::SpigotMortar(_) => WeaponType::SpigotMortar,
            Weapon::RecoillessLauncher(_) => WeaponType::RecoillessLauncher,
        }
    }

    /// Maximum distance the projectile flies: after it, it falls (and a warhead explodes on the
    /// ground). None when not limited (bullets).
    pub fn range(&self) -> Option<Meters> {
        self.gun().range
    }

    /// True if `distance` is in the weapon range
    pub fn in_range(&self, distance: Meters) -> bool {
        self.range().is_none_or(|range| distance.0 <= range.0)
    }

    pub fn ammunitions(&self) -> &Vec<IndexedAmmunition> {
        &self.gun().amunitions
    }

    pub fn magazines(&self) -> &Vec<IndexedMagazine> {
        &self.gun().magazines
    }

    pub fn interval(&self) -> Seconds {
        self.gun().interval
    }

    pub fn shots(&self) -> &Vec<IndexedShotMode> {
        &self.gun().shots
    }

    pub fn velocity(&self) -> MetersSeconds {
        self.gun().velocity
    }

    pub fn shot(&self, index: ShotModeIndex) -> &ShotMode {
        self.gun().shots.at(index)
    }

    pub fn reload(&self, w: &WorldConfig) -> Seconds {
        self.gun().reload / w.speed()
    }

    pub fn reload_sound(&self) -> Option<SoundIndex> {
        self.gun().reload_sound
    }

    pub fn aim(&self, w: &WorldConfig) -> Seconds {
        self.gun().aim / w.speed()
    }

    pub fn inaccuracy(&self, _w: &oc_root::WorldConfig) -> Inaccuracy {
        self.gun().inaccuracy
    }

    /// Weight of the (unloaded) weapon
    pub fn weight(&self) -> Grams {
        self.gun().weight
    }
}

// TODO: derive (idem amunitions)
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, EnumIter, Default)]
pub enum WeaponType {
    #[default]
    Rifle,
    MachineGun,
    RocketLauncher,
    SpigotMortar,
    RecoillessLauncher,
}

impl WeaponType {
    pub fn name(&self) -> &str {
        match self {
            WeaponType::Rifle => "Rifle",
            WeaponType::MachineGun => "Machine gun",
            WeaponType::RocketLauncher => "Rocket launcher",
            WeaponType::SpigotMortar => "Spigot mortar",
            WeaponType::RecoillessLauncher => "Recoilless launcher",
        }
    }
}

/// Data of a weapon. Generic over references to other mod items: by name in the `.ron` file
/// (`GunRaw`), resolved to indexed items once the mod is loaded (`Gun`).
#[oc_derive::archivable(serde)]
#[derive(Debug, Clone, PartialEq)]
pub struct Gun<
    A: ArchivedDebug = Vec<IndexedAmmunition>,
    M: ArchivedDebug = Vec<IndexedMagazine>,
    S: ArchivedDebug = Vec<IndexedShotMode>,
    R: ArchivedDebug = Option<SoundIndex>,
> {
    pub name: String,
    pub amunitions: A,
    pub magazines: M,
    pub shots: S,
    pub interval: Seconds,
    pub velocity: MetersSeconds,
    pub reload: Seconds,
    #[serde(default)]
    pub reload_sound: R,
    pub aim: Seconds,
    pub inaccuracy: Inaccuracy,
    /// Maximum distance the projectile flies (see [`WeaponKind::range`])
    #[serde(default)]
    pub range: Option<Meters>,
    /// Weight of the (unloaded) weapon
    pub weight: Grams,
}

pub type GunRaw = Gun<Vec<String>, Vec<String>, Vec<ShotModeRaw>, Option<String>>;

impl<A: ArchivedDebug, M: ArchivedDebug, S: ArchivedDebug, R: ArchivedDebug> Gun<A, M, S, R> {
    /// Replace the references to other mod items
    fn with_refs<A2, M2, S2, R2>(self, a: A2, m: M2, s: S2, r: R2) -> Gun<A2, M2, S2, R2>
    where
        A2: ArchivedDebug,
        M2: ArchivedDebug,
        S2: ArchivedDebug,
        R2: ArchivedDebug,
    {
        Gun {
            name: self.name,
            amunitions: a,
            magazines: m,
            shots: s,
            interval: self.interval,
            velocity: self.velocity,
            reload: self.reload,
            reload_sound: r,
            aim: self.aim,
            inaccuracy: self.inaccuracy,
            range: self.range,
            weight: self.weight,
        }
    }
}

impl GunRaw {
    fn resolve(self, mod_: &Mod) -> Result<Gun, Error> {
        let name = &self.name;
        let amunitions = mod_
            .ammunitions_from_model_names(&self.amunitions)
            .into_iter()
            .cloned()
            .collect();
        let magazines = mod_
            .magazines_from_names(self.magazines.clone())
            .map_err(|e| Error::MagazineRef(name.clone(), e.to_string()))?
            .into_iter()
            .cloned()
            .collect();
        let shots = self
            .shots
            .iter()
            .map(|mode| mode.clone().resolve_(mod_))
            .collect::<Result<Vec<ShotMode>, super::Error>>()
            .map_err(|e| Error::ShotMode(name.clone(), e.to_string()))?;

        // Explicit reload sound must exist, but the default one is optional
        let reload_sound = match &self.reload_sound {
            Some(sound) => Some(
                mod_.find_sound(sound)
                    .map_err(|e| Error::ReloadSound(name.clone(), e.to_string()))?,
            ),
            None => mod_.find_sound(DEFAULT_RELOAD_SOUND).ok(),
        };

        Ok(self.with_refs(amunitions, magazines, index_all(shots), reload_sound))
    }
}

pub fn load(path: &Path, mod_: &Mod) -> Result<Vec<IndexedWeapon>, Error> {
    let weapons: Vec<WeaponRaw> = read_ron::<_, Error>(path, WEAPONS_RON)?;
    let weapons = weapons
        .into_iter()
        .map(|weapon| weapon.try_map(|gun| gun.resolve(mod_)))
        .collect::<Result<Vec<Weapon>, Error>>()?;

    if weapons.is_empty() {
        return Err(Error::Empty);
    }

    Ok(index_all(weapons))
}

impl PickSound<(WeaponIndex, ShotModeIndex)> for Mod {
    fn pick_sound(&self, (weapon, shot): (WeaponIndex, ShotModeIndex)) -> Option<SoundIndex> {
        let weapon = self.weapon(weapon);
        let shot = weapon.shots().at(shot);
        let sounds = shot.sounds();
        if sounds.is_empty() {
            return None;
        }
        let i = fastrand::usize(..sounds.len());
        sounds.get(i).cloned()
    }
}

#[derive(Debug, Error)]
pub enum Error {
    #[error("Format: {0}")]
    InvalidFormat(String),
    #[error(transparent)]
    File(#[from] oc_root::format::FileError),
    #[error("No weapons defined (require at least one)")]
    Empty,
    #[error("Amunition error ({0}): {1}")]
    Amunition(String, String),
    #[error("Amunition error ({0}): {1}")]
    AmunitionRef(String, String),
    #[error("Magazine error ({0}): {1}")]
    MagazineRef(String, String),
    #[error("Reload sound error ({0}): {1}")]
    ReloadSound(String, String),
    #[error("Invalid shot mode ({0}): {1}")]
    ShotMode(String, String),
}
