use std::{
    io,
    path::PathBuf,
    sync::{Arc, atomic::AtomicU32},
};

use derive_more::Constructor;
use oc_geo::region::WorldRegionIndex;
use oc_mod::Mod;
use oc_root::{WorldConfig, files, ids::Ids, side::BySide};
use rayon::iter::{IntoParallelIterator, ParallelIterator};
use thiserror::Error;

use crate::{
    World,
    cache::{self, CacheRegionBackgroundError},
    flag::Flags,
    meta::Meta,
    reader::{MapReader, MapReaderError},
    snapshot::Snapshot,
    spawn::{SpawnZone, exclusive_spawn_zones},
    utils::image::crop::crop_polygon,
};

pub use oc_root::files::{HUD_MINIMAP_FILE, MINIMAP_FILE};

#[derive(Debug, Constructor)]
pub struct WorldLoader {
    w: WorldConfig,
    mod_: Mod,
    world: PathBuf,
    cache: files::Roots,
}

impl WorldLoader {
    pub fn load(&self, ids: &Ids, snapshot: Snapshot, map: &MapReader) -> Result<World, Error> {
        let meta = self.cache_files(map)?;

        let mut snapshot = Snapshot {
            w: self.w.clone(),
            ..snapshot
        };
        let spawns = std::mem::take(&mut snapshot.spawns);
        let world = World::from_snapshot(self.mod_.clone(), meta, ids, snapshot);

        let flags = map.flags()?;
        let interiors = map.interiors()?;
        let places = map.places()?;
        let spawn_zones = map.spawn_zones()?;
        let side_spawn_zones: BySide<Vec<SpawnZone>> = spawns.map(|names| {
            spawn_zones
                .iter()
                .filter(|s| names.contains(&s.name))
                .cloned()
                .collect()
        });
        let flags = Flags::from_control(flags, &side_spawn_zones.a, &side_spawn_zones.b);
        // Flags of shared zones are owned by both sides, but zones themselves by none
        let side_spawn_zones = exclusive_spawn_zones(&side_spawn_zones);

        tracing::debug!("World built");
        Ok(World {
            side_spawn_zones,
            spawn_zones,
            flags,
            interiors,
            places,
            ..world
        })
    }

    // TODO: add checks
    fn check(&self) -> Result<(), Error> {
        self.check_meta().map_err(Error::Meta)?;
        self.check_background()
            .map_err(|e| Error::Background(self.world.background(), e))?;

        Ok(())
    }

    fn check_background(&self) -> Result<(), BackgroundError> {
        if !self.world.background().exists() {
            return Err(BackgroundError::NotFound);
        }

        if !self.world.background().is_file() {
            return Err(BackgroundError::NotAFile);
        }

        let (width, height) = image::image_dimensions(self.world.background())?;
        if width != self.w.world_width_pixels() as u32
            || height != self.w.world_height_pixels() as u32
        {
            return Err(BackgroundError::Dimensions(
                width,
                height,
                self.w.world_width_pixels() as u32,
                self.w.world_height_pixels() as u32,
            ));
        }

        Ok(())
    }

    fn check_meta(&self) -> Result<(), MetaError> {
        if !self.world.meta().exists() {
            return Err(MetaError::NotFound);
        }

        if !self.world.meta().is_file() {
            return Err(MetaError::NotAFile);
        }

        Ok(())
    }

    /// Check world sources, then make its missing derived files (regions, interiors, archive).
    /// Returns world meta.
    pub fn cache_files(&self, map: &MapReader) -> Result<Meta, Error> {
        tracing::info!("Check world {}", self.world.display());
        self.check()?;

        tracing::info!("Load world meta {}", self.world.meta().display());
        let meta = Meta::from_file(&self.world.meta()).map_err(MetaError::Load)?;

        let files = files::Files::derived_only(self.cache.clone(), "", &meta.canonical());
        self.cache_derived_unchecked(map, &files)?;
        self.cache_archive(&files)?;

        tracing::debug!("Cache finished");
        Ok(meta)
    }

    /// Check world sources, then make its missing derived files (regions, interiors) where
    /// `files` places them. For players without a static server to download them from.
    pub fn cache_derived(&self, map: &MapReader, files: &files::Files) -> Result<(), Error> {
        tracing::info!("Check world {}", self.world.display());
        self.check()?;
        Ok(self.cache_derived_unchecked(map, files)?)
    }

    fn cache_derived_unchecked(
        &self,
        map: &MapReader,
        files: &files::Files,
    ) -> Result<(), CacheError> {
        tracing::info!("Check cache for {}", self.world.display());
        let (region_width, region_height) = (self.w.region_width(), self.w.region_height());
        // Regions and interiors are written in the world derived folder
        let region = files.fs(files::File::Region {
            index: 0,
            width: region_width,
            height: region_height,
        });
        if let Some(parent) = region.parent() {
            std::fs::create_dir_all(parent)?;
        }
        let background = image::open(self.world.background())?;
        let interior = image::open(self.world.interiors())?;

        for minimap in [self.world.minimap(), self.world.hud_minimap()] {
            if !minimap.is_file() {
                return Err(CacheError::MinimapNotFound(minimap));
            }
        }

        self.cache_regions(region_width, region_height, files, &background)?;
        self.cache_interiors(map, files, &interior)?;
        Ok(())
    }

