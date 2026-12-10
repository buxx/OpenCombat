use std::path::Path;

use oc_root::physics::Grams;

use crate::indexed::{Indexed, index_all, read_ron};
use strum_macros::EnumIter;
use thiserror::Error;

pub const MAGAZINES_RON: &str = "magazine.ron";

oc_utils::index_type! {
    pub struct MagazineIndex(pub u32);
}

pub type IndexedMagazine = Indexed<MagazineIndex, Magazine>;

#[oc_derive::archivable(serde)]
#[derive(Debug, Clone, PartialEq)]
pub enum Magazine {
    Cartridge(Cartridge),
    /// Single round loaded one by one in the weapon (anti-tank rocket, bomb, etc.)
    Round(Cartridge),
}

impl Magazine {
    pub fn name(&self) -> &str {
        match self {
            Magazine::Cartridge(cartridge) | Magazine::Round(cartridge) => &cartridge.name,
        }
    }

    pub fn is_type(&self, type_: MagazineType) -> bool {
        match self {
            Magazine::Cartridge(_) => matches!(type_, MagazineType::Cartridge),
            Magazine::Round(_) => matches!(type_, MagazineType::Round),
        }
    }

    pub fn capacity(&self) -> u16 {
        match self {
            Magazine::Cartridge(cartridge) | Magazine::Round(cartridge) => cartridge.capacity,
        }
    }

    /// Weight of the full (loaded) magazine
    pub fn weight(&self) -> Grams {
        match self {
            Magazine::Cartridge(cartridge) | Magazine::Round(cartridge) => cartridge.weight,
        }
    }

    pub fn accept(&self) -> &Vec<String> {
        match self {
            Magazine::Cartridge(cartridge) | Magazine::Round(cartridge) => &cartridge.accept,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, EnumIter, Default)]
pub enum MagazineType {
    #[default]
    Cartridge,
    Round,
}

impl MagazineType {
    pub fn name(&self) -> &str {
        match self {
            MagazineType::Cartridge => "Cartridge",
            MagazineType::Round => "Round",
        }
    }
}

#[oc_derive::archivable(serde)]
#[derive(Debug, Clone, PartialEq)]
pub struct Cartridge {
    pub name: String,
    pub capacity: u16,
    pub accept: Vec<String>,
    /// Weight of the full (loaded) magazine
    pub weight: Grams,
}

pub fn load(path: &Path) -> Result<Vec<IndexedMagazine>, Error> {
    let magazines: Vec<Magazine> = read_ron::<_, Error>(path, MAGAZINES_RON)?;

    if magazines.is_empty() {
        return Err(Error::Empty);
    }

    Ok(index_all(magazines))
}

#[derive(Debug, Error)]
pub enum Error {
    #[error(transparent)]
    File(#[from] oc_root::format::FileError),
    #[error("No amunitions defined (require at least one)")]
    Empty,
}
