use std::path::Path;

/// Write the content of directory `src` into the tar.gz archive `dest`, at the archive root
pub fn tar_gz_dir(src: &Path, dest: &Path) -> std::io::Result<()> {
    let file = std::fs::File::create(dest)?;
    let encoder = flate2::write::GzEncoder::new(file, flate2::Compression::default());
    let mut builder = tar::Builder::new(encoder);
    builder.append_dir_all(".", src)?;
    builder.finish()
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
}
