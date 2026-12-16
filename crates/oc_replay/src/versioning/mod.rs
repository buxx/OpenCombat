use std::{io::Read, path::Path};

use crate::{Error, Reader, Writer, read_array, read_str};

#[cfg(test)]
mod fixtures;

pub const MAGIC: &[u8; 5] = b"OCREC";
/// Current version of the record file
pub const VERSION: u8 = 6;
/// Oldest version whose frames can be decoded with current messages layout
pub const OLDEST_READABLE_VERSION: u8 = 4;
/// Version of the game writing records
pub const GAME_VERSION: &str = env!("CARGO_PKG_VERSION");

/// Fail if record file `version` can't be read
pub fn check(version: u8) -> Result<(), Error> {
    if (OLDEST_READABLE_VERSION..=VERSION).contains(&version) {
        Ok(())
    } else {
        Err(Error::UnsupportedVersion(version))
    }
}

/// Game version which recorded (`None` when unknown, like for records older than version 5)
pub fn read_game_version(version: u8, file: &mut impl Read) -> Result<Option<String>, Error> {
    match version {
        ..5 => Ok(None),
        // Same header end as current one
        5..=6 => read_str(file).map(|version| Some(version).filter(|v| !v.is_empty())),
        _ => Err(Error::UnsupportedVersion(version)),
    }
}

/// Version of record file at `path`
pub fn file_version(path: &Path) -> Result<u8, Error> {
    read_version(&mut std::fs::File::open(path)?)
}

/// Version of the record `file` (read from its start)
pub fn read_version(file: &mut impl Read) -> Result<u8, Error> {
    let magic = read_array::<5>(file)?;
    if &magic != MAGIC {
        return Err(Error::NotARecord);
    }
    Ok(read_array::<1>(file)?[0])
}

// FIXME BS NOW: when breakchange in file format, must add convert code
/// Rewrite record at `path` in current version when recorded with an older readable one.
/// Returns the original version when upgraded.
pub fn upgrade(path: &Path) -> Result<Option<u8>, Error> {
    let version = file_version(path)?;
    check(version)?;
    if version == VERSION {
        return Ok(None);
    }

    replace_by_upgraded(path)?;

    Ok(Some(version))
}

/// Replace record at `path` by its current version. Written aside then renamed: the original
/// stays intact if writing fails.
fn replace_by_upgraded(path: &Path) -> Result<(), Error> {
    let upgraded = path.with_extension("ocrec.upgrade");
    copy_in_current_version(path, &upgraded)?;
    std::fs::rename(&upgraded, path)?;
    Ok(())
}

/// Write record at `source` (header and frames) in current version at `destination`
fn copy_in_current_version(source: &Path, destination: &Path) -> Result<(), Error> {
    let reader = Reader::open(source)?;
    let mut writer = Writer::create(destination, reader.header())?;
    for frame in reader {
        let frame = frame?;
        writer.write(frame.elapsed, &frame.message)?;
    }
    writer.flush()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn readable_versions() {
        assert!(check(OLDEST_READABLE_VERSION - 1).is_err());
        assert!(check(OLDEST_READABLE_VERSION).is_ok());
        assert!(check(VERSION).is_ok());
        assert!(check(VERSION + 1).is_err());
    }
}
