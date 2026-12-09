use bevy::input::ButtonState;
use bevy::input::keyboard::KeyboardInput;
use bevy::prelude::*;

use crate::ingame::camera::WindowResizeWhenWorldMap;
#[cfg(feature = "debug")]
use crate::ingame::camera::debug::tile::ToggleShowTiles;
use crate::ingame::camera::map::SaveCurrentWindowCenterAsBattleCenter;
#[cfg(feature = "debug")]
use crate::ingame::debug::accuracy::ToggleShowAccuracy;
use crate::ingame::input::left_click::{LeftClickMode, LeftClickModeType, SetLeftClick};
use crate::ingame::lov::SpawnLovConfig;
use crate::ingame::squad::menu::contextual;
use crate::ingame::{
    BattlePhase, QuitHeightMap, RestoreBattleCenter, SwitchToBattleMap, SwitchToWorldMap,
};
use crate::ingame::{SwitchToHeightMap, camera};
use crate::menu::contextual::{ContextMenu, close::CloseContextMenu};
use crate::window::{ActiveWindow, ToggleWindow};

#[allow(clippy::too_many_arguments)]
pub fn on_key_press(
    mut commands: Commands,
    mut keyboard: MessageReader<KeyboardInput>,
    keys: Res<ButtonInput<KeyCode>>,
    camera: Res<camera::State>,
    phase: Res<State<BattlePhase>>,
    context_menus: Query<(), With<ContextMenu<contextual::Menu>>>,
    left_click: Res<State<LeftClickModeType>>,
    // Escape was pressed while a left click mode (ex. giving an order) was active: its press
    // cancels that mode, so its release must not open the battle menu
    mut escape_cancels_mode: Local<bool>,
) {
    let ctrl = keys.any_pressed([KeyCode::ControlLeft, KeyCode::ControlRight]);

    for event in keyboard.read() {
        match (event.state, event.key_code) {
            (ButtonState::Released, KeyCode::KeyV) => match camera.focus {
                camera::Focus::Battle => {
                    // TODO: display something to show to player start_z_plus (standup, crouched, ...)
                    let config = SpawnLovConfig::default();
                    commands.trigger(SetLeftClick(LeftClickMode::LineOfView(config)));
                }
                camera::Focus::Height | camera::Focus::World => {}
            },
            (ButtonState::Released, KeyCode::F1) => match camera.focus {
                camera::Focus::Battle => {
                    tracing::debug!("Trigger switch to world map (from battle map)");
                    commands.trigger(SaveCurrentWindowCenterAsBattleCenter);
                    commands.trigger(SwitchToWorldMap);
                    commands.trigger(WindowResizeWhenWorldMap);
                }
                camera::Focus::Height => {}
                camera::Focus::World => {
                    tracing::debug!("Trigger switch to battle map (from world map)");
                    commands.trigger(RestoreBattleCenter);
                    commands.trigger(SwitchToBattleMap);
                }
            },
            (ButtonState::Released, KeyCode::F2) => match camera.focus {
                camera::Focus::Battle => {
                    tracing::debug!("Trigger switch to height map (from battle map)");
                    commands.trigger(SaveCurrentWindowCenterAsBattleCenter);
                    commands.trigger(SwitchToHeightMap);
                }
                camera::Focus::Height => {
                    tracing::debug!("Trigger switch to battle map (from height map)");
                    commands.trigger(QuitHeightMap);
                    commands.trigger(RestoreBattleCenter);
                    commands.trigger(SwitchToBattleMap);
                }
                camera::Focus::World => {}
            },
            (ButtonState::Released, KeyCode::KeyF)
                if ctrl && matches!(phase.get(), BattlePhase::Deployment) =>
            {
                commands.trigger(ToggleWindow(ActiveWindow::Fight));
            }
            (ButtonState::Pressed, KeyCode::Escape) => {
                *escape_cancels_mode = !matches!(
                    left_click.get(),
                    LeftClickModeType::Select | LeftClickModeType::Dragging
                );
            }
            (ButtonState::Released, KeyCode::Escape) => {
                if std::mem::take(&mut *escape_cancels_mode) {
                    continue;
                }
                // Escape only closes contextual menus when there are some
                if !context_menus.is_empty() {
                    commands.trigger(CloseContextMenu::<contextual::Menu>::default());
                    continue;
                }
                commands.trigger(ToggleWindow(ActiveWindow::BattleMenu));
            }
            #[cfg(feature = "debug")]
            (ButtonState::Released, KeyCode::KeyI) if ctrl => {
                commands.trigger(ToggleShowAccuracy);
            }
            #[cfg(feature = "debug")]
            (ButtonState::Released, KeyCode::F11) => {
                commands.trigger(ToggleShowTiles);
            }
            #[cfg(feature = "debug")]
            (ButtonState::Released, KeyCode::F12) => {
                commands.trigger(ToggleWindow(ActiveWindow::Debug));
            }
            _ => {}
        }
    }
}
