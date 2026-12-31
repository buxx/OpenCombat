use std::path::Path;

use image::DynamicImage;
use oc_geo::region::{RegionXy, WorldRegionIndex};
use oc_root::{WcfgInto, WorldConfig};
use oc_utils::d2::Xy;
use thiserror::Error;

pub fn cache_region_background(
    w: &WorldConfig,
    output: &Path,
    image: &DynamicImage,
    i: WorldRegionIndex,
) -> Result<(), CacheRegionBackgroundError> {
    let xy: RegionXy = i.into_(w);
    let Xy(x, y) = xy.origin_pixels(w);
    // Border regions are smaller when world size isn't a multiple of region size
    let Xy(width, height) = xy.size_pixels(w);
    let region = image.crop_imm(x as u32, y as u32, width as u32, height as u32);
    oc_utils::image::save_atomic(output, |partial, format| {
        region.save_with_format(partial, format)
    })?;
    Ok(())
}

#[derive(Debug, Error)]
pub enum CacheRegionBackgroundError {
    #[error("Io: {0}")]
    Io(#[from] std::io::Error),
    #[error("Image: {0}")]
    Image(#[from] image::error::ImageError),
}
