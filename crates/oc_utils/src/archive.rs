use std::path::Path;

/// Write the content of directory `src` into the tar.gz archive `dest`, at the archive root
pub fn tar_gz_dir(src: &Path, dest: &Path) -> std::io::Result<()> {
    tar_gz_dir_except(src, dest, &[])
}

/// Like [`tar_gz_dir`], without `skip` files (paths starting with `src`)
pub fn tar_gz_dir_except(
    src: &Path,
    dest: &Path,
    skip: &[std::path::PathBuf],
) -> std::io::Result<()> {
    let file = std::fs::File::create(dest)?;
    let encoder = flate2::write::GzEncoder::new(file, flate2::Compression::default());
    let mut builder = tar::Builder::new(encoder);
    append_dir(&mut builder, src, Path::new("."), skip)?;
    builder.into_inner()?.finish()?;
    Ok(())
}

fn append_dir<W: std::io::Write>(
    builder: &mut tar::Builder<W>,
    dir: &Path,
    name: &Path,
    skip: &[std::path::PathBuf],
) -> std::io::Result<()> {
    builder.append_dir(name, dir)?;
    let mut entries = std::fs::read_dir(dir)?.collect::<Result<Vec<_>, _>>()?;
    entries.sort_by_key(|entry| entry.file_name());
    for entry in entries {
        let path = entry.path();
        if skip.contains(&path) {
            continue;
        }
        let name = name.join(entry.file_name());
        if path.is_dir() {
            append_dir(builder, &path, &name, skip)?;
        } else {
            builder.append_path_with_name(&path, &name)?;
        }
    }
    Ok(())
}

/// Extract the tar.gz archive `path` into `destination`, then remove `path`
pub fn untar(path: &Path, destination: &Path) -> std::io::Result<()> {
    let file = std::fs::File::open(path)?;
    tracing::info!("Decompress {} to {}", path.display(), destination.display());
    let decoder = flate2::read::GzDecoder::new(file);
    let mut archive = tar::Archive::new(decoder);
    archive.unpack(destination)?;
    std::fs::remove_file(path)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_tar_gz_round_trip() {
        let src = tempfile::tempdir().unwrap();
        std::fs::write(src.path().join("a.txt"), "aaa").unwrap();
        std::fs::create_dir(src.path().join("sub")).unwrap();
        std::fs::write(src.path().join("sub/b.txt"), "bbb").unwrap();
        let work = tempfile::tempdir().unwrap();
        let archive = work.path().join("archive.tar.gz");
        let dest = tempfile::tempdir().unwrap();

        tar_gz_dir(src.path(), &archive).unwrap();
        untar(&archive, dest.path()).unwrap();

        assert_eq!(
            std::fs::read_to_string(dest.path().join("a.txt")).unwrap(),
            "aaa"
        );
        assert_eq!(
            std::fs::read_to_string(dest.path().join("sub/b.txt")).unwrap(),
            "bbb"
        );
        assert!(!archive.exists());
    }

    #[test]
    fn test_tar_gz_skips_files() {
        // Given
        let src = tempfile::tempdir().unwrap();
        std::fs::create_dir(src.path().join("sub")).unwrap();
        std::fs::write(src.path().join("sub/keep.txt"), "keep").unwrap();
        std::fs::write(src.path().join("sub/big.png"), "big").unwrap();
        let work = tempfile::tempdir().unwrap();
        let archive = work.path().join("archive.tar.gz");
        let dest = tempfile::tempdir().unwrap();

        // When
        tar_gz_dir_except(src.path(), &archive, &[src.path().join("sub/big.png")]).unwrap();
        untar(&archive, dest.path()).unwrap();

        // Then
        assert!(dest.path().join("sub/keep.txt").exists());
        assert!(!dest.path().join("sub/big.png").exists());
    }
}
