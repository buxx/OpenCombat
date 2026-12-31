use std::{
    io::{Read, Write},
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, AtomicU64, Ordering},
        mpsc::{Receiver, channel},
    },
};

use crate::states::GuiFiles;
use bevy::{app::AppExit, prelude::*};
use bevy_egui::{EguiContexts, EguiPrimaryContextPass, egui};
use oc_root::files::{self, File, Files, RemoteFile};
use oc_utils::{archive::untar, let_some};

use crate::{
    config::Config,
    http_to_file, ingame,
    sprites::decor::DecorSprites,
    states::{AppState, GameConfig, PointerIn},
    window::widgets,
    world::World,
};

type Error = Box<dyn std::error::Error + Send + Sync>;

#[derive(Event)]
pub struct Downloaded;

/// Map files preparation: listed, confirmed by the player, then downloaded in background (network
/// client), or made in place (embedded and relay clients)
#[derive(Resource, Default)]
enum Download {
    #[default]
    Idle,
    /// Missing files being listed (network) or made in place
    Listing(Mutex<Receiver<Result<Vec<RemoteFile>, String>>>),
    /// Missing files, waiting for player confirmation
    Confirm(Vec<RemoteFile>),
    Running(Arc<Progress>),
    Failed(String),
    /// All files are there
    Done,
}

#[derive(Default)]
struct Progress {
    /// Bytes to download
    total: u64,
    done: AtomicU64,
    current: Mutex<String>,
    stop: AtomicBool,
    result: Mutex<Option<Result<(), String>>>,
}

pub struct DownloadingPlugin;

impl Plugin for DownloadingPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<Download>()
            .add_observer(on_downloaded)
            .add_systems(OnEnter(AppState::Downloading), start)
            .add_systems(
                Update,
                (
                    poll,
                    finish.run_if(|d: Res<Download>| matches!(*d, Download::Done)),
                )
                    .chain()
                    .run_if(in_state(AppState::Downloading)),
            )
            .add_systems(
                EguiPrimaryContextPass,
                show.run_if(in_state(AppState::Downloading)),
            );
    }
}

/// List missing files (network client), or make derived files in place, in background
fn start(mut download: ResMut<Download>, g: Res<GameConfig>, files: Res<GuiFiles>) {
    let_some!(g = &g.0, return);
    let_some!(files = &files.0, return);
    let (g, files) = (g.clone(), files.clone());
    let (tx, rx) = channel();

    std::thread::spawn(move || {
        let result = match files.remote_files_url() {
            Some(url) => missing_files(&files, &url),
            None => make_derived_files(&files, &g).map(|_| vec![]),
        };
        let _ = tx.send(result.map_err(|e| e.to_string()));
    });

    *download = Download::Listing(Mutex::new(rx));
}

fn missing_files(files: &Files, url: &str) -> Result<Vec<RemoteFile>, Error> {
    tracing::info!("List files to download ({url})");
    let response = reqwest::blocking::get(url)?.error_for_status()?;
    let remote_files: Vec<RemoteFile> = serde_json::from_reader(response)?;
    Ok(remote_files
        .into_iter()
        .filter(|remote| {
            files
                .sync(remote.file)
                .is_some_and(|(_, target)| !target.exists())
        })
        .collect())
}

/// Embedded and relay clients use map sources in place: make derived files from them
fn make_derived_files(files: &Files, g: &oc_network::GameConfig) -> Result<(), Error> {
    let map = oc_world::reader::MapReader::new(&files.world_dir())?;
    oc_world::load::WorldLoader::new(
        g.w.clone(),
        g.mod_.clone(),
        files.world_dir(),
        files.roots().clone(),
    )
    .cache_derived(&map, files)?;
    Ok(())
}

fn poll(mut download: ResMut<Download>, config: Res<Config>, files: Res<GuiFiles>) {
    let next = match &*download {
        Download::Listing(rx) => match rx.lock().map(|rx| rx.try_recv()) {
            Ok(Ok(Ok(missing))) if missing.is_empty() => Download::Done,
            Ok(Ok(Ok(missing))) => match (config.0.accept_download, &files.0) {
                (true, Some(files)) => Download::Running(run(files.clone(), missing)),
                _ => Download::Confirm(missing),
            },
            Ok(Ok(Err(error))) => Download::Failed(error),
            _ => return,
        },
        Download::Running(progress) => match progress.result.lock().map(|r| r.clone()) {
            Ok(Some(Ok(()))) => Download::Done,
            Ok(Some(Err(error))) => Download::Failed(error),
            _ => return,
        },
        _ => return,
    };
    *download = next;
}

