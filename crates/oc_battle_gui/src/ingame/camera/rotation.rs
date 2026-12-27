//! Map rotation around the vertical axis, shared by battle map and height map.
//!
//! `yaw` is the direction the top of the window looks at: 0 = north, PI/2 = east (same as
//! `height::OrbitCamera::yaw`), so both maps keep the same orientation when switching.

use std::f32::consts::{FRAC_PI_2, TAU};

use bevy::input::mouse::AccumulatedMouseMotion;
use bevy::prelude::*;

use crate::ingame::InGameState;
use crate::ingame::camera::WindowResizeWhenWorldMap;
use crate::states::PointerIn;

/// Radians per pixel of horizontal mouse move
pub const ROTATE_SPEED: f32 = 0.005;
/// Orientations closer than this to a cardinal axis (north, east, south, west) are glued to it
const SNAP_ANGLE: f32 = 5. * std::f32::consts::PI / 180.;

/// Normalize `yaw` in [0, TAU) and glue it to the closest cardinal axis when near enough (exact
/// axis value, so map stays on integer pixels)
pub fn snap_yaw(yaw: f32) -> f32 {
    let yaw = yaw.rem_euclid(TAU);
    let quarter = (yaw / FRAC_PI_2).round();
    if (yaw - quarter * FRAC_PI_2).abs() <= SNAP_ANGLE {
        (quarter as u32 % 4) as f32 * FRAC_PI_2
    } else {
        yaw
    }
}

/// Camera rotation for `yaw` (camera looks at -Z, top of window toward `yaw`)
pub fn yaw_rotation(yaw: f32) -> Quat {
    if yaw == 0. {
        return Quat::IDENTITY;
    }
    Quat::from_rotation_z(-yaw)
}

/// Mouse rotation in progress. The not glued orientation is accumulated, so mouse can move away
/// from a glued axis.
#[derive(Debug, Default)]
pub struct YawDrag {
    raw: Option<f32>,
}

impl YawDrag {
    /// Apply an horizontal mouse move (pixels) to `yaw` and return the new (glued) yaw
    pub fn update(&mut self, yaw: f32, delta_x: f32) -> f32 {
        let raw = self.raw.get_or_insert(yaw);
        *raw += delta_x * ROTATE_SPEED;
        snap_yaw(*raw)
    }

    pub fn stop(&mut self) {
        self.raw = None;
    }
}

/// Map element (root entity) which stays aligned with the window when the map is rotated, like
/// labels. Its children follow it.
#[derive(Debug, Default, Component)]
pub struct KeepUpright;

/// Give `KeepUpright` elements the camera rotation, which cancels it on screen
pub fn keep_upright(
    camera: Single<&Transform, (With<Camera2d>, Without<KeepUpright>)>,
    mut uprights: Query<&mut Transform, With<KeepUpright>>,
) {
    for mut transform in &mut uprights {
        if transform.rotation != camera.rotation {
            transform.rotation = camera.rotation;
        }
    }
}

/// Battle and world maps: middle drag rotates the map around the window center
#[allow(clippy::too_many_arguments)]
pub fn rotate_map(
    mut commands: Commands,
    ingame: Res<State<InGameState>>,
    motion: Res<AccumulatedMouseMotion>,
    buttons: Res<ButtonInput<MouseButton>>,
    pointer: Res<State<PointerIn>>,
    mut camera: Single<&mut Transform, With<Camera2d>>,
    mut state: ResMut<super::State>,
    mut drag: Local<YawDrag>,
) {
    if !buttons.pressed(MouseButton::Middle) {
        drag.stop();
        return;
    }
    // Rotation starts only on map, but continues if cursor goes over the hud
    if buttons.just_pressed(MouseButton::Middle) && *pointer.get() == PointerIn::Battle {
        drag.update(state.yaw, 0.);
    }
    if motion.delta.x == 0. || drag.raw.is_none() {
        return;
    }

    let yaw = drag.update(state.yaw, motion.delta.x);
    if yaw == state.yaw {
        return;
    }
    state.yaw = yaw;

    match ingame.get() {
        InGameState::Battle => camera.rotation = yaw_rotation(state.yaw),
        // World map is sized to fit the window once rotated: lay it out again (which also
        // turns the camera)
        InGameState::World => commands.trigger(WindowResizeWhenWorldMap),
        InGameState::Height => {}
    }
}

#[cfg(test)]
mod tests {
    use std::f32::consts::PI;

    use super::*;

    #[test]
    fn yaw_near_cardinal_axis_is_glued_to_it() {
        assert_eq!(snap_yaw(0.03), 0.);
        assert_eq!(snap_yaw(-0.03), 0.);
        assert_eq!(snap_yaw(TAU - 0.03), 0.);
        assert_eq!(snap_yaw(FRAC_PI_2 + 0.03), FRAC_PI_2);
        assert_eq!(snap_yaw(PI - 0.03), PI);
        assert_eq!(snap_yaw(3. * FRAC_PI_2 + 0.03), 3. * FRAC_PI_2);
    }

    #[test]
    fn yaw_far_from_cardinal_axis_is_kept() {
        assert_eq!(snap_yaw(0.5), 0.5);
        assert_eq!(snap_yaw(-0.5), TAU - 0.5);
    }

    #[test]
    fn drag_can_leave_a_glued_axis() {
        // Given
        let mut drag = YawDrag::default();
        let mut yaw = 0.;

        // When: small moves, each one glued alone
        let mut yaws = vec![];
        for _ in 0..40 {
            yaw = drag.update(yaw, 1.);
            yaws.push(yaw);
        }

        // Then: glued first, then follows the mouse
        assert_eq!(yaws[0], 0.);
        assert!((yaw - 40. * ROTATE_SPEED).abs() < 1e-5, "{yaw}");
    }

    #[test]
    fn north_yaw_is_identity_and_east_yaw_puts_east_on_top() {
        assert_eq!(yaw_rotation(0.), Quat::IDENTITY);
        let top = yaw_rotation(FRAC_PI_2) * Vec3::Y;
        assert!(top.distance(Vec3::X) < 1e-6, "{top:?}");
    }
}
