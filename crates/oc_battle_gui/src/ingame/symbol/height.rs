use bevy::prelude::*;
use oc_individual::squad::SquadIndex;
use oc_root::geo::{ScreenVec2, ScreenVec3, WorldVec2};
use oc_root::{WcfgFrom, WorldConfig};
use oc_utils::{let_ok, let_some};
use rustc_hash::FxHashMap;

use super::drag::{self, Gesture, OwnZones, SymbolDrag};
use super::{MilitarySymbols, STATUS_BAR_RATIO, SquadMark, squad_marks};
use crate::ingame::BattlePhase;
use crate::ingame::height::cursor::CursorWorldPos;
use crate::ingame::height::{Height, ZScale, sample_terrain_z};
use crate::states::{GameConfig, PointerIn};
use crate::world::World;

const SYMBOL_SIZE: f32 = 65.;

#[derive(Component)]
pub struct HeightSquadSymbol(SquadIndex);

#[derive(Component)]
pub struct HeightSquadStatus(SquadIndex);

#[allow(clippy::too_many_arguments, clippy::type_complexity)]
pub fn update_squad_symbols(
    mut commands: Commands,
    symbols: Res<MilitarySymbols>,
    world: Res<World>,
    g: Res<GameConfig>,
    time: Res<Time>,
    network: Res<crate::network::state::State>,
    config: Res<crate::config::Config>,
    z_scale: Res<ZScale>,
    drag: Res<SymbolDrag>,
    window: Single<&Window>,
    camera: Single<(&Camera, &GlobalTransform), With<Camera3d>>,
    mut existing: Query<(
        Entity,
        &HeightSquadSymbol,
        &mut Node,
        &mut ImageNode,
        &mut Visibility,
    )>,
    mut status_bars: Query<(&HeightSquadStatus, &mut BackgroundColor)>,
) {
    let_some!(g = &g.0, return);
    let_some!(identity = &network.identity, return);
    let seconds = time.elapsed_secs();
    let (camera, camera_transform) = *camera;

    let mut marks: FxHashMap<SquadIndex, _> =
        squad_marks(&world, identity.side, config.see_all_enemies)
            .into_iter()
            .filter_map(|mark| Some((mark.squad, (symbols.squad_rect(&mark)?, mark))))
            .collect();

    for (bar, mut background) in &mut status_bars {
        if let Some((_, mark)) = marks.get(&bar.0) {
            background.0 = mark.status_color();
        }
    }

    // Window position of the symbol center, `None` if not in camera view
    let place = |mark: &SquadMark| {
        // Dragged symbol follows the cursor
        if let (true, Some(cursor)) = (drag.dragging(mark.squad), window.cursor_position()) {
            return Some(cursor - Vec2::splat(SYMBOL_SIZE / 2.));
        }
        let point = ground_point(&g.w, &world, mark, z_scale.0);
        let_ok!(
            point = camera.world_to_viewport(camera_transform, point),
            return None
        );
        Some(point - Vec2::splat(SYMBOL_SIZE / 2.))
    };

    for (entity, symbol, mut node, mut image, mut visibility) in &mut existing {
        let_some!((rect, mark) = marks.remove(&symbol.0), {
            commands.entity(entity).despawn();
            continue;
        });
        image.rect = Some(rect);
        image.color = Color::WHITE.with_alpha(mark.symbol_alpha(seconds));
        match place(&mark) {
            Some(point) => {
                node.left = px(point.x);
                node.top = px(point.y);
                *visibility = Visibility::Inherited;
            }
            None => *visibility = Visibility::Hidden,
        }
    }

    for (squad, (rect, mark)) in marks {
        let point = place(&mark);
        let visibility = match point {
            Some(_) => Visibility::Inherited,
            None => Visibility::Hidden,
        };
        let point = point.unwrap_or_default();
        commands.spawn((
            Height,
            HeightSquadSymbol(squad),
            Node {
                position_type: PositionType::Absolute,
                left: px(point.x),
                top: px(point.y),
                width: px(SYMBOL_SIZE),
                height: px(SYMBOL_SIZE),
                ..default()
            },
            ImageNode {
                image: symbols.image.clone(),
                rect: Some(rect),
                color: Color::WHITE.with_alpha(mark.symbol_alpha(seconds)),
                ..default()
            },
            // Below the hud (and the fade overlay)
            GlobalZIndex(-1),
            Pickable::IGNORE,
            visibility,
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
    world: Res<World>,
    g: Res<GameConfig>,
    network: Res<crate::network::state::State>,
    cursor: Res<CursorWorldPos>,
    window: Single<&Window>,
    symbols: Query<(&HeightSquadSymbol, &Node, &Visibility)>,
    zones: OwnZones,
) {
    let_some!(g = &g.0, return);
    let_some!(identity = &network.identity, return);

    match drag::gesture(&mut drag, &buttons, phase.get(), pointer.get()) {
        Gesture::None => {}
        Gesture::Start => {
            let_some!(cursor = window.cursor_position(), return);
            let centers = symbols
                .iter()
                .filter(|(_, _, visibility)| **visibility != Visibility::Hidden)
                .filter_map(|(symbol, node, _)| match (node.left, node.top) {
                    (Val::Px(left), Val::Px(top)) => Some((
                        symbol.0,
                        Vec2::new(left, top) + Vec2::splat(SYMBOL_SIZE / 2.),
                    )),
                    _ => None,
                });
            drag.0 = drag::under_cursor(&world, identity.side, cursor, SYMBOL_SIZE, centers);
        }
        Gesture::Drop(squad) => {
            let_some!(point = cursor.0, return);
            let point = WorldVec2::from_(ScreenVec2::new(point.x, point.y), &g.w);
            drag::drop(&mut commands, squad, point, zones);
        }
    }
}

/// Status bar under the symbol
fn status_bar(squad: SquadIndex, color: Color) -> impl Bundle {
    let height = SYMBOL_SIZE * STATUS_BAR_RATIO;
    (
        HeightSquadStatus(squad),
        Node {
            position_type: PositionType::Absolute,
            left: px(0.),
            bottom: px(-height),
            width: percent(100.),
            height: px(height),
            ..default()
        },
        BackgroundColor(color),
        Pickable::IGNORE,
    )
}

fn ground_point(w: &WorldConfig, world: &World, mark: &SquadMark, z_scale: f32) -> Vec3 {
    let point = ScreenVec2::from_(mark.position, w);
    let point = ScreenVec3::new(point.x, point.y, 0.);
    let z = sample_terrain_z(w, world, &point) * z_scale;
    ScreenVec3::new(point.x, point.y, z).into()
}