fn run(files: Files, missing: Vec<RemoteFile>) -> Arc<Progress> {
    let progress = Arc::new(Progress {
        total: missing.iter().map(|f| f.size).sum(),
        ..Default::default()
    });

    std::thread::spawn({
        let progress = progress.clone();
        move || {
            let result = missing
                .iter()
                .try_for_each(|remote| download_file(&files, remote.file, &progress));
            if let Ok(mut result_) = progress.result.lock() {
                *result_ = Some(result.map_err(|e| e.to_string()));
            }
        }
    });

    progress
}

/// Download `file`, written aside then renamed (an interrupted download is downloaded again)
fn download_file(files: &Files, file: File, progress: &Progress) -> Result<(), Error> {
    let_some!((sync, target) = files.sync(file), return Ok(()));
    if let Ok(mut current) = progress.current.lock() {
        *current = file.to_string();
    }
    tracing::info!("Download {file}");

    let mut partial = target.clone().into_os_string();
    partial.push(".part");
    let partial = std::path::PathBuf::from(partial);
    if partial.is_dir() {
        std::fs::remove_dir_all(&partial)?;
    } else if partial.exists() {
        std::fs::remove_file(&partial)?;
    }

    let download = |url: &str, path: &std::path::Path| -> Result<(), Error> {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        let mut response = reqwest::blocking::get(url)?.error_for_status()?;
        let mut output = std::fs::File::create(path)?;
        let mut buffer = vec![0; 64 * 1024];
        loop {
            if progress.stop.load(Ordering::Relaxed) {
                return Err("Download stopped".into());
            }
            let read = response.read(&mut buffer)?;
            if read == 0 {
                return Ok(());
            }
            output.write_all(&buffer[..read])?;
            progress.done.fetch_add(read as u64, Ordering::Relaxed);
        }
    };

    match sync {
        files::Sync::DirectDownload(url) => download(&url, &partial)?,
        files::Sync::ArchiveDownload(url) => {
            let (_, path) = tempfile::NamedTempFile::new()?.keep()?;
            download(&url, &path)?;
            std::fs::create_dir_all(&partial)?;
            untar(&path, &partial)?;
        }
    }

    if let Some(parent) = target.parent() {
        std::fs::create_dir_all(parent)?;
    }
    std::fs::rename(&partial, &target)?;
    Ok(())
}

fn megabytes(bytes: u64) -> String {
    format!("{:.1} MB", bytes as f64 / 1_000_000.)
}

fn show(
    mut contexts: EguiContexts,
    mut commands: Commands,
    mut download: ResMut<Download>,
    files: Res<GuiFiles>,
) -> Result {
    let ctx = contexts.ctx_mut()?;
    let mut next = None;

    widgets::centered(ctx, "Map").show(ctx, |ui| match &*download {
        Download::Idle | Download::Listing(_) | Download::Done => {
            ui.horizontal(|ui| {
                ui.spinner();
                ui.label("Preparing map files ...");
            });
        }
        Download::Confirm(missing) => {
            let total: u64 = missing.iter().map(|f| f.size).sum();
            ui.label("The battle map must be downloaded from the server.");
            ui.label(format!("Disk space used: about {}", megabytes(total)));
            ui.horizontal(|ui| {
                if ui.button("Download").clicked()
                    && let Some(files) = &files.0
                {
                    next = Some(Download::Running(run(files.clone(), missing.clone())));
                }
                if ui.button("Cancel").clicked() {
                    commands.write_message(AppExit::Success);
                }
            });
        }
        Download::Running(progress) => {
            let done = progress.done.load(Ordering::Relaxed);
            let ratio = done as f32 / progress.total.max(1) as f32;
            ui.label("Downloading the battle map ...");
            ui.add(egui::ProgressBar::new(ratio).show_percentage());
            let current = progress
                .current
                .lock()
                .map(|c| c.clone())
                .unwrap_or_default();
            ui.label(format!(
                "{} / {} ({current})",
                megabytes(done),
                megabytes(progress.total)
            ));
            if ui.button("Stop").clicked() {
                progress.stop.store(true, Ordering::Relaxed);
                commands.write_message(AppExit::Success);
            }
        }
        Download::Failed(error) => {
            ui.label(format!("Map files preparation failed: {error}"));
            if ui.button("Close").clicked() {
                commands.write_message(AppExit::error());
            }
        }
    });

    if let Some(next) = next {
        *download = next;
    }
    Ok(())
}

