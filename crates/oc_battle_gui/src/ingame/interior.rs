use bevy::{prelude::*, sprite::Anchor};
use oc_geo::region::WorldRegionIndex;
use oc_physics::update::bevy::{Position, Region};
use oc_root::{
    WcfgInto, WorldConfig,
    files::{File, Files},
    geo::{ScreenVec2, WorldVec2},
};
use oc_utils::{every, let_some, polygon::Polygon};
use oc_world::interior::Interior;

use crate::{
    entity::individual::Side,
    ingame::{
        draw::Z_INTERIOR,
        individual::Status,
        region::{ForgottenRegion, ListeningRegion},
    },
    network,
    states::{AppState, GameConfig, GuiFiles},
    world::World,
};

pub struct InteriorPlugin;

impl Plugin for InteriorPlugin {
    fn build(&self, app: &mut App) {
        app.add_systems(
            Update,
            update_interiors_visibility.run_if(in_state(AppState::InGame)),
        )
        .add_observer(on_listening_region)
        .add_observer(on_forgotten_region);
    }
}

/// Region of an interior: the one of its image top left corner
fn region(interior: &Interior, w: &WorldConfig) -> Option<WorldRegionIndex> {
    let tile = oc_geo::tile::TileXy::try_from_pixels(interior.start, w)?;
    Some(tile.into_(w))
}

/// Interiors sprites (and their images) are loaded only for listened regions
fn on_listening_region(
    region_: On<ListeningRegion>,
    mut commands: Commands,
    g: Res<GameConfig>,
    files: Res<GuiFiles>,
    world: Res<World>,
    assets: Res<AssetServer>,
) {
    let_some!(g = &g.0, return);
    let_some!(files = &files.0, return);
    for interior in &world.interiors {
        if region(interior, &g.w) == Some(region_.0) {
            spawn(
                &mut commands,
                &assets,
                files,
                &g.w,
                region_.0,
                interior.clone(),
            );
        }
    }
}

fn on_forgotten_region(
    region: On<ForgottenRegion>,
    mut commands: Commands,
    existing: Query<(Entity, &Region), With<Interior>>,
) {
    for (entity, region_) in &existing {
        if region_.0 == region.0 {
            commands.entity(entity).despawn();
        }
    }
}

pub fn spawn(
    commands: &mut Commands,
    assets: &AssetServer,
    files: &Files,
    w: &WorldConfig,
    region: WorldRegionIndex,
    interior: Interior,
) {
    let path = files.asset(File::Interior(interior.id));
    // Cropped image starts at top left rect of polygon
    let start = WorldVec2::new(interior.start.x, interior.start.y);
    let position: ScreenVec2 = start.into_(w);
    let position = position.extend(Z_INTERIOR);

    tracing::trace!(name="spawn-interior", id=interior.id, path=?path);
    commands.spawn((
        Sprite::from_image(assets.load(path)),
        Anchor::TOP_LEFT,
        Transform::from_translation(position.into()),
        Visibility::Hidden,
        Region(region),
        interior,
    ));
}

fn update_interiors_visibility(
    time: Res<Time>,
    g: Res<crate::states::GameConfig>,
    network: Res<network::state::State>,
    mut timer: Local<Option<Timer>>,
    individuals: Query<(&Position, &Side, &Status)>,
    mut interiors: Query<(&Interior, &mut Visibility)>,
) {
    let_some!(g = &g.0, return);
    let_some!(identity = &network.identity, return);
    every!(timer, time, g.w.interiors_tick().interval());

    let positions: Vec<_> = individuals
        .iter()
        .filter(|(_, side, status)| side.0 == identity.side && status.0.can_step())
        .map(|(position, _, _)| position)
        .collect();

    for (interior, mut visibility) in &mut interiors {
        let displayed = positions.iter().any(|p| interior.contains(p.0.into()));
        match displayed {
            true => *visibility = Visibility::Visible,
            false => *visibility = Visibility::Hidden,
        };
    }
}
