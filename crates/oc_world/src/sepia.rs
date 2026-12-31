//! Sepia version of map images (region backgrounds and minimap), used by the height view

use std::path::Path;

use image::{ImageFormat, RgbaImage};

/// Sepia tint applied to the grayscale background
const SEPIA: [f32; 3] = [1.07, 0.88, 0.66];

/// Write the sepia version of `source` to `target`, unless `target` is already up to date
pub fn ensure(source: &Path, target: &Path) -> Result<(), image::ImageError> {
    if is_fresh(source, target) {
        tracing::debug!("Sepia {} already exists", target.display());
        return Ok(());
    }

    tracing::debug!("Make sepia {}", target.display());
    let mut rgba = image::open(source)?.into_rgba8();
    sepia(&mut rgba);

    if let Some(parent) = target.parent() {
        std::fs::create_dir_all(parent)?;
    }
    // Written aside then renamed: an interrupted write never leaves a truncated cache file, and
    // concurrent games sharing the cache (like parallel e2e tests) don't collide
    oc_utils::image::save_atomic(target, |partial, _| {
        rgba.save_with_format(partial, ImageFormat::Png)
    })
}

/// `target` exists and is not older than `source` (a remade region remakes its sepia)
fn is_fresh(source: &Path, target: &Path) -> bool {
    let modified = |path: &Path| std::fs::metadata(path).and_then(|m| m.modified());
    match (modified(source), modified(target)) {
        (Ok(source), Ok(target)) => target >= source,
        _ => false,
    }
}

/// Turn pixels to grayscale, then tint them with [`SEPIA`] (alpha kept)
fn sepia(rgba: &mut RgbaImage) {
    for pixel in rgba.pixels_mut() {
        let [r, g, b, _] = pixel.0.map(f32::from);
        let gray = 0.299 * r + 0.587 * g + 0.114 * b;
        for (channel, tint) in pixel.0.iter_mut().zip(SEPIA) {
            *channel = (gray * tint).round().min(255.) as u8;
        }
    }
}

#[cfg(test)]
mod tests {
    use image::Rgba;

    use super::*;

    #[test]
    fn sepia_ignores_hue_and_keeps_alpha() {
        // Given: two colors of same luminance (gray 100)
        let mut rgba = RgbaImage::new(2, 1);
        rgba.put_pixel(0, 0, Rgba([100, 100, 100, 255]));
        rgba.put_pixel(1, 0, Rgba([0, 170, 4, 128]));

        // When
        sepia(&mut rgba);

        // Then
        let [gray, green] = [rgba.get_pixel(0, 0), rgba.get_pixel(1, 0)];
        assert_eq!(gray.0, [107, 88, 66, 255]);
        assert_eq!(green.0[..3], gray.0[..3]);
        assert_eq!(green.0[3], 128);
    }

    #[test]
    fn sepia_saturates_bright_pixels() {
        // Given
        let mut rgba = RgbaImage::from_pixel(1, 1, Rgba([255, 255, 255, 255]));

        // When
        sepia(&mut rgba);

        // Then
        assert_eq!(rgba.get_pixel(0, 0).0, [255, 224, 168, 255]);
    }

    #[test]
    fn ensure_writes_once_then_remakes_when_source_changes() {
        // Given
        let dir = tempfile::tempdir().unwrap();
        let (source, target) = (dir.path().join("r.png"), dir.path().join("s.png"));
        RgbaImage::from_pixel(1, 1, Rgba([100, 100, 100, 255]))
            .save(&source)
            .unwrap();

        // When
        ensure(&source, &target).unwrap();

        // Then
        let pixel = |path: &Path| image::open(path).unwrap().into_rgba8().get_pixel(0, 0).0;
        assert_eq!(pixel(&target), [107, 88, 66, 255]);
        assert!(!dir.path().join("s.png.part").exists());

        // When: cache is up to date, it is kept as is
        RgbaImage::from_pixel(1, 1, Rgba([1, 2, 3, 255]))
            .save(&target)
            .unwrap();
        ensure(&source, &target).unwrap();

        // Then
        assert_eq!(pixel(&target), [1, 2, 3, 255]);

        // When: source is newer, cache is remade
        let later = std::fs::metadata(&target).unwrap().modified().unwrap()
            + std::time::Duration::from_secs(10);
        std::fs::File::options()
            .write(true)
            .open(&source)
            .unwrap()
            .set_modified(later)
            .unwrap();
        ensure(&source, &target).unwrap();

        // Then
        assert_eq!(pixel(&target), [107, 88, 66, 255]);
    }
}
