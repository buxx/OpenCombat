use std::f32::consts::PI;

use bevy::input::mouse::{AccumulatedMouseMotion, AccumulatedMouseScroll};
use bevy::prelude::*;
use bevy_egui::{EguiContexts, egui};
use oc_root::Wcfg;
use oc_utils::{let_ok, let_some};

use super::camera::{
    CLICK_MOVE_DURATION, Eased, MAX_PITCH, MIN_PITCH, OrbitCamera, OrbitMove, OrbitTransition,
};
use super::cursor::CursorWorldPos;
use super::terrain::{MAX_Z_SCALE, MIN_Z_SCALE, ZScale, sample_terrain_z};
use crate::ingame::camera::rotation::YawDrag;
use crate::ingame::camera::world_zoom::ZoomOutWorldMapFrom;
use crate::ingame::input::map_switch;
use crate::states::PointerIn;
use crate::world::World;

/// Left click release (not ctrl + left, which is a drag): move the map to the clicked point.
pub(super) fn click_to_move(
    mut commands: Commands,
    buttons: Res<ButtonInput<MouseButton>>,
    keys: Res<ButtonInput<KeyCode>>,
    pointer: Res<State<PointerIn>>,
    cursor: Res<CursorWorldPos>,
    cameras: Query<(Entity, &OrbitCamera), With<Camera3d>>,
) {
    let on_map = *pointer.get() == PointerIn::Battle;
    let ctrl = keys.any_pressed([KeyCode::ControlLeft, KeyCode::ControlRight]);
    if !buttons.just_released(MouseButton::Left) || !on_map || ctrl {
        return;
    }
    let_some!(point = cursor.0, return);
    let point: Vec3 = point.into();

    for (entity, orbit) in &cameras {
        tracing::debug!("Move height map to {point:?}");
        let delta = point.truncate() - orbit.target.truncate();
        commands
            .entity(entity)
            .insert(OrbitMove(Eased::new(delta, CLICK_MOVE_DURATION)));
    }
}

