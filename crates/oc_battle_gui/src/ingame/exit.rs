use bevy::{app::AppExit, prelude::*};
use oc_root::battle::ABORTED_EXIT_CODE;

use crate::ingame::BattlePhase;

/// Player exits the battle
#[derive(Debug, Event)]
pub struct ExitBattle;

pub(super) fn plugin(app: &mut App) {
    app.add_observer(on_exit_battle)
        .add_systems(Update, exit_on_close_requested);
}

/// Closing the window exits the battle like the exit button (progress not saved before battle
/// end). The error exit code takes precedence over the success one written when all windows are
/// closed.
fn exit_on_close_requested(
    mut commands: Commands,
    mut requested: MessageReader<bevy::window::WindowCloseRequested>,
) {
    if requested.read().count() > 0 {
        commands.trigger(ExitBattle);
    }
}

/// Exit before battle end doesn't save battle progress (see [`ABORTED_EXIT_CODE`]): server only
/// persists ended battles, and the launcher ignores aborted ones
fn on_exit_battle(
    _: On<ExitBattle>,
    mut exit: MessageWriter<AppExit>,
    phase: Res<State<BattlePhase>>,
) {
    let code = match phase.get() {
        BattlePhase::End => AppExit::Success,
        BattlePhase::Deployment | BattlePhase::Fight => AppExit::from_code(ABORTED_EXIT_CODE),
    };
    tracing::info!("Exit battle ({code:?})");
    exit.write(code);
}
