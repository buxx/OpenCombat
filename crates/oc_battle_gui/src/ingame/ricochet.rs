use std::time::{Duration, Instant};

use bevy::prelude::*;
use glam::{Quat, Vec3};
use oc_projectile::ricochet::{Bounce, BounceKind};
use oc_root::{
    WcfgFrom, WorldConfig,
    geo::{ScreenVec2, WorldVec3},
    physics::{Meters, MetersSeconds},
};
use oc_utils::let_some;

use crate::states::GameConfig;

#[derive(Debug, Event)]
pub struct RicochetEvent(pub Bounce);

#[derive(Default, Reflect, GizmoConfigGroup)]
pub struct RicochetGizmos;

/// Displayed ricochets
#[derive(Debug, Default, Resource)]
pub struct Ricochets(Vec<Ricochet>);

/// Look of a ricochet trace, by projectile kind
struct Look {
    /// Display duration (game time)
    lifetime: f32,
    /// Length of the visible trail
    trail: Meters,
    color: Color,
}

const BULLET: Look = Look {
    lifetime: 0.34,
    trail: Meters(4.0),
    color: Color::srgb(1.0, 0.85, 0.45),
};
const SHELL: Look = Look {
    lifetime: 0.57,
    trail: Meters(8.0),
    color: Color::srgb(1.0, 0.6, 0.2),
};
const SPARK: Look = Look {
    lifetime: 0.09,
    trail: Meters(0.6),
    color: Color::srgb(1.0, 0.95, 0.7),
};
/// Sparks speed range
const SPARK_SPEED: (f32, f32) = (18.0, 60.0);
/// Sparks count
const BULLET_SPARKS: usize = 3;
/// Sparks count
const SHELL_SPARKS: usize = 7;
/// Sparks are thrown in this cone (degrees) around the exit direction
const SPARKS_CONE: f32 = 35.0;

/// A trace (the ricochet itself, or one of its sparks)
#[derive(Debug)]
struct Trace {
    direction: Vec3,
    speed: MetersSeconds,
    /// Lifetime factor of the look lifetime
    lifetime: f32,
}

#[derive(Debug)]
struct Ricochet {
    /// Real instant when the ricochet starts
    start: Instant,
    kind: BounceKind,
    position: Vec3,
    trace: Trace,
    sparks: Vec<Trace>,
}

pub fn setup(mut config: ResMut<GizmoConfigStore>) {
    let (gizmos, _) = config.config_mut::<RicochetGizmos>();
    gizmos.line.width = 1.5;
}

pub fn on_ricochet(event: On<RicochetEvent>, mut ricochets: ResMut<Ricochets>) {
    let bounce = &event.0;
    let direction = Vec3::from(bounce.direction);
    let count = match bounce.kind {
        BounceKind::Bullet => BULLET_SPARKS,
        BounceKind::Shell => SHELL_SPARKS,
    };
    let sparks = (0..count)
        .map(|_| Trace {
            direction: deviate(direction, SPARKS_CONE),
            speed: MetersSeconds(SPARK_SPEED.0 + fastrand::f32() * (SPARK_SPEED.1 - SPARK_SPEED.0)),
            lifetime: 0.5 + fastrand::f32(),
        })
        .collect();

    ricochets.0.push(Ricochet {
        start: Instant::now() + bounce.lag,
        kind: bounce.kind,
        position: bounce.position.into(),
        trace: Trace {
            direction,
            speed: bounce.speed,
            lifetime: 1.0,
        },
        sparks,
    });
}

pub fn show_ricochets(
    g: Res<GameConfig>,
    mut ricochets: ResMut<Ricochets>,
    mut gizmos: Gizmos<RicochetGizmos>,
) {
    let_some!(g = &g.0, return);
    let w = &g.w;
    let now = Instant::now();

    ricochets.0.retain(|ricochet| {
        // Ricochet is displayed once its lag is elapsed
        let Some(elapsed) = now.checked_duration_since(ricochet.start) else {
            return true;
        };
        let elapsed = game_seconds(elapsed, w);
        let look = match ricochet.kind {
            BounceKind::Bullet => &BULLET,
            BounceKind::Shell => &SHELL,
        };

        let mut alive = draw(
            &mut gizmos,
            w,
            look,
            ricochet.position,
            &ricochet.trace,
            elapsed,
        );
        for spark in &ricochet.sparks {
            alive |= draw(&mut gizmos, w, &SPARK, ricochet.position, spark, elapsed);
        }

        alive
    });
}

/// Draw `trace` started at `origin` since `elapsed` seconds (game time). False when it is over.
fn draw(
    gizmos: &mut Gizmos<RicochetGizmos>,
    w: &WorldConfig,
    look: &Look,
    origin: Vec3,
    trace: &Trace,
    elapsed: f32,
) -> bool {
    let lifetime = look.lifetime * trace.lifetime;
    if elapsed > lifetime {
        return false;
    }

    let speed = trace.speed.pixels(1.0, w);
    let head = speed * elapsed;
    let tail = (head - look.trail.pixels(w)).max(0.0);
    let head = screen(origin + trace.direction * head, w);
    let tail = screen(origin + trace.direction * tail, w);
    let alpha = 1.0 - elapsed / lifetime;

    gizmos.line_gradient_2d(
        tail,
        head,
        look.color.with_alpha(0.0),
        look.color.with_alpha(alpha),
    );

    true
}

fn screen(position: Vec3, w: &WorldConfig) -> Vec2 {
    ScreenVec2::from_(WorldVec3::from(position.to_array()), w).into()
}

/// Real `duration` as game time seconds
fn game_seconds(duration: Duration, w: &WorldConfig) -> f32 {
    duration.as_secs_f32() * w.speed()
}

/// `direction` deviated randomly in a cone of `angle` degrees
fn deviate(direction: Vec3, angle: f32) -> Vec3 {
    let axis = direction.any_orthonormal_vector();
    let tilt = Quat::from_axis_angle(axis, (fastrand::f32() * angle).to_radians());
    let spin = Quat::from_axis_angle(direction, fastrand::f32() * std::f32::consts::TAU);
    (spin * tilt * direction).normalize()
}
