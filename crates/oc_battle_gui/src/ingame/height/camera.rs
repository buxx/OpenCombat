// WARNING: AI mostly generated module
use std::f32::consts::{FRAC_PI_2, PI};
use std::ops::Mul;

use bevy::prelude::*;

const DEFAULT_PITCH: f32 = 50. * PI / 180.;
pub(super) const MIN_PITCH: f32 = 10. * PI / 180.;
pub(super) const MAX_PITCH: f32 = 89.5 * PI / 180.;
const FOV: f32 = PI / 4.;
/// Duration of the move from the (top-down) battle view to the height map view
const ENTER_DURATION: f32 = 0.3;
/// Max frame duration accounted in the enter move
const ENTER_MAX_FRAME: f32 = 1. / 30.;
/// Duration of the glide toward a clicked point
pub(super) const CLICK_MOVE_DURATION: f32 = 0.1;

/// Classic "map viewer" camera: it looks at a `target` point on the ground from `distance`,
/// turned around the vertical axis by `yaw` (0 = looking north) and tilted by `pitch`
/// (angle above the horizon: 90° = top-down). Never rolls.
#[derive(Component, Debug, Clone, PartialEq)]
pub struct OrbitCamera {
    pub target: Vec3,
    pub yaw: f32,
    pub pitch: f32,
    pub distance: f32,
    default_distance: f32,
}

impl OrbitCamera {
    pub(super) fn new(target: Vec3, distance: f32) -> Self {
        Self {
            target,
            yaw: 0.,
            pitch: DEFAULT_PITCH,
            distance,
            default_distance: distance,
        }
    }

    /// Ground direction the camera looks at
    pub(super) fn forward(&self) -> Vec3 {
        Vec3::new(self.yaw.sin(), self.yaw.cos(), 0.)
    }

    /// Ground direction at the right of the screen
    pub(super) fn right(&self) -> Vec3 {
        Vec3::new(self.yaw.cos(), -self.yaw.sin(), 0.)
    }

    pub(super) fn transform(&self) -> Transform {
        let offset = -self.forward() * self.pitch.cos() + Vec3::Z * self.pitch.sin();
        // Camera looks at -Z with +Y up: tilt it toward the horizon, then turn it around Z
        let rotation =
            Quat::from_rotation_z(-self.yaw) * Quat::from_rotation_x(FRAC_PI_2 - self.pitch);
        Transform::from_translation(self.target + offset * self.distance).with_rotation(rotation)
    }

    /// World units covered by one window pixel at target distance
    pub(super) fn units_per_pixel(&self, window_height: f32) -> f32 {
        2. * self.distance * (FOV / 2.).tan() / window_height.max(1.)
    }

    pub(super) fn reset(&mut self) {
        self.yaw = 0.;
        self.pitch = DEFAULT_PITCH;
        self.distance = self.default_distance;
    }
}

/// Eased (cubic in-out) change of `delta` over `duration`, applied as per-frame deltas, so other
/// moves (drag, keys) made meanwhile are kept.
pub(super) struct Eased<T> {
    delta: T,
    elapsed: f32,
    duration: f32,
}

impl<T: Mul<f32, Output = T> + Copy> Eased<T> {
    pub(super) fn new(delta: T, duration: f32) -> Self {
        Self {
            delta,
            elapsed: 0.,
            duration,
        }
    }

    fn finished(&self) -> bool {
        self.elapsed >= self.duration
    }

    /// Advance of `dt` and return the change to apply
    fn advance(&mut self, dt: f32) -> T {
        let duration = self.duration;
        let ease = |elapsed: f32| EaseFunction::CubicInOut.sample_clamped(elapsed / duration);
        let before = ease(self.elapsed);
        self.elapsed = (self.elapsed + dt).min(self.duration);
        self.delta * (ease(self.elapsed) - before)
    }
}

/// Pitch move from the (top-down) battle view to the height map view
#[derive(Component)]
pub(super) struct OrbitTransition(Eased<f32>);

/// Glide of the camera target toward a clicked point
#[derive(Component)]
pub(super) struct OrbitMove(pub(super) Eased<Vec2>);

type AnimatedCamera = (
    Entity,
    &'static mut OrbitCamera,
    Option<&'static mut OrbitTransition>,
    Option<&'static mut OrbitMove>,
    &'static mut Transform,
);
type Animated = Or<(With<OrbitTransition>, With<OrbitMove>)>;

