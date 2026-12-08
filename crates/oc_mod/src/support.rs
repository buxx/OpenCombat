use std::{collections::HashSet, path::Path};

use oc_root::physics::{Meters, Seconds};
use thiserror::Error;

pub const SUPPORT_RON: &str = "support.ron";

use crate::{indexed::ArchivedDebug, indexed::read_ron, shell::ShellIndex};

#[oc_derive::archivable(serde)]
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Support<S: ArchivedDebug = ShellIndex> {
    pub name: String,
    pub shell: S,
    pub series: u32,
    pub shells_by_serie: u32,
    pub radius: Meters,
    /// Time between the request and the first shell
    pub prepare: Seconds,
    /// Time between two series of shells
    pub serie_interval: Seconds,
    /// Time between two shells of a serie
    pub shell_interval: Seconds,
    /// Time before this support can be requested again
    pub between_wait: Seconds,
}

pub type SupportRaw = Support<String>;

pub fn load(path: &Path) -> Result<Vec<SupportRaw>, Error> {
    let supports: Vec<SupportRaw> = read_ron::<_, Error>(path, SUPPORT_RON)?;

    let mut names = HashSet::new();
    if let Some(support) = supports.iter().find(|s| !names.insert(s.name.as_str())) {
        return Err(Error::DuplicateName(support.name.clone()));
    }

    Ok(supports)
}

#[derive(Debug, Error)]
pub enum Error {
    #[error(transparent)]
    File(#[from] oc_root::format::FileError),
    #[error("Duplicate support name: {0}")]
    DuplicateName(String),
}
