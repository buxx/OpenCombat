use std::path::PathBuf;

use oc_geo::region::{RegionXy, WorldRegionIndex};
use oc_root::{WcfgInto, WorldConfig};
use oc_utils::d2::Xy;
use thiserror::Error;

use crate::reader::ChunkImages;

/// Write background of regions covered by `chunk` (a chunk holds a whole number of regions).
/// `regions` are the missing region files. The chunk image is copied when it is the region,
/// otherwise decoded and cut.
pub fn cache_chunk_regions(
    w: &WorldConfig,
    chunk: &ChunkImages,
    regions: &[(WorldRegionIndex, PathBuf)],
) -> Result<(), CacheRegionBackgroundError> {
    let ppt = w.geo_pixels_per_tile();
    let chunk_origin = Xy(chunk.x as u64 * ppt, chunk.y as u64 * ppt);
    let chunk_size = Xy(chunk.width as u64 * ppt, chunk.height as u64 * ppt);
    let mut image = None;

    for (i, output) in regions {
        let xy: RegionXy = (*i).into_(w);
        let Xy(x, y) = xy.origin_pixels(w);
        // Border regions are smaller when world size isn't a multiple of region size
        let Xy(width, height) = xy.size_pixels(w);

        if Xy(x, y) == chunk_origin && Xy(width, height) == chunk_size {
            oc_utils::image::save_atomic(output, |partial, _| {
                std::fs::copy(&chunk.background, partial)?;
                Ok(())
            })?;
            continue;
        }

        if x + width > chunk_origin.0 + chunk_size.0 || y + height > chunk_origin.1 + chunk_size.1 {
            return Err(CacheRegionBackgroundError::Overflow(i.0));
        }

        let image = match &image {
            Some(image) => image,
            None => image.insert(image::open(&chunk.background)?),
        };
        let region = image.crop_imm(
            (x - chunk_origin.0) as u32,
            (y - chunk_origin.1) as u32,
            width as u32,
            height as u32,
        );
        oc_utils::image::save_atomic(output, |partial, format| {
            region.save_with_format(partial, format)
        })?;
    }

    Ok(())
}

#[derive(Debug, Error)]
pub enum CacheRegionBackgroundError {
    #[error("Io: {0}")]
    Io(#[from] std::io::Error),
    #[error("Image: {0}")]
    Image(#[from] image::error::ImageError),
    #[error("Region {0} overflows its map chunk (chunks must hold a whole number of regions)")]
    Overflow(u64),
}
