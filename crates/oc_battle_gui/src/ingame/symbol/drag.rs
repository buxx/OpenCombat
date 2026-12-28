use bevy::prelude::*;
use oc_individual::squad::SquadIndex;
use oc_network::{SquadMessage, ToServer};
use oc_root::geo::WorldVec2;
use oc_root::side::Side;
use oc_utils::polygon::Polygon;
use oc_world::spawn::SpawnZone;

use crate::ingame::BattlePhase;
use crate::ingame::spawn::OwnSpawnZone;
use crate::network::output::ToServerEvent;
use crate::states::PointerIn;
use crate::world::World;

/// Squad dragged by its symbol
#[derive(Debug, Resource, Default)]
pub struct SymbolDrag(pub Option<SquadIndex>);

impl SymbolDrag {
    pub fn dragging(&self, squad: SquadIndex) -> bool {
        self.0 == Some(squad)
    }
}

/// What the left button did this frame with symbols
#[derive(Debug, PartialEq)]
pub enum Gesture {
    None,
    /// Pressed: start dragging the symbol under cursor, if any
    Start,
    /// Released while dragging this squad: drop it under cursor
    Drop(SquadIndex),
}

/// Update drag state from the left button.
pub fn gesture(
    drag: &mut SymbolDrag,
    buttons: &ButtonInput<MouseButton>,
    phase: &BattlePhase,
    pointer: &PointerIn,
) -> Gesture {
    if buttons.just_released(MouseButton::Left) {
        return match drag.0.take() {
            Some(squad) if *phase == BattlePhase::Deployment => Gesture::Drop(squad),
            _ => Gesture::None,
        };
    }
    // Button released elsewhere (ex: in another view): drag is over
    if !buttons.pressed(MouseButton::Left) {
        drag.0 = None;
    }
    let start = buttons.just_pressed(MouseButton::Left)
        && *phase == BattlePhase::Deployment
        && *pointer == PointerIn::Battle;
    match start {
        true => Gesture::Start,
        false => Gesture::None,
    }
}

/// Own squad whose symbol (`size` pixels square, centered on window point) is under `cursor`.
pub fn under_cursor(
    world: &World,
    side: Side,
    cursor: Vec2,
    size: f32,
    symbols: impl Iterator<Item = (SquadIndex, Vec2)>,
) -> Option<SquadIndex> {
    symbols
        .filter(|(squad, _)| world.squad(*squad).is_some_and(|s| s.side == side))
        .filter(|(_, center)| {
            let delta = (cursor - *center).abs();
            delta.x <= size / 2. && delta.y <= size / 2.
        })
        .min_by(|(_, a), (_, b)| a.distance(cursor).total_cmp(&b.distance(cursor)))
        .map(|(squad, _)| squad)
}

/// Place `squad` leader at `point`, if in an own spawn zone
pub fn drop<'a>(
    commands: &mut Commands,
    squad: SquadIndex,
    point: WorldVec2,
    zones: impl IntoIterator<Item = &'a SpawnZone>,
) {
    if !zones.into_iter().any(|zone| zone.contains(point)) {
        tracing::trace!(name="symbol-drag-drop-outside-own-spawn", squad=?squad, point=?point);
        return;
    }

    tracing::trace!(name="symbol-drag-drop-set-leader-position", squad=?squad, point=?point);
    let message = SquadMessage::SetLeaderPosition(point);
    commands.trigger(ToServerEvent(ToServer::Squad(squad, message)));
}

pub type OwnZones<'w, 's> = Query<'w, 's, &'static SpawnZone, With<OwnSpawnZone>>;

#[cfg(test)]
mod tests {
    use super::*;

    fn press(buttons: &mut ButtonInput<MouseButton>) {
        buttons.clear();
        buttons.press(MouseButton::Left);
    }

    fn release(buttons: &mut ButtonInput<MouseButton>) {
        buttons.press(MouseButton::Left);
        buttons.clear();
        buttons.release(MouseButton::Left);
    }

    #[test]
    fn press_in_deployment_on_map_starts() {
        let mut drag = SymbolDrag::default();
        let mut buttons = ButtonInput::default();
        press(&mut buttons);

        let gesture = gesture(
            &mut drag,
            &buttons,
            &BattlePhase::Deployment,
            &PointerIn::Battle,
        );

        assert_eq!(gesture, Gesture::Start);
    }

    #[test]
    fn press_out_of_deployment_or_on_hud_does_not_start() {
        let mut drag = SymbolDrag::default();
        let mut buttons = ButtonInput::default();
        press(&mut buttons);

        for (phase, pointer) in [
            (BattlePhase::Fight, PointerIn::Battle),
            (BattlePhase::Deployment, PointerIn::Hud),
        ] {
            assert_eq!(
                gesture(&mut drag, &buttons, &phase, &pointer),
                Gesture::None
            );
        }
    }

    #[test]
    fn release_while_dragging_drops() {
        // Given
        let mut drag = SymbolDrag(Some(SquadIndex(3)));
        let mut buttons = ButtonInput::default();
        release(&mut buttons);

        // When
        let gesture = gesture(
            &mut drag,
            &buttons,
            &BattlePhase::Deployment,
            &PointerIn::Battle,
        );

        // Then
        assert_eq!(gesture, Gesture::Drop(SquadIndex(3)));
        assert_eq!(drag.0, None);
    }

    #[test]
    fn release_after_deployment_does_not_drop() {
        let mut drag = SymbolDrag(Some(SquadIndex(3)));
        let mut buttons = ButtonInput::default();
        release(&mut buttons);

        let gesture = gesture(&mut drag, &buttons, &BattlePhase::Fight, &PointerIn::Battle);

        assert_eq!(gesture, Gesture::None);
        assert_eq!(drag.0, None);
    }

    #[test]
    fn button_up_without_release_cancels_drag() {
        let mut drag = SymbolDrag(Some(SquadIndex(3)));
        let buttons = ButtonInput::default();

        gesture(
            &mut drag,
            &buttons,
            &BattlePhase::Deployment,
            &PointerIn::Battle,
        );

        assert_eq!(drag.0, None);
    }
}
