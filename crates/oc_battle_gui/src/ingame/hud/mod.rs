use bevy::{
    input::mouse::{MouseScrollUnit, MouseWheel},
    prelude::*,
};
use oc_utils::let_some;

use crate::{
    ingame::{BattlePhase, decor::DecorsVisible},
    states::AppState,
};

pub mod actions;
pub mod minimap;
pub mod morale;
pub mod remaining;
pub mod squad;
pub mod squads;
pub mod supports;

pub const HUD_HEIGHT: f32 = 200.;
const GAP: f32 = 4.;
const SCROLL_LINE_PX: f32 = 20.;
const HUD_BG: Color = Color::srgba(0., 0., 0., 0.95);

#[derive(Component, Default, Clone)]
pub struct Hud;

pub struct HudPlugin;

impl Plugin for HudPlugin {
    fn build(&self, app: &mut App) {
        app.add_systems(OnEnter(AppState::InGame), spawn_hud)
            .add_systems(
                Update,
                (
                    squads::spawn_squad_cells,
                    supports::spawn_support_buttons,
                    scroll_under_cursor::<squads::SquadGrid>,
                    scroll_under_cursor::<squad::SquadDetails>,
                    squads::update_squad_behaviors,
                    squads::update_squad_status_colors,
                    squads::update_squad_member_squares,
                    squad::update_rows,
                    squad::outline_hovered_rows,
                    remaining::tick_remaining,
                    minimap::load_image,
                    minimap::update_squad_markers,
                    minimap::blink_squad_markers,
                    minimap::despawn_explosion_markers,
                    minimap::update_viewport,
                )
                    .run_if(in_state(AppState::InGame)),
            )
            .add_systems(
                Update,
                actions::blink_fight_button.run_if(in_state(BattlePhase::Deployment)),
            )
            .add_systems(
                Update,
                actions::blink_cease_fire_button.run_if(in_state(BattlePhase::Fight)),
            )
            .add_systems(OnExit(BattlePhase::Deployment), actions::reset_fight)
            .add_systems(OnEnter(BattlePhase::Fight), actions::update_fight_button)
            .add_systems(OnExit(BattlePhase::Fight), actions::reset_cease_fire)
            .init_resource::<remaining::Remaining>()
            .init_resource::<actions::FightPending>()
            .init_resource::<actions::CeaseFirePending>()
            .init_resource::<actions::CeaseFireRefusedAt>()
            .add_observer(actions::on_fight_requested)
            .add_observer(actions::on_cease_fire_requested)
            .add_observer(actions::on_cease_fire_refused)
            .add_observer(supports::on_set_support_count)
            .add_observer(supports::on_support_executed)
            .add_observer(minimap::on_support_explosion)
            .add_observer(squad::spawn_rows)
            .add_observer(squads::outline_selected_cells)
            .add_observer(morale::on_update_morale)
            .add_observer(remaining::on_update_remaining)
            .add_observer(actions::on_decors_toggled);
    }
}

fn spawn_hud(
    mut commands: Commands,
    existing: Query<(), With<Hud>>,
    world: Res<crate::world::World>,
    phase: Res<State<BattlePhase>>,
    decors_visible: Res<DecorsVisible>,
) {
    if existing.is_empty() {
        commands.spawn_scene(hud(&world, &phase, decors_visible.0));
    }
}

fn hud(world: &crate::world::World, phase: &BattlePhase, decors_visible: bool) -> impl Scene {
    bsn! {
        Hud
        Node {
            position_type: PositionType::Absolute,
            bottom: px(0),
            left: px(0),
            width: percent(100),
            height: px(HUD_HEIGHT),
            padding: UiRect::all(px(GAP)),
            column_gap: px(GAP),
        }
        BackgroundColor(HUD_BG)
        Children [
            @{ squads::squads_column() }
            --
            @{ squad::squad() }
            --
            @{ actions::actions(world, phase, decors_visible) }
            --
            @{ minimap::minimap() }
        ]
    }
}

fn scroll_under_cursor<T: Component>(
    mut wheel: MessageReader<MouseWheel>,
    mut node: Query<(&mut ScrollPosition, &ComputedNode, &UiGlobalTransform), With<T>>,
    window: Single<&Window>,
) {
    let_some!(cursor = window.physical_cursor_position(), return);
    let Ok((mut scroll, computed, transform)) = node.single_mut() else {
        return;
    };
    if !computed.contains_point(*transform, cursor) {
        return;
    }

    for event in wheel.read() {
        let dy = match event.unit {
            MouseScrollUnit::Line => event.y * SCROLL_LINE_PX,
            MouseScrollUnit::Pixel => event.y,
        };
        let max = (computed.content_size().y - computed.size().y).max(0.)
            * computed.inverse_scale_factor();
        scroll.y = (scroll.y - dy).clamp(0., max);
    }
}
