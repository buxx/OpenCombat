use std::path::Path;

use crate::{
    Mod,
    indexed::{ArchivedDebug, Indexed, index_all, read_ron},
    shell::ShellIndex,
};
use strum_macros::EnumIter;
use thiserror::Error;

pub const PROJECTILES_RON: &str = "amunitions.ron";

oc_utils::index_type! {
    pub struct AmmunitionIndex(pub u32);
}

pub type IndexedAmmunition = Indexed<AmmunitionIndex, Ammunition>;

/// Ammunition, generic over its warhead data `W`: shell referenced by name in the `.ron` file
/// (`AmmunitionRaw`), resolved to shell index once the mod is loaded (`Ammunition`).
#[oc_derive::archivable(serde)]
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Ammunition<W: ArchivedDebug = Warhead> {
    /// Bullet cartridge (rifles, machine guns, etc.)
    Cartridge(Cartridge),
    /// Explosive projectile (rocket, anti-tank bomb, etc.) fired by an anti-tank weapon. It flies
    /// as a shell and explodes where it collides (or on the ground after the weapon range).
    Warhead(W),
}

/// Ammunition as written in amunitions.ron (shell referenced by name)
pub type AmmunitionRaw = Ammunition<WarheadRaw>;

impl<W: ArchivedDebug + WarheadData> Ammunition<W> {
    pub fn name(&self) -> &str {
        match self {
            Ammunition::Cartridge(cartridge) => &cartridge.name,
            Ammunition::Warhead(warhead) => warhead.name(),
        }
    }

    pub fn is_type(&self, type_: AmmunitionType) -> bool {
        match self {
            Ammunition::Cartridge(_) => matches!(type_, AmmunitionType::Cartridge),
            Ammunition::Warhead(_) => matches!(type_, AmmunitionType::Warhead),
        }
    }

    pub fn model(&self) -> &String {
        match self {
            Ammunition::Cartridge(cartridge) => &cartridge.model,
            Ammunition::Warhead(warhead) => warhead.model(),
        }
    }
}

impl Warhead {
    pub fn shell(&self) -> ShellIndex {
        self.shell
    }
}

impl Ammunition {
    /// Shell describing the explosion of this ammunition (warhead only)
    pub fn shell(&self) -> Option<ShellIndex> {
        match self {
            Ammunition::Cartridge(_) => None,
            Ammunition::Warhead(warhead) => Some(warhead.shell),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, EnumIter, Default)]
pub enum AmmunitionType {
    #[default]
    Cartridge,
    Warhead,
}

impl AmmunitionType {
    pub fn name(&self) -> &str {
        match self {
            AmmunitionType::Cartridge => "Cartridge",
            AmmunitionType::Warhead => "Warhead",
        }
    }
}

#[oc_derive::archivable(serde)]
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Cartridge {
    pub name: String,
    pub model: String,
}

#[oc_derive::archivable(serde)]
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Warhead<S: ArchivedDebug = ShellIndex> {
    pub name: String,
    pub model: String,
    /// Shell (from shells.ron) giving the explosion properties (penetration force, destruction
    /// force, rayons, etc.)
    pub shell: S,
}

/// Warhead as written in amunitions.ron (shell referenced by name)
pub type WarheadRaw = Warhead<String>;

/// Common accessors of resolved and raw warheads
pub trait WarheadData {
    fn name(&self) -> &String;
    fn model(&self) -> &String;
}

impl<S: ArchivedDebug> WarheadData for Warhead<S> {
    fn name(&self) -> &String {
        &self.name
    }

    fn model(&self) -> &String {
        &self.model
    }
}

impl AmmunitionRaw {
    fn resolve(self, mod_: &Mod) -> Result<Ammunition, Error> {
        Ok(match self {
            Ammunition::Cartridge(cartridge) => Ammunition::Cartridge(cartridge),
            Ammunition::Warhead(warhead) => {
                let shell = mod_
                    .shell_from_name(&warhead.shell)
                    .map_err(|e| Error::Shell(warhead.name.clone(), e.to_string()))?
                    .index();
                Ammunition::Warhead(Warhead {
                    name: warhead.name,
                    model: warhead.model,
                    shell,
                })
            }
        })
    }
}

pub fn load(path: &Path, mod_: &Mod) -> Result<Vec<IndexedAmmunition>, Error> {
    let amunitions: Vec<AmmunitionRaw> = read_ron::<_, Error>(path, PROJECTILES_RON)?;

    if amunitions.is_empty() {
        return Err(Error::Empty);
    }

    Ok(index_all(
        amunitions
            .into_iter()
            .map(|ammunition| ammunition.resolve(mod_))
            .collect::<Result<Vec<_>, _>>()?,
    ))
}

#[derive(Debug, Error)]
pub enum Error {
    #[error(transparent)]
    File(#[from] oc_root::format::FileError),
    #[error("No amunitions defined (require at least one)")]
    Empty,
    #[error("Shell error ({0}): {1}")]
    Shell(String, String),
}