/// All map files are there: load what the battle needs from them
#[allow(clippy::too_many_arguments)]
fn finish(
    mut commands: Commands,
    mut download: ResMut<Download>,
    g: Res<GameConfig>,
    files: Res<GuiFiles>,
    mut world_: ResMut<World>,
    assets: Res<AssetServer>,
    mut meshes: ResMut<Assets<Mesh>>,
    mut materials: ResMut<Assets<ColorMaterial>>,
    mut atlas_layouts: ResMut<Assets<TextureAtlasLayout>>,
) -> Result<(), BevyError> {
    let_some!(g = &g.0, return Ok(()));
    let_some!(files = &files.0, return Ok(()));
    *download = Download::Idle;

    let map = oc_world::reader::MapReader::new(&files.world_dir())?;
    // Their sprites are spawned with their region (see `ingame::interior`)
    world_.interiors = map.interiors()?;

    for spawn_zone in map.spawn_zones()? {
        // TODO: when quit ingame state, must despawn
        ingame::spawn::spawn_zone(&mut commands, &mut meshes, &mut materials, &g.w, spawn_zone);
    }

    // FIXME: check tile size
    let terrain = oc_world::terrain::Terrain::load(&files.terrain_tsx(), g.w.clone(), &g.mod_)?;
    tracing::trace!(name="downloading-terrain", terrain=?terrain);
    world_.terrain = Some(terrain); // TODO

    let decor_tileset = oc_world::decor::DecorTileset::load(&files.decor_tsx())?;
    commands.insert_resource(DecorSprites::init(
        &files.decor_png(),
        decor_tileset,
        &assets,
        &mut atlas_layouts,
    ));

    commands.trigger(Downloaded);

    Ok(())
}

pub fn ensure_file(files: &Files, file: File) -> Result<(), Error> {
    let Some((sync, target)) = files.sync(file) else {
        tracing::info!("Use local {file}");
        return Ok(());
    };

    if target.exists() {
        tracing::debug!("File {} already exists", target.display());
        return Ok(());
    }

    tracing::info!("Download {file}");
    tracing::debug!("Ensure file with sync {sync} ({})", target.display());

    let mut partial = target.clone().into_os_string();
    partial.push(".part");
    let partial = std::path::PathBuf::from(partial);
    if partial.is_dir() {
        std::fs::remove_dir_all(&partial)?;
    } else if partial.exists() {
        std::fs::remove_file(&partial)?;
    }

    match sync {
        files::Sync::DirectDownload(url) => {
            tracing::debug!("Direct download from {url}");
            http_to_file!(url, &partial);
        }
        files::Sync::ArchiveDownload(url) => {
            tracing::debug!("Download archive from {url}");
            let (_, path) = tempfile::NamedTempFile::new()?.keep()?;
            http_to_file!(url, &path);
            std::fs::create_dir_all(&partial)?;
            untar(&path, &partial)?;
        }
    }

    if let Some(parent) = target.parent() {
        std::fs::create_dir_all(parent)?;
    }
    std::fs::rename(&partial, &target)?;

    Ok(())
}

fn on_downloaded(
    _: On<Downloaded>,
    mut app_state: ResMut<NextState<AppState>>,
    mut pointer: ResMut<NextState<PointerIn>>,
) {
    tracing::info!("Download finished");
    tracing::debug!("Entering 'Ingame' state");
    *app_state = NextState::Pending(AppState::InGame);
    *pointer = NextState::Pending(PointerIn::Battle)
}
