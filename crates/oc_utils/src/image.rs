use std::fs::File;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use image::{ImageFormat, ImageResult};

// Warning: partially AI generated
pub fn get_png_dimensions(path: &PathBuf) -> Result<(u32, u32), Box<dyn std::error::Error>> {
    let mut file = File::open(path)?;
    let mut buf = [0u8; 24];
    file.read_exact(&mut buf)?;

    // PNG signature is 8 bytes, IHDR chunk follows
    // Width is at bytes 16-19, height at bytes 20-23
    if &buf[0..8] != b"\x89PNG\r\n\x1a\n" {
        return Err("File is not a valid PNG file".into());
    }

    let width = u32::from_be_bytes([buf[16], buf[17], buf[18], buf[19]]);
    let height = u32::from_be_bytes([buf[20], buf[21], buf[22], buf[23]]);

    Ok((width, height))
}

/// Write an image file at `target` with `write` (called with a temporary path and the format of
/// `target` extension), atomically: it is written aside in a file unique to this process and call,
/// then renamed. Concurrent writers of the same file (like processes sharing a cache) never remove
/// or rename each other's partial file, and readers never see a truncated one.
pub fn save_atomic(
    target: &Path,
    write: impl FnOnce(&Path, ImageFormat) -> ImageResult<()>,
) -> ImageResult<()> {
    static COUNTER: AtomicU64 = AtomicU64::new(0);

    let format = ImageFormat::from_path(target)?;
    let mut partial = target.as_os_str().to_owned();
    let unique = COUNTER.fetch_add(1, Ordering::Relaxed);
    partial.push(format!(".{}.{unique}.part", std::process::id()));
    let partial = PathBuf::from(partial);

    let result = write(&partial, format)
        .and_then(|_| std::fs::rename(&partial, target).map_err(image::ImageError::IoError));
    if result.is_err() {
        let _ = std::fs::remove_file(&partial);
    }
    result
}

#[cfg(test)]
mod tests {
    use image::RgbaImage;

    use super::*;

    #[test]
    fn save_atomic_writes_target_and_no_partial_file() {
        let dir = tempfile::tempdir().unwrap();
        let target = dir.path().join("region.png");

        save_atomic(&target, |path, format| {
            RgbaImage::new(2, 3).save_with_format(path, format)
        })
        .unwrap();

        assert_eq!(image::open(&target).unwrap().width(), 2);
        assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 1);
    }

    #[test]
    fn save_atomic_concurrent_writers_of_same_target_all_succeed() {
        let dir = tempfile::tempdir().unwrap();
        let target = dir.path().join("region.png");

        std::thread::scope(|scope| {
            let writers: Vec<_> = (0..8)
                .map(|_| {
                    scope.spawn(|| {
                        save_atomic(&target, |path, format| {
                            RgbaImage::new(64, 64).save_with_format(path, format)
                        })
                    })
                })
                .collect();
            for writer in writers {
                writer.join().unwrap().unwrap();
            }
        });

        assert_eq!(image::open(&target).unwrap().width(), 64);
        assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 1);
    }

    #[test]
    fn save_atomic_failed_write_leaves_nothing() {
        let dir = tempfile::tempdir().unwrap();
        let target = dir.path().join("region.png");

        let result = save_atomic(&target, |_, _| {
            Err(image::ImageError::IoError(std::io::Error::other("boom")))
        });

        assert!(result.is_err());
        assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 0);
    }
}
