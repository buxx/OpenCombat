use bevy::prelude::*;
use oc_root::geo::ScreenVec3;
use oc_root::{
    Wcfg, WcfgFrom,
    geo::{ScreenVec2, WorldVec2},
    y::Y,
};
use oc_utils::{let_ok, let_some};

use crate::{
    ingame::{
        InGameState,
        camera::{self, GoToPoint, map::window_point_to_world_map_point, region::UpdateRegions},
    },
    states::GameConfig,
};

/// Pixels the cursor must move with right button pressed to start moving the map.
/// Used to permit contextual menu easly in case of little move.
const RIGHT_DRAG_THRESHOLD: f32 = 2.;

/// Pixels from window border where cursor make the map scroll
const EDGE_SCROLL_MARGIN: f32 = 10.;
/// Map scroll speed (pixels per second) when cursor is on window border or arrow keys pressed
const EDGE_SCROLL_SPEED: f32 = 900.;

#[derive(Debug, Event, Deref)]
pub struct CenterCameraOn(pub WorldVec2);

#[derive(Debug, Event)]
pub struct MovedBattleCamera;

#[derive(Debug, Event)]
pub struct UpdateVisibleBattleSquare(pub Vec2); // The bevy world map point correspnding to the center of the screen

pub fn move_battle(
    mut commands: Commands,
    mut camera: Single<&mut Transform, With<Camera2d>>,
    window: Single<&Window>,
    buttons: Res<ButtonInput<MouseButton>>,
    keys: Res<ButtonInput<KeyCode>>,
    state: Res<super::State>,
    mut input: ResMut<crate::ingame::input::State>,
) {
    let cursor = window.cursor_position();
    let ctrl = keys.pressed(KeyCode::ControlLeft) || keys.pressed(KeyCode::ControlRight);
    let left = buttons.pressed(MouseButton::Left);
    let right = buttons.pressed(MouseButton::Right);

    // Right press becomes a map drag only after a real move: tiny involuntary moves stay a click
    if let (true, Some(first), Some(cursor)) = (right, input.first_right_press, cursor) {
        input.right_dragging |= first.distance(cursor) > RIGHT_DRAG_THRESHOLD;
    }
    // Same for ctrl + left press: a real move is a map drag, not an order click
    if let (true, true, Some(first), Some(cursor)) =
        (left, ctrl, input.first_left_press_cursor, cursor)
    {
        input.left_dragging |= first.distance(cursor) > RIGHT_DRAG_THRESHOLD;
    }

    if ((right && input.right_dragging) || (left && ctrl))
        && let (Some(cursor1), Some(cursor2)) = (&state.cursor, &cursor)
    {
        let diff = cursor1 - cursor2;
        if diff != Vec2::ZERO {
            // Window move to (rotated) map move
            let diff = camera.rotation * Vec3::new(diff.x, -diff.y, 0.);
            camera.translation.x += diff.x;
            camera.translation.y += diff.y;
            tracing::trace!(name = "ingame-camera-trigger-moved-battle-camera");
            commands.trigger(MovedBattleCamera)
        }
    }
}

/// Scroll the map when cursor is on a window border or arrow keys are pressed
pub fn move_battle_edges(
    mut commands: Commands,
    mut camera: Single<&mut Transform, With<Camera2d>>,
    window: Single<&Window>,
    keys: Res<ButtonInput<KeyCode>>,
    time: Res<Time<Real>>,
) {
    if !window.focused {
        return;
    }

    let mut direction = keys_direction(&keys);
    if let Some(cursor) = window.cursor_position() {
        direction += edges_direction(cursor, window.width(), window.height());
    }
    let direction = direction.clamp(Vec2::NEG_ONE, Vec2::ONE);
    if direction == Vec2::ZERO {
        return;
    }

    let diff = direction.normalize() * EDGE_SCROLL_SPEED * time.delta_secs();
    // Window direction to (rotated) map direction
    let diff = camera.rotation * diff.extend(0.);
    camera.translation.x += diff.x;
    camera.translation.y += diff.y;
    tracing::trace!(name = "ingame-camera-edge-trigger-moved-battle-camera");
    commands.trigger(MovedBattleCamera)
}

