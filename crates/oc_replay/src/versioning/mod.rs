use std::{io::Read, path::Path};

use crate::{Error, read_array};

pub const MAGIC: &[u8; 5] = b"OCREC";
/// Current version of the record file. Increment it each time header or messages layout changes:
/// records of other versions are refused (there is no migration).
pub const VERSION: u8 = 7;
/// Version of the game writing records
pub const GAME_VERSION: &str = env!("CARGO_PKG_VERSION");

/// Fail if record file `version` can't be read (only current version is readable)
pub fn check(version: u8) -> Result<(), Error> {
    if version == VERSION {
        Ok(())
    } else {
        Err(Error::UnsupportedVersion(version))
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_current_version_is_readable() {
        assert!(check(VERSION - 1).is_err());
        assert!(check(VERSION).is_ok());
        assert!(check(VERSION + 1).is_err());
    }
}
