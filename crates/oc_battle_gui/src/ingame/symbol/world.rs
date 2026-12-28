use bevy::prelude::*;
use oc_individual::squad::SquadIndex;
use oc_root::WcfgFrom;
use oc_root::geo::ScreenVec2;
use oc_utils::let_some;
use rustc_hash::FxHashMap;

use super::{MilitarySymbols, STATUS_BAR_RATIO, squad_marks};
use crate::ingame::camera::{
    self, map::world_map_point_to_bevy_world_point, rotation::KeepUpright,
};
use crate::ingame::draw::Z_WORLD_MAP_SQUAD;
use crate::states::GameConfig;

const SYMBOL_SIZE: f32 = 35.;

#[derive(Component)]
pub struct WorldMapSquadSymbol(SquadIndex);

#[derive(Component)]
pub struct WorldMapSquadStatus(SquadIndex);

#[allow(clippy::too_many_arguments, clippy::type_complexity)]
pub fn update(
    mut commands: Commands,
    symbols: Res<MilitarySymbols>,
    world: Res<crate::world::World>,
    g: Res<GameConfig>,
    time: Res<Time>,
    network: Res<crate::network::state::State>,
    config: Res<crate::config::Config>,
    state: Res<camera::State>,
    window: Single<&Window>,
    camera: Single<&Projection, With<Camera2d>>,
    mut existing: Query<
        (Entity, &WorldMapSquadSymbol, &mut Transform, &mut Sprite),
        Without<WorldMapSquadStatus>,
    >,
    mut status_bars: Query<(&WorldMapSquadStatus, &mut Sprite), Without<WorldMapSquadSymbol>>,
) {
    let_some!(g = &g.0, return);
    let_some!(identity = &network.identity, return);
    let seconds = time.elapsed_secs();
    // Constant size on screen: world map zoom scales the camera
    let scale = match *camera {
        Projection::Orthographic(ortho) => ortho.scale,
        _ => 1.,
    };

    let mut marks: FxHashMap<SquadIndex, _> =
        squad_marks(&world, identity.side, config.see_all_enemies)
            .into_iter()
            .filter_map(|mark| Some((mark.squad, (symbols.squad_rect(&mark)?, mark))))
            .collect();

    for (bar, mut sprite) in &mut status_bars {
        if let Some((_, mark)) = marks.get(&bar.0) {
            sprite.color = mark.status_color();
        }
    }

    let place = |mark: &super::SquadMark| {
        let point = ScreenVec2::from_(mark.position, &g.w);
        let point =
            world_map_point_to_bevy_world_point(&g.w, point.into(), window.size(), state.yaw);
        Vec3::new(point.x, point.y, Z_WORLD_MAP_SQUAD)
    };

    for (entity, symbol, mut transform, mut sprite) in &mut existing {
        let_some!((rect, mark) = marks.remove(&symbol.0), {
            commands.entity(entity).despawn();
            continue;
        });
        transform.translation = place(&mark);
        transform.scale = Vec3::splat(scale);
        sprite.rect = Some(rect);
        sprite.color = Color::WHITE.with_alpha(mark.symbol_alpha(seconds));
    }

    for (squad, (rect, mark)) in marks {
        commands.spawn((
            WorldMapSquadSymbol(squad),
            KeepUpright,
            Sprite {
                image: symbols.image.clone(),
                rect: Some(rect),
                custom_size: Some(Vec2::splat(SYMBOL_SIZE)),
                color: Color::WHITE.with_alpha(mark.symbol_alpha(seconds)),
                ..default()
            },
            Transform::from_translation(place(&mark)).with_scale(Vec3::splat(scale)),
            children![status_bar(squad, mark.status_color())],
        ));
    }
}

fn status_bar(squad: SquadIndex, color: Color) -> impl Bundle {
    let height = SYMBOL_SIZE * STATUS_BAR_RATIO;
    (
        WorldMapSquadStatus(squad),
        Sprite::from_color(color, Vec2::new(SYMBOL_SIZE, height)),
        Transform::from_xyz(0., -(SYMBOL_SIZE + height) / 2., 0.01),
    )
}