/// Map viewer controls:
/// - right (or ctrl + left) drag: grab and move the map, like in the battle view
/// - middle drag: rotate around the vertical axis only (camera height and tilt are kept), glued
///   to cardinal axes (see `camera::rotation`)
/// - left click: move the map to the clicked point (see `click_to_move`)
/// - wheel: no zoom, wheel up: world map, wheel down: battle map
/// - arrows / WASD (ZQSD on azerty): move, Q/E (A/E on azerty): rotate, R/F: tilt
/// - page up/down: relief exaggeration, home: reset view
#[allow(clippy::too_many_arguments)]
pub(super) fn control_camera3d(
    mut commands: Commands,
    motion: Res<AccumulatedMouseMotion>,
    scroll: Res<AccumulatedMouseScroll>,
    buttons: Res<ButtonInput<MouseButton>>,
    keys: Res<ButtonInput<KeyCode>>,
    pointer: Res<State<PointerIn>>,
    time: Res<Time<Real>>,
    window: Single<&Window>,
    w: Res<Wcfg>,
    world: Res<World>,
    mut z_scale: ResMut<ZScale>,
    mut cameras: Query<(Entity, &mut OrbitCamera, &mut Transform), With<Camera3d>>,
    mut drag: Local<YawDrag>,
) {
    const KEY_MOVE_SPEED: f32 = 900.; // window pixels per second
    const KEY_ROTATE_SPEED: f32 = 1.5; // radians per second
    const Z_SCALE_SPEED: f32 = 1.5; // factor per second

    let_some!(w = &w.0, return);
    let dt = time.delta_secs();
    let on_map = *pointer.get() == PointerIn::Battle;
    let ctrl = keys.any_pressed([KeyCode::ControlLeft, KeyCode::ControlRight]);
    let panning =
        buttons.pressed(MouseButton::Right) || (buttons.pressed(MouseButton::Left) && ctrl);
    let rotating = !panning && buttons.pressed(MouseButton::Middle);
    if !rotating {
        drag.stop();
    }

    // Relief exaggeration
    let mut z_factor = 1.;
    if keys.pressed(KeyCode::PageUp) {
        z_factor *= Z_SCALE_SPEED.powf(dt);
    }
    if keys.pressed(KeyCode::PageDown) {
        z_factor /= Z_SCALE_SPEED.powf(dt);
    }
    if z_factor != 1. {
        z_scale.0 = (z_scale.0 * z_factor).clamp(MIN_Z_SCALE, MAX_Z_SCALE);
    }

    for (entity, mut orbit, mut transform) in &mut cameras {
        let before = orbit.clone();
        let units_per_pixel = orbit.units_per_pixel(window.height());

        // Mouse
        if on_map && motion.delta != Vec2::ZERO {
            let delta = motion.delta;
            if rotating {
                orbit.yaw = drag.update(orbit.yaw, delta.x);
            } else if panning {
                // Ground follows the cursor. Vertical screen moves cover more ground when camera is tilted.
                let (right, forward) = (orbit.right(), orbit.forward());
                let pitch_sin = orbit.pitch.sin().max(0.3);
                orbit.target -= right * delta.x * units_per_pixel;
                orbit.target += forward * delta.y * units_per_pixel / pitch_sin;
            }
        }

        // No zoom: wheel directly leaves the height map
        if on_map && scroll.delta.y < 0. {
            // World map starts showing the ground as seen here
            let from = ZoomOutWorldMapFrom {
                center: orbit.target.truncate(),
                units_per_pixel,
            };
            map_switch::height_to_world(&mut commands, from);
            return;
        }
        if on_map && scroll.delta.y > 0. {
            map_switch::height_to_battle(&mut commands);
            return;
        }

        // Keyboard
        let mut move_ = Vec2::ZERO;
        if keys.any_pressed([KeyCode::ArrowLeft, KeyCode::KeyA]) {
            move_.x -= 1.;
        }
        if keys.any_pressed([KeyCode::ArrowRight, KeyCode::KeyD]) {
            move_.x += 1.;
        }
        if keys.any_pressed([KeyCode::ArrowUp, KeyCode::KeyW]) {
            move_.y += 1.;
        }
        if keys.any_pressed([KeyCode::ArrowDown, KeyCode::KeyS]) {
            move_.y -= 1.;
        }
        if move_ != Vec2::ZERO && !ctrl {
            let move_ = move_.normalize() * KEY_MOVE_SPEED * units_per_pixel * dt;
            let (right, forward) = (orbit.right(), orbit.forward());
            orbit.target += right * move_.x + forward * move_.y;
        }
        if keys.pressed(KeyCode::KeyQ) {
            orbit.yaw -= KEY_ROTATE_SPEED * dt;
        }
        if keys.pressed(KeyCode::KeyE) {
            orbit.yaw += KEY_ROTATE_SPEED * dt;
        }
        if keys.pressed(KeyCode::KeyR) {
            orbit.pitch += KEY_ROTATE_SPEED * dt;
        }
        if keys.pressed(KeyCode::KeyF) && !ctrl {
            orbit.pitch -= KEY_ROTATE_SPEED * dt;
        }
        if keys.just_pressed(KeyCode::Home) {
            orbit.reset();
            // Running moves are no longer relevant
            commands
                .entity(entity)
                .remove::<(OrbitTransition, OrbitMove)>();
        }

        // Constraints
        orbit.yaw = orbit.yaw.rem_euclid(2. * PI);
        orbit.pitch = orbit.pitch.clamp(MIN_PITCH, MAX_PITCH);
        orbit.target.x = orbit.target.x.clamp(0., w.world_width_pixels() as f32);
        orbit.target.y = orbit.target.y.clamp(0., w.world_height_pixels() as f32);
        // Orbit around the ground, not around z=0
        let target = orbit.target;
        orbit.target.z = sample_terrain_z(w, &world, &target.into()) * z_scale.0;

        if *orbit != before || transform.is_added() {
            *transform = orbit.transform();
        }
    }
}

pub(super) fn help(mut contexts: EguiContexts, z_scale: Res<ZScale>) {
    let_ok!(ctx = contexts.ctx_mut(), return);
    egui::Area::new(egui::Id::new("height-help"))
        .anchor(egui::Align2::LEFT_BOTTOM, egui::vec2(8., -8.))
        .interactable(false)
        .show(ctx, |ui| {
            egui::Frame::popup(ui.style()).show(ui, |ui| {
                ui.small(format!(
                    "Relief x{:.1} (PgUp/PgDn) · Right/Ctrl+left drag: move · Middle drag: rotate · Left click: go to\n\
                     Wheel: world map (up) / battle map (down) · Arrows/WASD: move · Q/E: rotate · R/F: tilt · Home: reset",
                    z_scale.0
                ));
            });
        });
}