    /// World sources archive, served to network clients
    fn cache_archive(&self, files: &files::Files) -> Result<(), CacheError> {
        let archive = files.fs(files::File::WorldArchive);
        if let Some(parent) = archive.parent() {
            std::fs::create_dir_all(parent)?;
        }

        if !std::fs::exists(&archive)? {
            tracing::info!("Caching {} to {}", &self.world.display(), archive.display());

            // Archive content at its root: clients extract it under their own world directory
            oc_utils::archive::tar_gz_dir(&self.world, &archive)?;
            tracing::info!("Finished cache for world ({})", archive.display());
        }

        Ok(())
    }

    fn cache_regions(
        &self,
        region_width: u64,
        region_height: u64,
        files: &files::Files,
        image: &image::DynamicImage,
    ) -> Result<(), CacheError> {
        let counter = Arc::new(AtomicU32::new(0));
        tracing::info!("Prepare cache for regions");
        (0..self.w.regions_count())
            .into_par_iter()
            .map(|i| {
                let i = WorldRegionIndex(i);
                let region = files.fs(files::File::Region {
                    index: i.0,
                    width: region_width,
                    height: region_height,
                });

                match region.exists() {
                    true => {
                        tracing::info!("Region cache {} already exists", region.display());
                        Ok(())
                    }
                    false => {
                        counter.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                        cache::cache_region_background(&self.w, &region, image, i)
                    }
                }
            })
            .collect::<Result<Vec<()>, CacheRegionBackgroundError>>()?;
        let cached = counter.load(std::sync::atomic::Ordering::Relaxed);
        let already = self.w.regions_count() - cached as u64;
        tracing::info!("{} cached, {} already cached", cached, already);
        Ok(())
    }

    fn cache_interiors(
        &self,
        map: &MapReader,
        files: &files::Files,
        image: &image::DynamicImage,
    ) -> Result<(), CacheError> {
        let interiors = map.interiors()?;
        tracing::info!("Prepare cache for interiors");

        let mut cached = 0;
        for interior in &interiors {
            let path = files.fs(files::File::Interior(interior.id));

            if !std::fs::exists(&path).map_err(|e| {
                CacheError::Interior(format!(
                    "Error when reading interior {} file {}: {}",
                    interior.id,
                    path.display(),
                    e
                ))
            })? {
                let image = crop_polygon(image, &interior.points).map_err(|e| {
                    CacheError::Interior(format!("Error when crop interior {}: {}", interior.id, e))
                })?;
                oc_utils::image::save_atomic(&path, |partial, format| {
                    image.save_with_format(partial, format)
                })
                .map_err(|e| {
                    CacheError::Interior(format!(
                        "Error when save interior {} to {}: {}",
                        interior.id,
                        path.display(),
                        e
                    ))
                })?;
                cached += 1;
            }
        }

        let already = interiors.len() - cached as usize;
        tracing::info!("{} cached, {} already cached", cached, already);
        Ok(())
    }
}

#[derive(Debug, Error)]
pub enum BackgroundError {
    #[error("Not found")]
    NotFound,
    #[error("Is not a file")]
    NotAFile,
    #[error("Io: {0}")]
    Io(#[from] io::Error),
    #[error("Image: {0}")]
    Image(#[from] image::error::ImageError),
    #[error("Dimensions: current {0}x{1}, required: {2}x{3}")]
    Dimensions(u32, u32, u32, u32),
}

#[derive(Debug, Error)]
pub enum MetaError {
    #[error("Not found")]
    NotFound,
    #[error("Is not a file")]
    NotAFile,
    #[error("Io: {0}")]
    Load(#[from] oc_root::format::FileError),
}

#[derive(Debug, Error)]
pub enum CacheError {
    #[error("Io: {0}")]
    Io(#[from] std::io::Error),
    #[error("Image: {0}")]
    Image(#[from] image::error::ImageError),
    #[error("Region background: {0}")]
    RegionBackground(#[from] CacheRegionBackgroundError),
    #[error("Interior: {0}")]
    Interior(String),
    #[error("Minimap {0} not found")]
    MinimapNotFound(PathBuf),
    #[error("Map reader: {0}")]
    MapReader(#[from] MapReaderError),
}

#[derive(Debug, Error)]
pub enum Error {
    #[error("Background error ({0}): {1}")]
    Background(PathBuf, BackgroundError),
    #[error("Cache error: {0}")]
    Cache(#[from] CacheError),
    #[error("Meta error: {0}")]
    Meta(#[from] MetaError),
    #[error("Map read: {0}")]
    MapReader(#[from] MapReaderError),
}

pub trait WorldPath {
    fn background(&self) -> PathBuf;
    fn interiors(&self) -> PathBuf;
    fn meta(&self) -> PathBuf;
    fn minimap(&self) -> PathBuf;
    fn hud_minimap(&self) -> PathBuf;
}

impl WorldPath for PathBuf {
    fn background(&self) -> PathBuf {
        self.join("background.png")
    }

    fn interiors(&self) -> PathBuf {
        self.join("interiors.png")
    }

    fn meta(&self) -> PathBuf {
        self.join("meta.toml")
    }

    fn minimap(&self) -> PathBuf {
        self.join(MINIMAP_FILE)
    }

    fn hud_minimap(&self) -> PathBuf {
        self.join(HUD_MINIMAP_FILE)
    }
}
