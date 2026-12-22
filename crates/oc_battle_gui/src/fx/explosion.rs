use bevy::prelude::*;
use oc_mod::explosion::ExplosionSprite;
use oc_network::GameConfig;
use oc_root::{
    WcfgFrom,
    files::Files,
    geo::{ScreenVec2, WorldVec2},
    physics::Meters,
};
use oc_utils::let_some;

use crate::ingame::draw::Z_EXPLOSION;

/// Explosions sprite sheet (`scripts/generate_explosion_sprites.py`): one row by
/// [`ExplosionSprite`], `COLUMNS` square cells by row
const SPRITE_SHEET: &str = "explosions.png";
const CELL_SIZE: u32 = 192;
const COLUMNS: u32 = 16;
/// Nominal explosion animation duration (flash and debug display)
pub const ANIMATION_DURATION: f32 = 1.65;

/// How to play an explosion sprite sheet row
#[derive(Debug, Clone, Copy, PartialEq)]
struct Spec {
    frames: u32,
    frame_duration: f32,
    /// Sprite width, relative to the explosion stunned rayon diameter
    scale: f32,
}

fn spec(sprite: ExplosionSprite) -> Spec {
    match sprite {
        ExplosionSprite::Classic => Spec {
            frames: 11,
            frame_duration: 0.15,
            scale: 1.0,
        },
        ExplosionSprite::Fireball | ExplosionSprite::BlackSmoke => Spec {
            frames: 16,
            frame_duration: 0.12,
            scale: 1.2,
        },
        ExplosionSprite::Burst | ExplosionSprite::Flare => Spec {
            frames: 16,
            frame_duration: 0.11,
            scale: 1.4,
        },
        ExplosionSprite::Sparks | ExplosionSprite::Starburst => Spec {
            frames: 16,
            frame_duration: 0.11,
            scale: 1.6,
        },
    }
}

#[derive(Component)]
pub struct ExplosionAnimation {
    timer: Timer,
    /// Index of the animation first frame in the sprite sheet
    first: usize,
    frames: usize,
}

#[allow(clippy::too_many_arguments)]
pub fn spawn(
    commands: &mut Commands,
    assets: &AssetServer,
    layouts: &mut Assets<TextureAtlasLayout>,
    g: &GameConfig,
    files: &Files,
    position: WorldVec2,
    rayon: Meters,
    sprite: ExplosionSprite,
) {
    let layout = layouts.add(TextureAtlasLayout::from_grid(
        UVec2::splat(CELL_SIZE),
        COLUMNS,
        ExplosionSprite::ALL.len() as u32,
        None,
        None,
    ));
    let sprite_path = files.sprites().join(SPRITE_SHEET);
    tracing::debug!(name = "fx-explosion-spawn", path=?sprite_path, position=?position, sprite=?sprite);
    let image = assets.load(sprite_path);
    let position = ScreenVec2::from_(position, &g.w);
    let spec = spec(sprite);
    let size = rayon.pixels(&g.w) * 2. * spec.scale;
    let first = sprite.row() * COLUMNS as usize;

    commands.spawn((
        Sprite {
            custom_size: Some(Vec2::splat(size)),
            ..Sprite::from_atlas_image(
                image,
                TextureAtlas {
                    layout,
                    index: first,
                },
            )
        },
        Transform::from_xyz(position.x, position.y, Z_EXPLOSION),
        ExplosionAnimation {
            timer: Timer::from_seconds(spec.frame_duration, TimerMode::Repeating),
            first,
            frames: spec.frames as usize,
        },
    ));
}

pub fn animate(
    mut commands: Commands,
    time: Res<Time>,
    mut explosions: Query<(Entity, &mut ExplosionAnimation, &mut Sprite)>,
) {
    for (entity, mut animation, mut sprite) in &mut explosions {
        if !animation.timer.tick(time.delta()).just_finished() {
            continue;
        }
        let_some!(atlas = &mut sprite.texture_atlas, continue);
        if atlas.index + 1 >= animation.first + animation.frames {
            commands.entity(entity).despawn();
        } else {
            atlas.index += 1;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_spec_frames_fit_in_sheet_row() {
        for sprite in ExplosionSprite::ALL {
            // Given / When
            let spec = spec(sprite);

            // Then
            assert!(spec.frames >= 1 && spec.frames <= COLUMNS, "{sprite:?}");
        }
    }
}

#[cfg(feature = "debug")]
#[derive(Component)]
pub struct ExplosionDebugDisplay {
    timer: Timer,
    center: Vec2,
    kill_rayon: f32,
    stunned_rayon: f32,
    shrapnel_rayon: f32,
    destruction_rayon: f32,
    shrapnels: Vec<(Vec2, Vec2)>,
}

#[cfg(feature = "debug")]
pub fn spawn_debug(
    commands: &mut Commands,
    g: &GameConfig,
    debug: &oc_physics::fx::ExplosionDebug,
) {
    commands.spawn(ExplosionDebugDisplay {
        timer: Timer::from_seconds(ANIMATION_DURATION, TimerMode::Once),
        center: ScreenVec2::from_(debug.position, &g.w).into(),
        kill_rayon: debug.kill_rayon.pixels(&g.w),
        stunned_rayon: debug.stunned_rayon.pixels(&g.w),
        shrapnel_rayon: debug.shrapnel_rayon.pixels(&g.w),
        destruction_rayon: debug.destruction_rayon.pixels(&g.w),
        shrapnels: debug
            .shrapnels
            .iter()
            .map(|(a, b)| {
                (
                    ScreenVec2::from_(*a, &g.w).into(),
                    ScreenVec2::from_(*b, &g.w).into(),
                )
            })
            .collect(),
    });
}

#[cfg(feature = "debug")]
pub fn draw_debug(
    mut commands: Commands,
    time: Res<Time>,
    mut displays: Query<(Entity, &mut ExplosionDebugDisplay)>,
    mut gizmos: Gizmos,
) {
    for (entity, mut display) in &mut displays {
        if display.timer.tick(time.delta()).is_finished() {
            commands.entity(entity).despawn();
            continue;
        }

        let center = display.center;
        gizmos.circle_2d(center, display.kill_rayon, Color::srgb(1., 0., 0.));
        gizmos.circle_2d(center, display.stunned_rayon, Color::srgb(1., 0.6, 0.));
        gizmos.circle_2d(center, display.shrapnel_rayon, Color::srgb(1., 1., 0.));
        gizmos.circle_2d(center, display.destruction_rayon, Color::srgb(0.7, 0.3, 1.));

        for (a, b) in &display.shrapnels {
            gizmos.line_2d(*a, *b, Color::srgb(1., 1., 1.));
        }
    }
}
