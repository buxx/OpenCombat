use bevy::prelude::*;
use oc_individual::squad::SquadIndex;
use oc_root::geo::{ScreenVec2, WorldVec2};
use oc_root::{Wcfg, WcfgFrom};
use oc_utils::{let_ok, let_some};
use rustc_hash::FxHashMap;

use super::drag::{self, Gesture, OwnZones, SymbolDrag};
use super::{MilitarySymbols, STATUS_BAR_RATIO, squad_marks};
use crate::ingame::BattlePhase;
use crate::ingame::camera::{
    self, map::world_map_point_to_bevy_world_point, rotation::KeepUpright,
};
use crate::ingame::draw::Z_WORLD_MAP_SQUAD;
use crate::ingame::input::map_switch::cursor_world_map_point;
use crate::states::{GameConfig, PointerIn};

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
    drag: Res<SymbolDrag>,
    window: Single<&Window>,
    camera: Single<(&Projection, &Camera, &GlobalTransform), With<Camera2d>>,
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
    let (projection, camera, camera_transform) = *camera;
    let scale = match projection {
        Projection::Orthographic(ortho) => ortho.scale,
        _ => 1.,
    };
    // Dragged symbol follows the cursor
    let cursor = window
        .cursor_position()
        .and_then(|cursor| camera.viewport_to_world_2d(camera_transform, cursor).ok());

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
        if let (true, Some(cursor)) = (drag.dragging(mark.squad), cursor) {
            return cursor.extend(Z_WORLD_MAP_SQUAD);
        }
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

/// Deployment phase: drag own squads by their symbol (see `drag`)
#[allow(clippy::too_many_arguments)]
pub fn drag_symbols(
    mut commands: Commands,
    mut drag: ResMut<SymbolDrag>,
    buttons: Res<ButtonInput<MouseButton>>,
    phase: Res<State<BattlePhase>>,
    pointer: Res<State<PointerIn>>,
    world: Res<crate::world::World>,
    w: Res<Wcfg>,
    network: Res<crate::network::state::State>,
    state: Res<camera::State>,
    window: Single<&Window>,
    camera: Query<(&Camera, &GlobalTransform), With<Camera2d>>,
    symbols: Query<(&WorldMapSquadSymbol, &GlobalTransform)>,
    zones: OwnZones,
) {
    let_some!(identity = &network.identity, return);

    match drag::gesture(&mut drag, &buttons, phase.get(), pointer.get()) {
        Gesture::None => {}
        Gesture::Start => {
            let_some!(cursor = window.cursor_position(), return);
            let_ok!((camera, transform) = camera.single(), return);
            let centers = symbols.iter().filter_map(|(symbol, symbol_transform)| {
                let center = camera
                    .world_to_viewport(transform, symbol_transform.translation())
                    .ok()?;
                Some((symbol.0, center))
            });
            drag.0 = drag::under_cursor(&world, identity.side, cursor, SYMBOL_SIZE, centers);
        }
        Gesture::Drop(squad) => {
            let_some!(
                point = cursor_world_map_point(&w, &window, &camera, state.yaw),
                return
            );
            let_some!(w_ = &w.0, return);
            let point = WorldVec2::from_(ScreenVec2::new(point.x, point.y), w_);
            drag::drop(&mut commands, squad, point, zones);
        }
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
