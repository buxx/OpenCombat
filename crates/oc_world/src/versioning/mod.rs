use std::path::Path;

use oc_root::format::{FileError, decode, encode};

use crate::snapshot::State;

#[cfg(test)]
mod fixtures;

pub const MAGIC: &[u8; 4] = b"OCWS";
/// Current version of the world state file. Increment it each time [`State`] layout changes.
pub const VERSION: u8 = 2;
/// Legacy (header less) files version
const LEGACY_VERSION: u8 = 0;

#[derive(Debug, thiserror::Error)]
pub enum StateFileError {
    #[error(transparent)]
    File(#[from] FileError),
    #[error("World state '{path}' version {found} is incompatible (expected {VERSION})")]
    Incompatible { path: String, found: u8 },
}

/// Write `state` with its version header at `path`
pub fn write(state: &State, path: &Path) -> Result<(), FileError> {
    let bytes = encode(state).map_err(|e| FileError::format(path, e))?;
    std::fs::write(path, with_header(&bytes)).map_err(|e| FileError::io(path, e))
}

/// Read world state at `path` (current or compatible version)
pub fn read(path: &Path) -> Result<State, StateFileError> {
    read_versioned(path).map(|(state, _)| state)
}

// FIXME BS NOW: new workflow when breakchanges in file format ?
/// Rewrite world state at `path` in current version when saved with an older compatible one.
/// Returns the original version when upgraded.
pub fn upgrade(path: &Path) -> Result<Option<u8>, StateFileError> {
    let (state, version) = read_versioned(path)?;
    if version == VERSION {
        return Ok(None);
    }

    replace_by_upgraded(path, &state)?;

    Ok(Some(version))
}

/// `bytes` (encoded state) prefixed with the current version header
fn with_header(bytes: &[u8]) -> Vec<u8> {
    let mut content = Vec::with_capacity(MAGIC.len() + 1 + bytes.len());
    content.extend_from_slice(MAGIC);
    content.push(VERSION);
    content.extend_from_slice(bytes);
    content
}

/// World state at `path` (converted to the current version) and the version of the file
fn read_versioned(path: &Path) -> Result<(State, u8), StateFileError> {
    let content = std::fs::read(path).map_err(|e| FileError::io(path, e))?;
    let (version, bytes) = split_header(path, &content)?;
    let state = decode_version(path, version, bytes)?;
    Ok((state, version))
}

/// Version and encoded state of file `content` (at `path`)
fn split_header<'a>(path: &Path, content: &'a [u8]) -> Result<(u8, &'a [u8]), FileError> {
    match content.strip_prefix(MAGIC.as_slice()) {
        Some([version, bytes @ ..]) => Ok((*version, bytes)),
        Some([]) => Err(FileError::format(path, "Missing version")),
        None => Ok((LEGACY_VERSION, content)),
    }
}

/// Current state from `bytes` encoded in `version` (file at `path`)
fn decode_version(path: &Path, version: u8, bytes: &[u8]) -> Result<State, StateFileError> {
    let state = match version {
        // Same layout as current one
        0..=2 => decode::<State>(bytes),
        _ => {
            return Err(StateFileError::Incompatible {
                path: path.display().to_string(),
                found: version,
            });
        }
    };
    state.map_err(|e| FileError::format(path, e).into())
}

/// Replace file at `path` by `state` in current version. Written aside then renamed: the
/// original stays intact if writing fails.
fn replace_by_upgraded(path: &Path, state: &State) -> Result<(), FileError> {
    let upgraded = path.with_extension("ocws.upgrade");
    write(state, &upgraded)?;
    std::fs::rename(&upgraded, path).map_err(|e| FileError::io(path, e))
}

#[cfg(test)]
mod tests {
    use oc_root::side::BySide;

    use super::*;
    use crate::{flag::Flags, spawn::SpawnZoneName};

    fn state() -> State {
        State::new(
            vec![],
            vec![],
            vec![],
            vec![],
            BySide::new(vec![SpawnZoneName("A1".into())], vec![]),
            vec![],
            Flags::default(),
        )
    }

    #[test]
    fn written_state_is_read() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("world.ocws");

        write(&state(), &path).unwrap();

        let read = read(&path).unwrap();
        assert_eq!(read.spawns.a, vec![SpawnZoneName("A1".into())]);
    }

    #[test]
    fn legacy_state_is_read() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("world.ocws");
        std::fs::write(&path, encode(&state()).unwrap()).unwrap();

        let read = read(&path).unwrap();
        assert_eq!(read.spawns.a, vec![SpawnZoneName("A1".into())]);
    }

    #[test]
    fn newer_state_is_incompatible() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("world.ocws");
        let mut content = MAGIC.to_vec();
        content.push(VERSION + 1);
        content.extend_from_slice(&encode(&state()).unwrap());
        std::fs::write(&path, content).unwrap();

        assert!(matches!(
            read(&path),
            Err(StateFileError::Incompatible { found, .. }) if found == VERSION + 1
        ));
    }
}
