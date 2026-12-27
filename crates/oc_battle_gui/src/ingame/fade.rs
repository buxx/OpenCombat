//! Cross fade when switching between battle, height and world maps.
//!
//! A switch first captures the window (screenshot) and displays the capture over everything,
//! then applies the switch behind it (cameras and map entities are replaced), waits for the new
//! view to be ready (its images loaded, some frames rendered) and makes the capture transparent:
//! the old view fades into the new one. The frames where the new view is incomplete (no camera
//! yet, missing textures, untextured meshes) are never seen.

use bevy::asset::RenderAssetUsages;
use bevy::prelude::*;
use bevy::render::render_resource::TextureFormat;
use bevy::render::view::screenshot::{Screenshot, ScreenshotCaptured};

use crate::ingame::camera;
use crate::ingame::input::map_switch::{self, MapSwitch};
use crate::states::AppState;

/// Duration of the capture fade out (old view into new one)
const FADE_DURATION: f32 = 0.15;
/// Consecutive frames the new view must be ready before fading (new pipelines, shadows, state
/// transitions take some frames to be effective)
const READY_FRAMES: u32 = 2;
/// Fade even if the new view is not ready after this duration
const MAX_WAIT: f32 = 2.;
/// Switch without capture if it is not received after this duration (ex. minimized window)
const MAX_CAPTURE: f32 = 0.5;
/// Max frame duration accounted in the fade (frames around the switch can be long: mesh
/// generation)
const MAX_FRAME: f32 = 1. / 30.;

/// Ask a map switch (through a fade). Ignored if another one is running.
#[derive(Debug, Event)]
pub struct FadeToMap(pub MapSwitch);

#[derive(Debug, Default, Resource)]
pub struct Fade(Phase);

#[derive(Debug, Default)]
enum Phase {
    #[default]
    Idle,
    /// Window capture requested (`screenshot` entity), old view is still displayed
    Capture {
        switch: MapSwitch,
        screenshot: Entity,
        elapsed: f32,
    },
    /// Switch applied, capture hides the new view until it is ready
    Wait { elapsed: f32, ready_frames: u32 },
    /// Capture becomes transparent
    In { elapsed: f32 },
}

impl Fade {
    /// Capture overlay opacity
    fn alpha(&self) -> f32 {
        match &self.0 {
            Phase::Idle | Phase::Capture { .. } => 0.,
            Phase::Wait { .. } => 1.,
            Phase::In { elapsed } => 1. - (elapsed / FADE_DURATION).clamp(0., 1.),
        }
    }

    /// A view (old one while capturing, new one while fading) is visible: its animations (enter
    /// moves, zooms) can run
    fn revealing(&self) -> bool {
        !matches!(self.0, Phase::Wait { .. })
    }
}

/// Run condition: no map switch is hiding the view
pub fn revealing(fade: Res<Fade>) -> bool {
    fade.revealing()
}

#[derive(Component)]
struct Overlay;

pub fn plugin(app: &mut App) {
    app.init_resource::<Fade>()
        .add_observer(on_fade_to_map)
        .add_systems(OnEnter(AppState::InGame), spawn_overlay)
        .add_systems(Update, fade.run_if(in_state(AppState::InGame)));
}

fn spawn_overlay(mut commands: Commands) {
    commands.spawn((
        Overlay,
        Node {
            position_type: PositionType::Absolute,
            width: Val::Percent(100.),
            height: Val::Percent(100.),
            ..default()
        },
        // Above everything (HUD included)
        GlobalZIndex(i32::MAX),
        ImageNode::default(),
        Visibility::Hidden,
        Pickable::IGNORE,
    ));
}

fn on_fade_to_map(event: On<FadeToMap>, mut commands: Commands, mut fade: ResMut<Fade>) {
    if !matches!(fade.0, Phase::Idle) {
        tracing::debug!("Ignore map switch {:?}: a switch is running", event.0);
        return;
    }
    tracing::debug!("Capture window to switch map ({:?})", event.0);
    let screenshot = commands
        .spawn(Screenshot::primary_window())
        .observe(on_captured)
        .id();
    fade.0 = Phase::Capture {
        switch: event.0.clone(),
        screenshot,
        elapsed: 0.,
    };
}

/// Capture is displayed and the switch applied in the same frame: the new view is never seen
/// before the capture covers it
fn on_captured(
    captured: On<ScreenshotCaptured>,
    mut commands: Commands,
    mut fade: ResMut<Fade>,
    mut state: ResMut<camera::State>,
    mut images: ResMut<Assets<Image>>,
    overlay: Single<(&mut ImageNode, &mut Visibility), With<Overlay>>,
) {
    let Phase::Capture { screenshot, .. } = &fade.0 else {
        return;
    };
    if *screenshot != captured.entity {
        return;
    }
    let Phase::Capture { switch, .. } = std::mem::take(&mut fade.0) else {
        return;
    };

    let (mut node, mut visibility) = overlay.into_inner();
    node.image = images.add(displayable(captured.image.clone()));
    node.color = Color::WHITE;
    *visibility = Visibility::Inherited;

    tracing::debug!("Apply map switch {switch:?} (behind capture)");
    map_switch::apply(&mut commands, &mut state, switch);
    fade.0 = Phase::Wait {
        elapsed: 0.,
        ready_frames: 0,
    };
}

