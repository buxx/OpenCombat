use bevy::prelude::*;
use oc_utils::bevy::button::{self, ButtonActive, ButtonColors};

use crate::{
    ingame::{
        BattlePhase,
        decor::{DecorsToggled, ToggleDecors},
    },
    window::{self, ToggleWindow},
};

const BUTTON_COLORS: ButtonColors = ButtonColors {
    normal: Color::srgb(0.25, 0.25, 0.25),
    hover: Color::srgb(0.4, 0.4, 0.4),
    active: Color::srgb(0.2, 0.4, 0.2),
};

#[derive(Component, Default, Clone)]
pub struct BattlePhaseButton;

#[derive(Component, Default, Clone)]
pub struct ActionButtonText;

#[derive(Component, Default, Clone)]
pub struct MenuButton;

#[derive(Component, Default, Clone)]
pub struct DecorButton;

pub fn actions(
    world: &crate::world::World,
    phase: &BattlePhase,
    decors_visible: bool,
) -> impl Scene {
    bsn! {
        Node {
            flex_direction: FlexDirection::Column,
            row_gap: px(2),
            height: percent(100),
            flex_shrink: 0.,
        }
        Children [
            BattlePhaseButton
            @battle_state_button(world, phase)
            on(on_battle_phase_click)
            --
            @{ super::morale::morale() }
            --
            @{ super::remaining::remaining() }
            --
            @{ bottom_buttons(decors_visible) }
        ]
    }
}

fn bottom_buttons(decors_visible: bool) -> impl Scene {
    bsn! {
        Node {
            margin: UiRect::top(auto()),
            column_gap: px(2),
        }
        Children [
            MenuButton
            @button("Menu", 1., false)
            on(on_menu_click)
            --
            DecorButton
            @button("T", 0., decors_visible)
            on(on_decor_click)
        ]
    }
}

fn button(label: &'static str, grow: f32, active: bool) -> impl Scene {
    let colors = BUTTON_COLORS;
    let bg = colors.base(active);
    let active = ButtonActive(active);

    bsn! {
        Node {
            flex_grow: grow,
            padding: UiRect::axes(px(12), px(6)),
            justify_content: JustifyContent::Center,
            align_items: AlignItems::Center,
        }
        BackgroundColor(bg)
        colors
        active
        on(button::on_hover)
        on(button::on_out)
        Children [
            Text(label)
            TextFont { font_size: px(12) }
            Pickable::IGNORE
        ]
    }
}

fn battle_state_button(_world: &crate::world::World, phase: &BattlePhase) -> impl Scene {
    let label = phase.hud_button_label();
    let colors = BUTTON_COLORS;
    let bg = colors.normal;

    bsn! {
        Node {
            padding: UiRect::axes(px(12), px(6)),
            justify_content: JustifyContent::Center,
            align_items: AlignItems::Center,
        }
        BackgroundColor(bg)
        colors
        on(button::on_hover)
        on(button::on_out)
        Children [
            ActionButtonText
            Text(label)
            TextFont { font_size: px(12) }
            Pickable::IGNORE
        ]
    }
}

fn on_menu_click(
    _: On<PointerClick>,
    mut commands: Commands,
    battle_menu: Res<window::menu::battle::BattleMenuWindow>,
) {
    let window = battle_menu
        .0
        .clone()
        .unwrap_or(window::menu::battle::Window);
    commands.trigger(ToggleWindow(window::Window::BattleMenu(window)));
}

fn on_decor_click(_: On<PointerClick>, mut commands: Commands) {
    commands.trigger(ToggleDecors);
}

/// Decor button is highlighted when decors are visible
pub fn on_decors_toggled(
    e: On<DecorsToggled>,
    mut commands: Commands,
    buttons: Query<Entity, With<DecorButton>>,
) {
    for button in &buttons {
        commands.entity(button).insert(ButtonActive(e.0));
    }
}

fn on_battle_phase_click(
    _: On<PointerClick>,
    mut commands: Commands,
    phase: Res<State<BattlePhase>>,
    fight_menu: Res<window::battle::fight::FightWindow>,
) {
    match phase.get() {
        BattlePhase::Deployment => {
            let window = fight_menu
                .0
                .clone()
                .unwrap_or(window::battle::fight::Window);
            commands.trigger(ToggleWindow(window::Window::Fight(window)));
        }
        BattlePhase::End => {}
        BattlePhase::Fight => {
            // FIXME: surrender
            tracing::debug!("Surrender");
        }
    }
}

pub fn update_fight_button(
    phase: Res<State<BattlePhase>>,
    mut text: Single<&mut Text, With<ActionButtonText>>,
) {
    text.0 = phase.hud_button_label().to_string();
}
