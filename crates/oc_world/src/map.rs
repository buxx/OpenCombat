use std::path::PathBuf;

use crate::{
    decor::Decor,
    flag::{Flag, FlagName},
    interior::Interior,
    place::Place,
    spawn::{SpawnZone, SpawnZoneName},
};

#[derive(Clone)]
pub struct Map {
    background_image_path: PathBuf,
    interiors_image_path: PathBuf,
    terrain_image_path: PathBuf,
    interiors: Vec<Interior>,
    spawn_zones: Vec<SpawnZone>,
    width: u32,
    height: u32,
    decor: Vec<Option<Decor>>,
    flags: Vec<Flag>,
    places: Vec<Place>,
}

impl Map {
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        background_image_path: PathBuf,
        interiors_image_path: PathBuf,
        terrain_image_path: PathBuf,
        interiors: Vec<Interior>,
        spawn_zones: Vec<SpawnZone>,
        width: u32,
        height: u32,
        decor: Vec<Option<Decor>>,
        flags: Vec<Flag>,
        places: Vec<Place>,
    ) -> Self {
        Self {
            background_image_path,
            interiors_image_path,
            terrain_image_path,
            interiors,
            spawn_zones,
            width,
            height,
            decor,
            flags,
            places,
        }
    }

    pub fn background_image_path(&self) -> &PathBuf {
        &self.background_image_path
    }

    pub fn interiors_image_path(&self) -> &PathBuf {
        &self.interiors_image_path
    }

    pub fn terrain_image_path(&self) -> &PathBuf {
        &self.terrain_image_path
    }

    pub fn interiors(&self) -> &Vec<Interior> {
        &self.interiors
    }

    pub fn width(&self) -> u32 {
        self.width
    }

    pub fn height(&self) -> u32 {
        self.height
    }

    pub fn decor(&self) -> &[Option<Decor>] {
        &self.decor
    }

    pub fn flags(&self) -> &Vec<Flag> {
        &self.flags
    }

    pub fn places(&self) -> &Vec<Place> {
        &self.places
    }

    // TODO : Get flags by name is not clean way, it could be better to use indexes (like soldiers, etc)
    pub fn flag(&self, flag_name: &FlagName) -> &Flag {
        self.flags()
            .iter()
            .find(|f| &f.name == flag_name)
            .expect("Flags ownership and map flag must be consistent")
    }

    pub fn find_spawn_zones(&self, names: &[SpawnZoneName]) -> Vec<&SpawnZone> {
        self.spawn_zones
            .iter()
            .filter(|s| names.contains(&s.name))
            .collect()
    }
}
