use std::{io, path::PathBuf};

use derive_more::Constructor;
use oc_geo::region::{RegionXy, WorldRegionIndex};
use oc_mod::Mod;
use oc_root::{WcfgInto, WorldConfig, files, ids::Ids, side::BySide};
use oc_utils::d2::Xy;
use rayon::iter::{IntoParallelRefIterator, ParallelIterator};
use thiserror::Error;

use crate::{
    World,
    cache::{self, CacheRegionBackgroundError},
    flag::Flags,
    meta::Meta,
    reader::{ChunkImages, MapReader, MapReaderError},
    snapshot::Snapshot,
    spawn::{SpawnZone, exclusive_spawn_zones},
    utils::image::crop::PolygonCanvas,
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

    fn check(&self, map: &MapReader) -> Result<(), Error> {
        self.check_meta().map_err(Error::Meta)?;
        for chunk in map.chunks_images()? {
            for image in [&chunk.background, &chunk.interiors] {
                self.check_chunk_image(&chunk, image)
                    .map_err(|e| Error::Background(image.clone(), e))?;
            }
        }

        Ok(())
    }

    fn check_chunk_image(
        &self,
        chunk: &ChunkImages,
        image: &std::path::Path,
    ) -> Result<(), BackgroundError> {
        if !image.exists() {
            return Err(BackgroundError::NotFound);
        }

        if !image.is_file() {
            return Err(BackgroundError::NotAFile);
        }

        let ppt = self.w.geo_pixels_per_tile() as u32;
        let (width, height) = image::image_dimensions(image)?;
        if width != chunk.width * ppt || height != chunk.height * ppt {
            return Err(BackgroundError::Dimensions(
                width,
                height,
                chunk.width * ppt,
                chunk.height * ppt,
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
        self.check(map)?;

        tracing::info!("Load world meta {}", self.world.meta().display());
        let meta = Meta::from_file(&self.world.meta()).map_err(MetaError::Load)?;

        let files = files::Files::derived_only(self.cache.clone(), "", &meta.canonical());
        self.cache_derived_unchecked(map, &files)?;
        self.cache_archive(map, &files)?;

        tracing::debug!("Cache finished");
        Ok(meta)
    }

    /// Check world sources, then make its missing derived files (regions, interiors) where
    /// `files` places them. For players without a static server to download them from.
    pub fn cache_derived(&self, map: &MapReader, files: &files::Files) -> Result<(), Error> {
        tracing::info!("Check world {}", self.world.display());
        self.check(map)?;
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
        for minimap in [self.world.minimap(), self.world.hud_minimap()] {
            if !minimap.is_file() {
                return Err(CacheError::MinimapNotFound(minimap));
            }
        }

        self.cache_regions(map, files)?;
        self.cache_interiors(map, files)?;
        crate::sepia::ensure(&self.world.minimap(), &files.fs(files::File::MinimapSepia))?;
        Ok(())
    }

    /// World sources archive, served to network clients. Without chunks images: clients download
    /// region files instead.
    fn cache_archive(&self, map: &MapReader, files: &files::Files) -> Result<(), CacheError> {
        let archive = files.fs(files::File::WorldArchive);
        if let Some(parent) = archive.parent() {
            std::fs::create_dir_all(parent)?;
        }

        if !std::fs::exists(&archive)? {
            tracing::info!("Caching {} to {}", &self.world.display(), archive.display());

            // Archive content at its root: clients extract it under their own world directory
            let world = std::fs::canonicalize(&self.world)?;
            let mut skip = vec![];
            for chunk in map.chunks_images()? {
                for image in [chunk.background, chunk.interiors] {
                    skip.push(std::fs::canonicalize(image)?);
                }
            }
            oc_utils::archive::tar_gz_dir_except(&world, &archive, &skip)?;
            tracing::info!("Finished cache for world ({})", archive.display());
        }

        Ok(())
    }

    // FIXME BS NOW: do we need it as region size is now const ?
    /// Region backgrounds, from map chunks backgrounds (never decode the whole map background)
    fn cache_regions(&self, map: &MapReader, files: &files::Files) -> Result<(), CacheError> {
        tracing::info!("Prepare cache for regions");
        let ppt = self.w.geo_pixels_per_tile();
        let chunks = map.chunks_images()?;
        let missing: Vec<(ChunkImages, Vec<(WorldRegionIndex, PathBuf)>)> = chunks
            .into_iter()
            .map(|chunk| {
                let (x0, y0) = (chunk.x as u64 * ppt, chunk.y as u64 * ppt);
                let (x1, y1) = (
                    x0 + chunk.width as u64 * ppt,
                    y0 + chunk.height as u64 * ppt,
                );
                let regions = (0..self.w.regions_count())
                    .map(WorldRegionIndex)
                    .filter(|i| {
                        let xy: RegionXy = (*i).into_(&self.w);
                        let Xy(x, y) = xy.origin_pixels(&self.w);
                        (x0..x1).contains(&x) && (y0..y1).contains(&y)
                    })
                    .map(|i| {
                        let path = files.fs(files::File::Region {
                            index: i.0,
                            width: self.w.region_width(),
                            height: self.w.region_height(),
                        });
                        (i, path)
                    })
                    .filter(|(_, path)| !path.exists())
                    .collect();
                (chunk, regions)
            })
            .collect();

        missing
            .par_iter()
            .map(|(chunk, regions)| cache::cache_chunk_regions(&self.w, chunk, regions))
            .collect::<Result<Vec<()>, CacheRegionBackgroundError>>()?;

        // Sepia versions (height view)
        (0..self.w.regions_count())
            .collect::<Vec<_>>()
            .par_iter()
            .map(|index| {
                let (width, height) = (self.w.region_width(), self.w.region_height());
                let region = files::File::Region {
                    index: *index,
                    width,
                    height,
                };
                let sepia = files::File::RegionSepia {
                    index: *index,
                    width,
                    height,
                };
                crate::sepia::ensure(&files.fs(region), &files.fs(sepia))
            })
            .collect::<Result<Vec<()>, image::ImageError>>()?;
        let cached: usize = missing.iter().map(|(_, regions)| regions.len()).sum();
        let already = self.w.regions_count() - cached as u64;
        tracing::info!("{} cached, {} already cached", cached, already);
        Ok(())
    }

    // FIXME BS NOW: do we need it as region size is now const ?
    /// Interiors images, cropped from map chunks interiors images (decoded one by one)
    fn cache_interiors(&self, map: &MapReader, files: &files::Files) -> Result<(), CacheError> {
        let interiors = map.interiors()?;
        tracing::info!("Prepare cache for interiors");
        let world = (
            self.w.world_width_pixels() as u32,
            self.w.world_height_pixels() as u32,
        );

        let mut canvases = vec![];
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
                let canvas = PolygonCanvas::new(&interior.points, world).map_err(|e| {
                    CacheError::Interior(format!("Error when crop interior {}: {}", interior.id, e))
                })?;
                canvases.push((interior.id, path, canvas));
            }
        }

        if !canvases.is_empty() {
            let ppt = self.w.geo_pixels_per_tile() as u32;
            for chunk in map.chunks_images()? {
                let origin = (chunk.x * ppt, chunk.y * ppt);
                let size = (chunk.width * ppt, chunk.height * ppt);
                if !canvases
                    .iter()
                    .any(|(_, _, canvas)| canvas.intersects(origin, size))
                {
                    continue;
                }

                let image = image::open(&chunk.interiors)?;
                for (_, _, canvas) in &mut canvases {
                    canvas.paint(&image, origin);
                }
            }
        }

        let cached = canvases.len();
        for (id, path, canvas) in canvases {
            let image = canvas.into_image();
            oc_utils::image::save_atomic(&path, |partial, format| {
                image.save_with_format(partial, format)
            })
            .map_err(|e| {
                CacheError::Interior(format!(
                    "Error when save interior {} to {}: {}",
                    id,
                    path.display(),
                    e
                ))
            })?;
        }

        let already = interiors.len() - cached;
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
    fn meta(&self) -> PathBuf;
    fn minimap(&self) -> PathBuf;
    fn hud_minimap(&self) -> PathBuf;
}

impl WorldPath for PathBuf {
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