/// Apply the running enter transition (pitch) and click glide (target). Constraints and ground z
/// of the target are then applied by `control_camera3d`.
pub(super) fn animate_camera3d(
    time: Res<Time<Real>>,
    mut commands: Commands,
    mut cameras: Query<AnimatedCamera, Animated>,
) {
    let dt = time.delta_secs().min(ENTER_MAX_FRAME);
    for (entity, mut orbit, transition, move_, mut transform) in &mut cameras {
        if let Some(mut transition) = transition {
            orbit.pitch = (orbit.pitch + transition.0.advance(dt)).clamp(MIN_PITCH, MAX_PITCH);
            if transition.0.finished() {
                commands.entity(entity).remove::<OrbitTransition>();
            }
        }
        if let Some(mut move_) = move_ {
            orbit.target += move_.0.advance(dt).extend(0.);
            if move_.0.finished() {
                commands.entity(entity).remove::<OrbitMove>();
            }
        }
        *transform = orbit.transform();
    }
}

/// Camera distance: same ground size as in the 2D battle view at the window center
fn camera_distance(window_height: f32) -> f32 {
    window_height / 2. / (FOV / 2.).tan()
}

pub fn setup_camera3d(commands: &mut Commands, center: Vec2, window_height: f32, yaw: f32) {
    let distance = camera_distance(window_height);
    let mut orbit = OrbitCamera::new(center.extend(0.), distance);
    // Same orientation as the battle map
    orbit.yaw = yaw;
    // Start from the battle view (top-down) and move to the height map view
    let transition = OrbitTransition(Eased::new(orbit.pitch - MAX_PITCH, ENTER_DURATION));
    orbit.pitch = MAX_PITCH;
    let transform = orbit.transform();

    commands.spawn((
        // Camera2d is despawned: egui windows must be displayed by this camera (see `spawn_camera2d`)
        bevy_egui::PrimaryEguiContext,
        Camera3d::default(),
        Projection::Perspective(PerspectiveProjection {
            fov: FOV,
            near: 1.,
            // Low tilt sees far beyond the target
            far: 200_000.,
            ..default()
        }),
        AmbientLight {
            brightness: 250.,
            ..default()
        },
        orbit,
        transition,
        transform,
    ));
}

#[cfg(test)]
mod tests {
    use super::*;

    fn assert_close(a: Vec3, b: Vec3) {
        assert!(a.distance(b) < 1e-4, "{a:?} != {b:?}");
    }

    #[test]
    fn orbit_camera_looks_at_target() {
        for yaw in [0., 0.7, PI, 4.] {
            for pitch in [MIN_PITCH, DEFAULT_PITCH, MAX_PITCH] {
                // Given
                let mut orbit = OrbitCamera::new(Vec3::new(100., 200., 10.), 500.);
                orbit.yaw = yaw;
                orbit.pitch = pitch;

                // When
                let transform = orbit.transform();

                // Then
                let to_target = (orbit.target - transform.translation).normalize();
                assert_close(*transform.forward(), to_target);
                assert!((transform.translation.distance(orbit.target) - 500.).abs() < 1e-3);
                // Never rolls: screen right stays horizontal and matches ground right
                assert_close(*transform.right(), orbit.right());
            }
        }
    }

    #[test]
    fn eased_pitch_reaches_target_whatever_frame_rate() {
        for dt in [1. / 144., 1. / 60., 0.1, 0.5, 2.] {
            // Given
            let (from, to) = (MAX_PITCH, DEFAULT_PITCH);
            let mut transition = Eased::new(to - from, 1.2);
            let mut pitch = from;

            // When
            let mut frames = 0;
            while !transition.finished() {
                pitch += transition.advance(dt);
                frames += 1;
                assert!(frames < 10_000);
            }

            // Then
            assert!((pitch - to).abs() < 1e-4, "dt={dt}: {pitch}");
        }
    }

    #[test]
    fn eased_move_reaches_clicked_point_whatever_frame_rate() {
        for dt in [1. / 144., 1. / 60., 0.1, 0.5, 2.] {
            // Given
            let (from, to) = (Vec2::new(100., 200.), Vec2::new(5_000., -300.));
            let mut move_ = Eased::new(to - from, 0.4);
            let mut target = from;

            // When
            let mut frames = 0;
            while !move_.finished() {
                target += move_.advance(dt);
                frames += 1;
                assert!(frames < 10_000);
            }

            // Then
            assert!(target.distance(to) < 1e-2, "dt={dt}: {target}");
        }
    }

    #[test]
    fn orbit_camera_default_looks_north() {
        // Given
        let orbit = OrbitCamera::new(Vec3::ZERO, 500.);

        // When
        let transform = orbit.transform();

        // Then
        let forward = transform.forward();
        assert!(forward.y > 0. && forward.z < 0. && forward.x.abs() < 1e-5);
    }
}