/// Captured image is only in main world and may have a not sRGB format (window surface
/// format, which already holds sRGB encoded colors)
fn displayable(mut image: Image) -> Image {
    image.asset_usage = RenderAssetUsages::RENDER_WORLD;
    let format = &mut image.texture_descriptor.format;
    *format = match *format {
        TextureFormat::Bgra8Unorm => TextureFormat::Bgra8UnormSrgb,
        TextureFormat::Rgba8Unorm => TextureFormat::Rgba8UnormSrgb,
        format => format,
    };
    image
}

#[allow(clippy::too_many_arguments)]
fn fade(
    mut commands: Commands,
    time: Res<Time<Real>>,
    mut fade: ResMut<Fade>,
    mut state: ResMut<camera::State>,
    assets: Res<AssetServer>,
    materials: Res<Assets<StandardMaterial>>,
    sprites: Query<&Sprite>,
    meshes: Query<&MeshMaterial3d<StandardMaterial>>,
    overlay: Single<(&mut ImageNode, &mut Visibility), With<Overlay>>,
) {
    let dt = time.delta_secs().min(MAX_FRAME);

    match &mut fade.0 {
        Phase::Idle => {}
        Phase::Capture { elapsed, .. } => {
            *elapsed += time.delta_secs();
            if *elapsed >= MAX_CAPTURE
                && let Phase::Capture { switch, .. } = std::mem::take(&mut fade.0)
            {
                tracing::warn!("Map switch: no window capture after {MAX_CAPTURE}s, switch anyway");
                map_switch::apply(&mut commands, &mut state, switch);
            }
        }
        Phase::Wait {
            elapsed,
            ready_frames,
        } => {
            *elapsed += time.delta_secs();
            if view_ready(&assets, &materials, &sprites, &meshes) {
                *ready_frames += 1;
            } else {
                *ready_frames = 0;
            }
            if *ready_frames >= READY_FRAMES || *elapsed >= MAX_WAIT {
                if *elapsed >= MAX_WAIT {
                    tracing::warn!("Map switch: view not ready after {MAX_WAIT}s, show it anyway");
                }
                tracing::debug!("Fade capture into switched map");
                fade.0 = Phase::In { elapsed: 0. };
            }
        }
        Phase::In { elapsed } => {
            *elapsed += dt;
            if *elapsed >= FADE_DURATION {
                fade.0 = Phase::Idle;
            }
        }
    }

    let (mut node, mut visibility) = overlay.into_inner();
    let alpha = fade.alpha();
    if alpha > 0. {
        node.color = Color::WHITE.with_alpha(alpha);
    } else if *visibility != Visibility::Hidden {
        *visibility = Visibility::Hidden;
        // Release the capture
        node.image = Handle::default();
    }
}

/// Images of displayed sprites (battle and world maps) and textures of 3D meshes (height map)
/// are loaded. Entities of other maps are also checked: they are loaded too.
fn view_ready(
    assets: &AssetServer,
    materials: &Assets<StandardMaterial>,
    sprites: &Query<&Sprite>,
    meshes: &Query<&MeshMaterial3d<StandardMaterial>>,
) -> bool {
    let loaded = |id: AssetId<Image>| {
        // Images not loaded by the asset server (ex. generated) are ready
        assets.get_load_state(id).is_none() || assets.is_loaded_with_dependencies(id)
    };
    let sprites_ready = sprites.iter().all(|sprite| loaded(sprite.image.id()));
    let meshes_ready = meshes.iter().all(|material| {
        materials.get(&material.0).is_some_and(|material| {
            material
                .base_color_texture
                .as_ref()
                .is_none_or(|texture| loaded(texture.id()))
        })
    });
    sprites_ready && meshes_ready
}

#[cfg(test)]
mod tests {
    use super::*;

    fn capture() -> Fade {
        Fade(Phase::Capture {
            switch: MapSwitch::BattleToWorld,
            screenshot: Entity::PLACEHOLDER,
            elapsed: 0.,
        })
    }

    fn wait() -> Fade {
        Fade(Phase::Wait {
            elapsed: 0.,
            ready_frames: 0,
        })
    }

    #[test]
    fn capture_covers_new_view_then_fades() {
        assert_eq!(Fade(Phase::Idle).alpha(), 0.);
        // Old view is displayed while capturing
        assert_eq!(capture().alpha(), 0.);
        assert_eq!(wait().alpha(), 1.);
        assert_eq!(Fade(Phase::In { elapsed: 0. }).alpha(), 1.);
        let half = Fade(Phase::In {
            elapsed: FADE_DURATION / 2.,
        });
        assert!((half.alpha() - 0.5).abs() < 1e-5);
        let end = Fade(Phase::In {
            elapsed: FADE_DURATION,
        });
        assert_eq!(end.alpha(), 0.);
    }

    #[test]
    fn animations_wait_for_the_new_view_to_be_shown() {
        assert!(Fade(Phase::Idle).revealing());
        assert!(capture().revealing());
        assert!(!wait().revealing());
        assert!(Fade(Phase::In { elapsed: 0. }).revealing());
    }

    #[test]
    fn capture_is_displayable_in_srgb() {
        // Given
        let image = Image::new_fill(
            default(),
            bevy::render::render_resource::TextureDimension::D2,
            &[0, 0, 0, 255],
            TextureFormat::Bgra8Unorm,
            RenderAssetUsages::MAIN_WORLD,
        );

        // When
        let image = displayable(image);

        // Then
        assert_eq!(
            image.texture_descriptor.format,
            TextureFormat::Bgra8UnormSrgb
        );
        assert!(image.asset_usage.contains(RenderAssetUsages::RENDER_WORLD));
    }
}