/// Camera direction (bottom to top y axis) from cursor on window border
fn edges_direction(cursor: Vec2, width: f32, height: f32) -> Vec2 {
    let mut direction = Vec2::ZERO;
    if cursor.x <= EDGE_SCROLL_MARGIN {
        direction.x -= 1.;
    } else if cursor.x >= width - EDGE_SCROLL_MARGIN {
        direction.x += 1.;
    }
    // Window y axis is top to bottom, camera one is bottom to top
    if cursor.y <= EDGE_SCROLL_MARGIN {
        direction.y += 1.;
    } else if cursor.y >= height - EDGE_SCROLL_MARGIN {
        direction.y -= 1.;
    }
    direction
}

/// Camera direction (bottom to top y axis) from pressed arrow keys
fn keys_direction(keys: &ButtonInput<KeyCode>) -> Vec2 {
    let mut direction = Vec2::ZERO;
    if keys.pressed(KeyCode::ArrowLeft) {
        direction.x -= 1.;
    }
    if keys.pressed(KeyCode::ArrowRight) {
        direction.x += 1.;
    }
    if keys.pressed(KeyCode::ArrowUp) {
        direction.y += 1.;
    }
    if keys.pressed(KeyCode::ArrowDown) {
        direction.y -= 1.;
    }
    direction
}

pub fn on_center_camera_on(
    point: On<CenterCameraOn>,
    mut commands: Commands,
    mut camera: Single<&mut Transform, With<Camera2d>>,
    g: Res<GameConfig>,
) {
    let_some!(g = &g.0, return);
    camera.translation.x = point.x;
    camera.translation.y = point.y.to_gui_y(&g.w);
    commands.trigger(MovedBattleCamera)
}

pub fn on_moved_battle_camera(
    _: On<MovedBattleCamera>,
    mut commands: Commands,
    camera: Single<(&Camera, &GlobalTransform)>,
    window: Single<&Window>,
) {
    let (camera, transform) = *camera;
    let width = window.resolution.width();
    let height = window.resolution.height();
    let center = Vec2::new(width / 2., height / 2.);
    let center = camera.viewport_to_world_2d(transform, center);
    let_ok!(center = center, return);

    commands.trigger(UpdateVisibleBattleSquare(center));
    commands.trigger(UpdateRegions(center));
}

pub fn move_in_world_map(
    mut commands: Commands,
    w: Res<Wcfg>,
    window: Single<&Window>,
    buttons: Res<ButtonInput<MouseButton>>,
    mut state: ResMut<camera::State>,
    drag: Res<crate::ingame::symbol::drag::SymbolDrag>,
) {
    let_some!(w = &w.0, return);

    // Release is a squad symbol drop (see `symbol::drag`)
    if buttons.just_released(MouseButton::Left) && drag.0.is_none() {
        let_some!(cursor = window.cursor_position(), return);

        let point = window_point_to_world_map_point(w, cursor, window.size(), state.yaw);
        // Click in black bands (out of the map)
        if point.cmplt(Vec2::ZERO).any() || point.cmpgt(w.size_pixels()).any() {
            return;
        }
        let center = ScreenVec3::new(
            point.x - window.width() / 2.,
            point.y - window.height() / 2.,
            0.,
        );

        tracing::debug!("change battle camera center for {center:?}");
        state.previously = Some(ScreenVec3::new(point.x, point.y, 0.0));

        tracing::debug!("Request update region for {point:?}");
        commands.trigger(UpdateRegions(point));
        commands.trigger(UpdateVisibleBattleSquare(point));
    }
}

pub fn on_go_to_point(
    point: On<GoToPoint>,
    g: Res<GameConfig>,
    mut commands: Commands,
    ingame: Res<bevy::prelude::State<InGameState>>,
    mut camera: Option<Single<&mut Transform, With<Camera2d>>>,
    mut state: ResMut<camera::State>,
) {
    let_some!(g = &g.0, return);
    tracing::debug!("Moved on {point:?}");
    let point = ScreenVec2::from_(point.0, &g.w);

    match ingame.get() {
        InGameState::Battle => {
            let_some!(camera = camera.as_mut(), return);
            camera.translation.x = point.x;
            camera.translation.y = point.y;
        }
        InGameState::World => {
            state.previously = Some(ScreenVec3::new(point.x, point.y, 0.0));
        }
        InGameState::Height => {
            commands.trigger(crate::ingame::height::MoveTo(point.into()));
        }
    }

    commands.trigger(UpdateRegions(point.into()));
    commands.trigger(UpdateVisibleBattleSquare(point.into()));
}
