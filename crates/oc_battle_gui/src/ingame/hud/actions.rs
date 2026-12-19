use bevy::prelude::*;
use oc_network::ToServer;
use oc_utils::bevy::button::{self, ButtonActive, ButtonColors};

use crate::{
    ingame::{
        BattlePhase,
        decor::{DecorsToggled, ToggleDecors},
    },
    network::output::ToServerEvent,
    window::{ActiveWindow, ToggleWindow},
};

const BLINK_COLORS: [Color; 2] = [Color::WHITE, Color::srgb(1., 0.6, 0.)];
const BLINK_PERIOD_SECS: f32 = 0.5;
const CEASE_FIRE_REFUSED_COLOR: Color = Color::srgb(1., 0.15, 0.15);
const CEASE_FIRE_REFUSED_SECS: f32 = 1.;

/// A side asked to start the fight (the other human player must ask it too)
#[derive(Debug, Event)]
pub struct FightRequested;

#[derive(Debug, Default, Resource)]
pub struct FightPending(pub bool);

#[derive(Debug, Event)]
pub struct CeaseFireRequested;

#[derive(Debug, Default, Resource)]
pub struct CeaseFirePending(pub bool);

#[derive(Debug, Event)]
pub struct CeaseFireRefused;

#[derive(Debug, Default, Resource)]
pub struct CeaseFireRefusedAt(pub Option<f32>);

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

fn on_menu_click(_: On<PointerClick>, mut commands: Commands) {
    commands.trigger(ToggleWindow(ActiveWindow::BattleMenu));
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
        commands.entity(button).try_insert(ButtonActive(e.0));
    }
}

fn on_battle_phase_click(
    _: On<PointerClick>,
    mut commands: Commands,
    phase: Res<State<BattlePhase>>,
) {
    match phase.get() {
        BattlePhase::Deployment => {
            commands.trigger(ToggleWindow(ActiveWindow::Fight));
        }
        BattlePhase::End => {}
        BattlePhase::Fight => {
            commands.trigger(ToServerEvent(ToServer::CeaseFire));
        }
    }
}

pub fn update_fight_button(
    phase: Res<State<BattlePhase>>,
    mut text: Single<&mut Text, With<ActionButtonText>>,
) {
    text.0 = phase.hud_button_label().to_string();
}

pub fn on_fight_requested(_: On<FightRequested>, mut pending: ResMut<FightPending>) {
    pending.0 = true;
}

pub fn blink_fight_button(
    time: Res<Time>,
    pending: Res<FightPending>,
    mut color: Single<&mut TextColor, With<ActionButtonText>>,
) {
    color.0 = blink_color(pending.0, time.elapsed_secs());
}

pub fn reset_fight(
    mut pending: ResMut<FightPending>,
    mut color: Single<&mut TextColor, With<ActionButtonText>>,
) {
    pending.0 = false;
    color.0 = BLINK_COLORS[0];
}

fn blink_color(pending: bool, now: f32) -> Color {
    let phase = match pending {
        true => (now / BLINK_PERIOD_SECS) as usize % 2,
        false => 0,
    };
    BLINK_COLORS[phase]
}

pub fn on_cease_fire_requested(_: On<CeaseFireRequested>, mut pending: ResMut<CeaseFirePending>) {
    pending.0 = true;
}

pub fn on_cease_fire_refused(
    _: On<CeaseFireRefused>,
    time: Res<Time>,
    mut refused: ResMut<CeaseFireRefusedAt>,
) {
    refused.0 = Some(time.elapsed_secs());
}

pub fn blink_cease_fire_button(
    time: Res<Time>,
    pending: Res<CeaseFirePending>,
    refused: Res<CeaseFireRefusedAt>,
    mut color: Single<&mut TextColor, With<ActionButtonText>>,
) {
    let now = time.elapsed_secs();
    if refused
        .0
        .is_some_and(|at| now - at < CEASE_FIRE_REFUSED_SECS)
    {
        color.0 = CEASE_FIRE_REFUSED_COLOR;
        return;
    }

    color.0 = blink_color(pending.0, now);
}

pub fn reset_cease_fire(
    mut pending: ResMut<CeaseFirePending>,
    mut refused: ResMut<CeaseFireRefusedAt>,
    mut color: Single<&mut TextColor, With<ActionButtonText>>,
) {
    pending.0 = false;
    refused.0 = None;
    color.0 = BLINK_COLORS[0];
}
