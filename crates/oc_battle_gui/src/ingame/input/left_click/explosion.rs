use bevy::prelude::*;
use oc_mod::{Mod, grenade::GrenadeIndex, shell::ShellIndex};
use oc_network::ToServer;
use oc_root::geo::WorldVec2;
use oc_root::{Wcfg, WcfgFrom};
use oc_utils::let_some;

use crate::cursor_to;
use crate::ingame::input::left_click::{LeftClick, LeftClickMode, SetLeftClick};
use crate::network::output::ToServerEvent;

/// What the debug explosion left click mode explodes
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum DebugExplosive {
    Shell(ShellIndex),
    Grenade(GrenadeIndex),
}

impl DebugExplosive {
    pub fn name<'a>(&self, mod_: &'a Mod) -> &'a str {
        match self {
            DebugExplosive::Shell(shell) => mod_.shell(*shell).name.as_str(),
            DebugExplosive::Grenade(grenade) => mod_.grenade(*grenade).name.as_str(),
        }
    }

    fn message(&self, point: WorldVec2) -> ToServer {
        match self {
            DebugExplosive::Shell(shell) => ToServer::DebugExplosion(*shell, point),
            DebugExplosive::Grenade(grenade) => ToServer::DebugGrenadeExplosion(*grenade, point),
        }
    }
}

pub fn system(
    mut commands: Commands,
    w: Res<Wcfg>,
    window: Single<&Window>,
    camera: Single<(&Camera, &GlobalTransform)>,
    buttons: Res<ButtonInput<MouseButton>>,
    keys: Res<ButtonInput<KeyCode>>,
    mode: Res<LeftClick>,
) {
    let_some!(w = &w.0, return);
    let LeftClickMode::Explosion(explosive) = &mode.0 else {
        return;
    };

    if keys.just_pressed(KeyCode::Escape) || buttons.just_pressed(MouseButton::Middle) {
        commands.trigger(SetLeftClick(LeftClickMode::Select));
        return;
    }

    if buttons.just_released(MouseButton::Left) {
        let_some!(cursor = window.cursor_position(), return);
        let point = cursor_to!(cursor, camera, w, WorldVec2);
        tracing::debug!("Debug explosion of {explosive:?} at {point:?}");
        commands.trigger(ToServerEvent(explosive.message(point)));
    }
}
