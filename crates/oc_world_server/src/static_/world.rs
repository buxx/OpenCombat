use axum::extract::Path;
use axum::{extract::State, response::IntoResponse};
use oc_geo::region::WorldRegionIndex;
use oc_root::files::{File, RemoteFile};
use serde::Deserialize;

#[derive(Debug, Deserialize)]
pub struct GetRegionBackgroundPath {
    region: WorldRegionIndex,
}

#[axum::debug_handler]
pub async fn get_region(
    path: Path<GetRegionBackgroundPath>,
    State(state): State<super::State>,
) -> impl IntoResponse {
    let file = File::Region {
        index: path.region.0,
        width: state.state.w.region_width(),
        height: state.state.w.region_height(),
    };
    super::stream(state.files().fs(file)).await
}

#[axum::debug_handler]
pub async fn get_region_sepia(
    path: Path<GetRegionBackgroundPath>,
    State(state): State<super::State>,
) -> impl IntoResponse {
    let file = File::RegionSepia {
        index: path.region.0,
        width: state.state.w.region_width(),
        height: state.state.w.region_height(),
    };
    super::stream(state.files().fs(file)).await
}

#[axum::debug_handler]
pub async fn get_minimap_sepia(State(state): State<super::State>) -> impl IntoResponse {
    super::stream(state.files().fs(File::MinimapSepia)).await
}

/// Files a network client downloads, with their size (see [`RemoteFile`])
#[axum::debug_handler]
pub async fn get_files(State(state): State<super::State>) -> impl IntoResponse {
    let w = &state.state.w;
    let (width, height) = (w.region_width(), w.region_height());
    let interiors: Vec<u32> = state.world().interiors.iter().map(|i| i.id).collect();
    let files = [File::ModArchive, File::WorldArchive, File::MinimapSepia]
        .into_iter()
        .chain((0..w.regions_count()).flat_map(|index| {
            [
                File::Region {
                    index,
                    width,
                    height,
                },
                File::RegionSepia {
                    index,
                    width,
                    height,
                },
            ]
        }))
        .chain(interiors.into_iter().map(File::Interior));

    let files_ = state.files();
    let mut remote_files = vec![];
    for file in files {
        let path = files_.fs(file);
        match tokio::fs::metadata(&path).await {
            Ok(metadata) => remote_files.push(RemoteFile {
                file,
                size: metadata.len(),
            }),
            Err(error) => {
                tracing::error!("Can't read static file {}: {error}", path.display());
                return axum::http::StatusCode::INTERNAL_SERVER_ERROR.into_response();
            }
        }
    }

    match serde_json::to_string(&remote_files) {
        Ok(json) => (
            [(axum::http::header::CONTENT_TYPE, "application/json")],
            json,
        )
            .into_response(),
        Err(error) => {
            tracing::error!("Can't serialize files list: {error}");
            axum::http::StatusCode::INTERNAL_SERVER_ERROR.into_response()
        }
    }
}

#[derive(Debug, Deserialize)]
pub struct GetInteriorPath {
    interior: u32,
}

#[axum::debug_handler]
pub async fn get_interior(
    path: Path<GetInteriorPath>,
    State(state): State<super::State>,
) -> impl IntoResponse {
    super::stream(state.files().fs(File::Interior(path.interior))).await
}

#[axum::debug_handler]
pub async fn get(State(state): State<super::State>) -> impl IntoResponse {
    super::stream(state.files().fs(File::WorldArchive)).await
}
