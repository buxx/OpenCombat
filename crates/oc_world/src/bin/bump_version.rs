use std::{
    fs,
    path::{Path, PathBuf},
    process::ExitCode,
};

use anyhow::{Context, Result};
use clap::{Parser, Subcommand};
use oc_mod::{MOD_RON, Mod};
use oc_root::format::{read_ron, read_toml, write_ron, write_toml};
use oc_world::meta::Meta;

const META_TOML: &str = "meta.toml";

/// Increment version of given file, returning old and new versions
type Bump = fn(&Path) -> Result<(u32, u32)>;

#[derive(Parser, Debug)]
#[command(version, about = "Increment map or mod versions", long_about = None)]
struct Args {
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand, Debug)]
enum Command {
    /// Increment `revision` of every map (meta.toml) found recursively in given folder
    Map {
        /// Map folder or any parent folder
        folder: PathBuf,
    },
    /// Increment `version` of every mod (mod.ron) found recursively in given folder
    Mod {
        /// Mod folder or any parent folder
        folder: PathBuf,
    },
}

fn main() -> ExitCode {
    let (folder, file_name, bump): (_, _, Bump) = match Args::parse().command {
        Command::Map { folder } => (folder, META_TOML, bump_map),
        Command::Mod { folder } => (folder, MOD_RON, bump_mod),
    };

    let result = find_files(&folder, file_name).and_then(|files| {
        for file in &files {
            let (old, new) = bump(file).with_context(|| format!("Bump {}", file.display()))?;
            println!("{}: {old} -> {new}", file.display());
        }
        Ok(files.len())
    });

    match result {
        Ok(0) => {
            eprintln!("No {file_name} found in {}", folder.display());
            ExitCode::FAILURE
        }
        Ok(_) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("Error: {error:#}");
            ExitCode::FAILURE
        }
    }
}

fn bump_map(path: &Path) -> Result<(u32, u32)> {
    let mut meta: Meta = read_toml(path)?;
    let old = meta.revision;
    meta.revision += 1;
    write_toml(path, &meta)?;
    Ok((old, meta.revision))
}

fn bump_mod(path: &Path) -> Result<(u32, u32)> {
    let mut mod_: Mod = read_ron(path)?;
    let old = mod_.version();
    mod_.set_version(old + 1);
    write_ron(path, &mod_)?;
    Ok((old, mod_.version()))
}

/// Files named `file_name` in `folder` and its sub folders (sorted)
fn find_files(folder: &Path, file_name: &str) -> Result<Vec<PathBuf>> {
    let mut files = vec![];
    let mut folders = vec![folder.to_path_buf()];

    while let Some(folder) = folders.pop() {
        for entry in fs::read_dir(&folder).with_context(|| format!("Read {}", folder.display()))? {
            let path = entry?.path();
            if path.is_dir() {
                folders.push(path);
            } else if path.file_name().is_some_and(|name| name == file_name) {
                files.push(path);
            }
        }
    }

    files.sort();
    Ok(files)
}
