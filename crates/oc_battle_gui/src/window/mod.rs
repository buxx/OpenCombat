//! Egui windows. Only one window is open at a time ([`ActiveWindow`] state). Each window owns its
//! UI state in its own resource (kept when closed) and its own `show` system, running only while
//! the window is active.
use bevy::prelude::*;

use crate::states::PointerIn;

#[cfg(feature = "debug")]
pub mod debug;
pub mod end;
pub mod fight;
pub mod menu;
pub mod widgets;

#[derive(States, Default, Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ActiveWindow {
    #[default]
    None,
    BattleMenu,
    Fight,
    BattleEnd,
    #[cfg(feature = "debug")]
    Debug,
}

/// Open the window, or close it if it is already open. Opening a window replaces the current one,
/// except battle end window which can't be closed.
#[derive(Debug, Event, Clone, Copy)]
pub struct ToggleWindow(pub ActiveWindow);

fn on_toggle_window(
    toggle: On<ToggleWindow>,
    current: Res<State<ActiveWindow>>,
    mut next: ResMut<NextState<ActiveWindow>>,
    mut pointer: ResMut<NextState<PointerIn>>,
) {
    match *current.get() {
        ActiveWindow::BattleEnd => return,
        current if current == toggle.0 => next.set(ActiveWindow::None),
        _ => next.set(toggle.0),
    }

    pointer.set(PointerIn::Battle);
}

pub struct WindowPlugin;

impl Plugin for WindowPlugin {
    fn build(&self, app: &mut App) {
        app.init_state::<ActiveWindow>()
            .add_observer(on_toggle_window)
            .add_plugins((menu::plugin, fight::plugin, end::plugin));

        #[cfg(feature = "debug")]
        app.add_plugins(debug::plugin);
    }
}
