use std::{io, path::Path};

/// File, in a cache folder, holding the game version which filled it
pub const STAMP_FILE: &str = ".cache_version";
/// Version of the game filling caches
pub const VERSION: &str = env!("CARGO_PKG_VERSION");

/// Create cache folder `dir` if missing, or empty it if not stamped with current game version.
/// Then stamp it. Returns true when an outdated cache was emptied.
pub fn ensure_version(dir: &Path) -> io::Result<bool> {
    if is_stamped_with_current_version(dir) {
        return Ok(false);
    }

    let emptied = empty(dir)?;
    stamp(dir)?;

    Ok(emptied)
}

fn is_stamped_with_current_version(dir: &Path) -> bool {
    std::fs::read_to_string(dir.join(STAMP_FILE)).is_ok_and(|version| version.trim() == VERSION)
}

/// Remove every entry of folder `dir` (if it exists). Returns true when something was removed.
fn empty(dir: &Path) -> io::Result<bool> {
    if !dir.is_dir() {
        return Ok(false);
    }

    let mut removed = false;
    for entry in std::fs::read_dir(dir)? {
        remove(&entry?.path())?;
        removed = true;
    }
    Ok(removed)
}

/// Remove file or folder (recursively) at `path`
fn remove(path: &Path) -> io::Result<()> {
    if path.is_dir() {
        std::fs::remove_dir_all(path)
    } else {
        std::fs::remove_file(path)
    }
}

/// Write current game version in folder `dir` stamp file (creating the folder if missing)
fn stamp(dir: &Path) -> io::Result<()> {
    std::fs::create_dir_all(dir)?;
    std::fs::write(dir.join(STAMP_FILE), VERSION)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn missing_cache_is_created_and_stamped() {
        let dir = tempfile::tempdir().unwrap();
        let cache = dir.path().join("cache");

        assert!(!ensure_version(&cache).unwrap());

        assert_eq!(
            std::fs::read_to_string(cache.join(STAMP_FILE)).unwrap(),
            VERSION
        );
    }

    #[test]
    fn current_cache_is_kept() {
        let dir = tempfile::tempdir().unwrap();
        ensure_version(dir.path()).unwrap();
        std::fs::write(dir.path().join("minimap.png"), "").unwrap();

        assert!(!ensure_version(dir.path()).unwrap());

        assert!(dir.path().join("minimap.png").is_file());
    }

    #[test]
    fn outdated_cache_is_emptied() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join(STAMP_FILE), "0.0.1").unwrap();
        std::fs::create_dir_all(dir.path().join("derived/mods")).unwrap();
        std::fs::write(dir.path().join("derived/mods/outline.png"), "").unwrap();

        assert!(ensure_version(dir.path()).unwrap());

        assert!(!dir.path().join("derived").exists());
        assert_eq!(
            std::fs::read_to_string(dir.path().join(STAMP_FILE)).unwrap(),
            VERSION
        );
    }

    #[test]
    fn unstamped_cache_is_emptied() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("minimap.png"), "").unwrap();

        assert!(ensure_version(dir.path()).unwrap());

        assert!(!dir.path().join("minimap.png").exists());
    }
}
