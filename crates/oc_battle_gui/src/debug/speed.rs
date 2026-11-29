use std::time::Duration;

use bevy::input::ButtonState;
use bevy::input::keyboard::{Key, KeyboardInput};
use bevy::prelude::*;
use bevy_egui::{EguiContexts, EguiPrimaryContextPass};
use oc_root::WorldConfig;

/// Available speeds, in tenths (like [`WorldConfig::speed_raw`]): x0.1 to x20
const SPEEDS: [u32; 8] = [1, 2, 5, 10, 20, 50, 100, 200];
/// How long chosen speed stays displayed
const DISPLAY_DURATION: Duration = Duration::from_secs(1);

pub struct SpeedPlugin;

impl Plugin for SpeedPlugin {
    fn build(&self, app: &mut App) {
        app.add_systems(Update, (on_speed_keys, hide_speed_text))
            .add_systems(EguiPrimaryContextPass, disable_egui_keyboard_zoom);
    }
}

/// Text displaying chosen speed, despawned when timer finishes
#[derive(Component)]
struct SpeedText(Timer);

/// `Some(true)` to accelerate, `Some(false)` to slow down
fn faster(event: &KeyboardInput) -> Option<bool> {
    match (&event.key_code, &event.logical_key) {
        (KeyCode::NumpadAdd | KeyCode::Equal, _) => Some(true),
        (KeyCode::NumpadSubtract | KeyCode::Minus, _) => Some(false),
        (_, Key::Character(c)) if c == "+" => Some(true),
        (_, Key::Character(c)) if c == "-" => Some(false),
        _ => None,
    }
}

fn on_speed_keys(
    mut commands: Commands,
    mut keyboard: MessageReader<KeyboardInput>,
    keys: Res<ButtonInput<KeyCode>>,
    texts: Query<Entity, With<SpeedText>>,
) {
    let ctrl = keys.any_pressed([KeyCode::ControlLeft, KeyCode::ControlRight]);
    let Some(faster) = keyboard
        .read()
        .filter(|event| ctrl && event.state == ButtonState::Pressed && !event.repeat)
        .filter_map(faster)
        .last()
    else {
        return;
    };

    let current = WorldConfig::speed_raw();
    let mut speeds = SPEEDS.into_iter();
    let raw = match faster {
        true => speeds.find(|speed| *speed > current),
        false => speeds.rev().find(|speed| *speed < current),
    }
    .unwrap_or(current);
    WorldConfig::set_speed(raw);
    let speed = raw as f32 / 10.;
    tracing::info!("Debug speed set to x{speed}");

    for entity in &texts {
        commands.entity(entity).despawn();
    }
    commands.spawn((
        SpeedText(Timer::new(DISPLAY_DURATION, TimerMode::Once)),
        Node {
            position_type: PositionType::Absolute,
            width: percent(100),
            height: percent(100),
            justify_content: JustifyContent::Center,
            align_items: AlignItems::Center,
            ..default()
        },
        GlobalZIndex(i32::MAX),
        Pickable::IGNORE,
        children![(
            Text::new(format!("Speed x{speed}")),
            TextFont {
                font_size: FontSize::Px(64.0),
                ..default()
            },
            TextShadow::default(),
            Pickable::IGNORE,
        )],
    ));
}

/// Egui zooms its ui on `Ctrl +` and `Ctrl -`: these shortcuts change speed instead
fn disable_egui_keyboard_zoom(mut contexts: EguiContexts) -> Result {
    contexts
        .ctx_mut()?
        .options_mut(|options| options.zoom_with_keyboard = false);
    Ok(())
}

fn hide_speed_text(
    mut commands: Commands,
    time: Res<Time>,
    mut texts: Query<(Entity, &mut SpeedText)>,
) {
    for (entity, mut text) in &mut texts {
        if text.0.tick(time.delta()).is_finished() {
            commands.entity(entity).despawn();
        }
    }
}
