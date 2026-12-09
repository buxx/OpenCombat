//! Battle data displayed by debug window, refreshed at [`Refresh`] rate while window is open
use std::{fmt::Display, time::Instant};

use bevy::prelude::*;
use oc_geo::{region::RegionXy, tile::TileXy};
use oc_physics::update::bevy::{Position, Region};
use oc_root::{Wcfg, WcfgInto, geo::WorldVec3, y::Y};
use oc_utils::let_some;

use oc_individual::IndividualIndex;
use oc_projectile::ProjectileId;

use crate::{
    entity,
    ingame::{
        camera::{self, region},
        individual::{Status, Suppress},
    },
    states::GameConfig,
    window::ActiveWindow,
    world::World,
};

use super::DebugWindow;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Refresh {
    #[default]
    EachFrame,
    X100ms,
    X1s,
}

impl Refresh {
    fn as_millis(&self) -> u128 {
        match self {
            Refresh::EachFrame => 0,
            Refresh::X100ms => 100,
            Refresh::X1s => 1000,
        }
    }
}

#[derive(Debug, Clone, Copy)]
pub enum ComponentDetails {
    Individual(IndividualIndex),
    Projectile(ProjectileId),
}

#[derive(Debug, Clone)]
pub struct Subject<I: Display> {
    pub i: I,
    pub position: WorldVec3,
    pub region: RegionXy,
    pub infos: Vec<(String, String)>,
    pub details: ComponentDetails,
}

#[derive(Debug, Clone)]
pub struct Cursor {
    pub screen: Vec2,
    pub point: Vec2,
    pub tile: TileXy,
    pub tile_debug: String,
    pub region: RegionXy,
}

#[derive(Resource)]
pub struct DebugSnapshot {
    last: Instant,
    pub regions: Vec<region::Region>,
    pub individuals: Vec<Subject<IndividualIndex>>,
    pub projectiles: Vec<Subject<ProjectileId>>,
    pub cursor: Option<Cursor>,
}

impl Default for DebugSnapshot {
    fn default() -> Self {
        Self {
            last: Instant::now(),
            regions: vec![],
            individuals: vec![],
            projectiles: vec![],
            cursor: None,
        }
    }
}

pub(super) fn plugin(app: &mut App) {
    app.init_resource::<DebugSnapshot>()
        .add_systems(OnEnter(ActiveWindow::Debug), refresh)
        .add_systems(
            Update,
            refresh
                .run_if(in_state(ActiveWindow::Debug))
                .run_if(refresh_due),
        );
}

fn refresh_due(window: Res<DebugWindow>, snapshot: Res<DebugSnapshot>) -> bool {
    snapshot.last.elapsed().as_millis() > window.refresh.as_millis()
}

#[allow(clippy::too_many_arguments)]
fn refresh(
    mut snapshot: ResMut<DebugSnapshot>,
    w: Res<Wcfg>,
    g: Res<GameConfig>,
    camera: Res<camera::State>,
    world: Res<World>,
    individuals: Query<(
        &entity::individual::IndividualIndex,
        &Position,
        &Region,
        &Status,
        &Suppress,
    )>,
    projectiles: Query<(&entity::projectile::ProjectileId, &Position, &Region)>,
    window: Single<&bevy::window::Window>,
    camera_: Single<(&Camera, &GlobalTransform)>,
) {
    let_some!(w = &w.0, return);
    let_some!(g = &g.0, return);

    snapshot.regions = camera.regions.clone().unwrap_or_default();
    snapshot.individuals = individuals
        .iter()
        .map(|(id, position, region, status, suppress)| {
            let tile = world
                .tile_at(w, position.0.into())
                .map(|t| g.mod_.nature(t.nature).name.clone())
                .unwrap_or("?".to_string());
            Subject {
                i: id.0,
                position: position.0,
                region: region.0.into_(w),
                infos: vec![
                    ("Status".to_string(), format!("{:?}", status.0)),
                    ("Suppress".to_string(), format!("{:?}", suppress.0)),
                    ("Tile".to_string(), tile),
                ],
                details: ComponentDetails::Individual(id.0),
            }
        })
        .collect();
    snapshot.projectiles = projectiles
        .iter()
        .map(|(id, position, region)| Subject {
            i: id.0,
            position: position.0,
            region: region.0.into_(w),
            infos: vec![],
            details: ComponentDetails::Projectile(id.0),
        })
        .collect();

    let (camera_, transform) = *camera_;
    if let Some(screen) = window.cursor_position()
        && let Ok(bevyp) = camera_.viewport_to_world_2d(transform, screen)
    {
        let point = Vec2::new(bevyp.x, bevyp.y.to_world_y(w));
        let tile: TileXy = [point.x, point.y].into_(w);
        let tile_debug = world
            .tile(w, tile)
            .map(|t| format!("{t:?}"))
            .unwrap_or_default();
        snapshot.cursor = Some(Cursor {
            screen,
            point,
            tile,
            tile_debug,
            region: tile.into_(w),
        });
    }

    snapshot.last = Instant::now();
}
