use crate::{
    ingame::{camera::GoToPoint, hud::GAP, state::SelectionUpdated},
    sprites::SpriteRect,
    states::GameConfig,
    world::World,
};

use crate::utils::hover::Hovered;
use bevy::prelude::*;
use oc_individual::{Individual, IndividualIndex, Status};
use oc_mod::{Mod, grenade::GrenadeNature, illustration::IllustrationKind, vehicle::CrewRole};
use oc_root::behavior::FatigueState;
use oc_root::files::Files;
use oc_utils::bevy::EntityMapping;
use oc_utils::{every, let_ok, let_some};
use oc_world_server::individual::mortar::assistant::MORTAR_ASSISTANT_DISTANCE;
use std::time::Duration;

const ROW_BG: Color = Color::srgb(0.2, 0.25, 0.2);
const STATUS_OPERATIONAL_BG: Color = Color::srgb(0.1, 0.5, 0.15);
const STATUS_STUNNED_BG: Color = Color::srgba(1.0, 0.55, 0.0, 0.3);
const STATUS_DEAD_BG: Color = Color::srgb(0.5, 0., 0.);
pub const HOVER_COLOR: Color = Color::srgb(0.6, 0.8, 1.0);
const FATIGUE_OK_COLOR: Color = Color::srgb(0.6, 0.9, 0.6);
const FATIGUE_FATIGUED_COLOR: Color = Color::srgb(1.0, 0.75, 0.3);
const FATIGUE_EXHAUSTED_COLOR: Color = Color::srgb(1.0, 0.3, 0.3);
const PINNED_COLOR: Color = Color::srgb(1.0, 0.9, 0.1);
const ROW_HEIGHT: f32 = 32.;
const COLUMNS_WIDTH: f32 = 350.;
const INDIVIDUAL_ICON_WIDTH: f32 = 30.;
const INDIVIDUAL_ICON_HEIGHT: f32 = 30.;
const WEAPON_NAME_MAX_CHARS: usize = 14;
const AMMO_COLUMN_WIDTH: f32 = 68.;
const WEAPONS_COLUMN_WIDTH: f32 = 85.;
const ROW_PADDING: f32 = 2.;
const ROW_GAP: f32 = 4.;
const NAME_COLUMN_WIDTH: f32 = COLUMNS_WIDTH
    - 2. * ROW_PADDING
    - INDIVIDUAL_ICON_WIDTH
    - AMMO_COLUMN_WIDTH
    - WEAPONS_COLUMN_WIDTH
    - 3. * ROW_GAP;

#[derive(Component, Default, Clone)]
pub struct SquadDetails;

#[derive(Component)]
pub struct IndividualRow(pub IndividualIndex);

#[derive(Component, Default, Clone)]
pub struct IndividualGrenadesText(pub Option<IndividualIndex>);

#[derive(Component, Default, Clone)]
pub struct IndividualNameText(pub Option<IndividualIndex>);

#[derive(Component, Default, Clone)]
pub struct IndividualStatusText(pub Option<IndividualIndex>);

#[derive(Component, Default, Clone)]
pub struct IndividualFatigueText(pub Option<IndividualIndex>);

#[derive(Component, Default, Clone)]
pub struct IndividualKiaText(pub Option<IndividualIndex>);

#[derive(Component, Default, Clone)]
pub struct IndividualRoundsText(pub Option<IndividualIndex>);

#[derive(Component, Default, Clone)]
pub struct IndividualSecondaryWeaponText(pub Option<IndividualIndex>);

pub fn squad() -> impl Scene {
    bsn! {
        SquadDetails
        Node {
            width: px(COLUMNS_WIDTH),
            height: percent(100),
            flex_shrink: 0.,
            flex_direction: FlexDirection::Column,
            row_gap: px(GAP / 2.),
            overflow: Overflow::scroll_y(),
        }
    }
}

fn row(
    g: &oc_network::GameConfig,
    files: &Files,
    world: &World,
    i: IndividualIndex,
    individual: &Individual,
) -> impl Scene {
    let sprites = files.sprites();
    let sprite = sprites.join("illustrations.png");
    let kind = IllustrationKind::IngameIndividual;
    let illustration = g.mod_.illustration(kind, individual.illustration);
    let rect = illustration.inner().rect();
    let action = status_label(g, world, i, individual);
    let kia_visibility = kia_visibility(individual.status);
    let rounds = rounds_label(&g.mod_, world, individual);
    let status_color = status_color(individual.status);
    let fatigue = fatigue_label(g, individual);
    let fatigue_color = fatigue_color(g, individual);
    let grenades = grenades_label(&g.mod_, individual);
    let primary_name = weapon_name(&g.mod_, individual.weapons.primary.as_ref());
    let secondary_name = secondary_label(&g.mod_, world, i, individual);

    bsn! {
        Node {
            width: percent(100),
            height: px(ROW_HEIGHT),
            flex_shrink: 0.,
            justify_content: JustifyContent::Start,
            align_items: AlignItems::Start,
            column_gap: px(ROW_GAP),
            padding: UiRect::horizontal(px(ROW_PADDING)),
        }
        BackgroundColor(ROW_BG)
        on(on_hover)
        on(on_out)
        on(on_click)
        Children [
            // Icon
            Node { width: px(INDIVIDUAL_ICON_WIDTH), height: px(INDIVIDUAL_ICON_HEIGHT), flex_shrink: 0. }
            ImageNode { image: sprite, rect: {Some(rect)} }
            Pickable::IGNORE
            Children [
                IndividualKiaText(i)
                Node { position_type: PositionType::Absolute, left: px(0), top: px(8) }
                Text("K.I.A")
                TextFont { font_size: px(11) }
                TextColor(Color::srgb(1.0, 0.1, 0.1))
                kia_visibility
                Pickable::IGNORE
            ]
            --
            // Name and status
            Node {
                width: px(NAME_COLUMN_WIDTH),
                flex_shrink: 0.,
                flex_direction: FlexDirection::Column,
                overflow: Overflow::clip_x(),
            }
            Pickable::IGNORE
            Children [
                // Name and fatigue
                Node { flex_direction: FlexDirection::Row, column_gap: px(4) }
                Pickable::IGNORE
                Children [
                    IndividualNameText(i)
                    Text({format!("Individual {}", i.0)})
                    TextFont { font_size: px(11) }
                    TextLayout { linebreak: LineBreak::NoWrap }
                    BackgroundColor(status_color)
                    Pickable::IGNORE
                    --
                    IndividualFatigueText(i)
                    Text(fatigue)
                    TextFont { font_size: px(11) }
                    TextLayout { linebreak: LineBreak::NoWrap }
                    TextColor(fatigue_color)
                    Pickable::IGNORE
                ]
                --
                // Status
                IndividualStatusText(i)
                Text(action)
                TextFont { font_size: px(11) }
                TextLayout { linebreak: LineBreak::NoWrap }
                TextColor(Color::srgb(0.3, 0.5, 1.0))
                Pickable::IGNORE
            ]
            --
            // Ammunition count and weapons
            Node { flex_direction: FlexDirection::Row, column_gap: px(ROW_GAP), flex_shrink: 0. }
            Pickable::IGNORE
            Children [
                // Ammunition count
                Node {
                    width: px(AMMO_COLUMN_WIDTH),
                    flex_shrink: 0.,
                    flex_direction: FlexDirection::Column,
                    overflow: Overflow::clip_x(),
                }
                Pickable::IGNORE
                Children [
                    IndividualRoundsText(i)
                    Text(rounds)
                    TextFont { font_size: px(10) }
                    TextLayout { linebreak: LineBreak::NoWrap }
                    Pickable::IGNORE
                    --
                    IndividualGrenadesText(i)
                    Text(grenades)
                    TextFont { font_size: px(10) }
                    TextLayout { linebreak: LineBreak::NoWrap }
                    Pickable::IGNORE
                ]
                --
                // Weapons
                Node { width: px(WEAPONS_COLUMN_WIDTH), flex_shrink: 0., flex_direction: FlexDirection::Column }
                Pickable::IGNORE
                Children [
                    Text(primary_name)
                    TextFont { font_size: px(10) }
                    Pickable::IGNORE
                    --
                    IndividualSecondaryWeaponText(i)
                    Text(secondary_name)
                    TextFont { font_size: px(10) }
                    TextColor(Color::srgb(1.0, 0.75, 0.3))
                    Pickable::IGNORE
                ]
            ]
        ]
    }
}

pub fn spawn_rows(
    selection: On<SelectionUpdated>,
    mut commands: Commands,
    world: Res<World>,
    mut details: Query<(Entity, &mut ScrollPosition), With<SquadDetails>>,
    rows: Query<Entity, With<IndividualRow>>,
    g: Res<GameConfig>,
    files: Res<crate::states::GuiFiles>,
) {
    let_some!(g = &g.0, return);
    let_some!(files = &files.0, return);

    for row in &rows {
        commands.entity(row).despawn();
    }

    let_ok!((details, mut scroll) = details.single_mut(), return);
    scroll.y = 0.;
    let_some!(squad = selection.selected_squads.first().copied(), return);
    let_some!(squad = world.squad(squad), return);

    for i in squad.members.iter().copied() {
        let_some!(individual = world.individual(i), continue);

        commands
            .spawn_scene(row(g, files, &world, i, individual))
            .insert((IndividualRow(i), ChildOf(details)));
    }
}

type StatusTexts<'w, 's> = Query<
    'w,
    's,
    (&'static IndividualStatusText, &'static mut Text),
    (
        Without<IndividualRoundsText>,
        Without<IndividualGrenadesText>,
        Without<IndividualFatigueText>,
        Without<IndividualSecondaryWeaponText>,
    ),
>;
type RoundsTexts<'w, 's> = Query<
    'w,
    's,
    (&'static IndividualRoundsText, &'static mut Text),
    (
        Without<IndividualStatusText>,
        Without<IndividualGrenadesText>,
        Without<IndividualFatigueText>,
        Without<IndividualSecondaryWeaponText>,
    ),
>;
type GrenadesTexts<'w, 's> = Query<
    'w,
    's,
    (&'static IndividualGrenadesText, &'static mut Text),
    (
        Without<IndividualStatusText>,
        Without<IndividualRoundsText>,
        Without<IndividualFatigueText>,
        Without<IndividualSecondaryWeaponText>,
    ),
>;
type FatigueTexts<'w, 's> = Query<
    'w,
    's,
    (
        &'static IndividualFatigueText,
        &'static mut Text,
        &'static mut TextColor,
    ),
    (
        Without<IndividualStatusText>,
        Without<IndividualRoundsText>,
        Without<IndividualGrenadesText>,
        Without<IndividualSecondaryWeaponText>,
    ),
>;
type SecondaryWeaponTexts<'w, 's> = Query<
    'w,
    's,
    (&'static IndividualSecondaryWeaponText, &'static mut Text),
    (
        Without<IndividualStatusText>,
        Without<IndividualRoundsText>,
        Without<IndividualGrenadesText>,
        Without<IndividualFatigueText>,
    ),
>;

#[allow(clippy::too_many_arguments)]
pub fn update_rows(
    world: Res<World>,
    g: Res<GameConfig>,
    mut texts: StatusTexts,
    mut rounds: RoundsTexts,
    mut grenades: GrenadesTexts,
    mut fatigues: FatigueTexts,
    mut secondaries: SecondaryWeaponTexts,
    mut names: Query<(&IndividualNameText, &mut BackgroundColor)>,
    mut kias: Query<(&IndividualKiaText, &mut Visibility)>,
    time: Res<Time>,
    mut timer: Local<Option<Timer>>,
) {
    let_some!(g = &g.0, return);
    every!(timer, time, Duration::from_secs(1));

    for (individual, mut text) in &mut texts {
        let_some!(i = individual.0, continue);
        let_some!(individual = world.individual(i), continue);
        text.0 = status_label(g, &world, i, individual);
    }

    for (individual, mut visibility) in &mut kias {
        let_some!(individual = individual.0, continue);
        let_some!(individual = world.individual(individual), continue);
        *visibility = kia_visibility(individual.status);
    }

    for (individual, mut bg) in &mut names {
        let_some!(individual = individual.0, continue);
        let_some!(individual = world.individual(individual), continue);
        bg.0 = status_color(individual.status);
    }

    for (individual, mut text) in &mut rounds {
        let_some!(individual = individual.0, continue);
        let_some!(individual = world.individual(individual), continue);
        text.0 = rounds_label(&g.mod_, &world, individual);
    }

    for (individual, mut text) in &mut grenades {
        let_some!(individual = individual.0, continue);
        let_some!(individual = world.individual(individual), continue);
        text.0 = grenades_label(&g.mod_, individual);
    }

    for (individual, mut text, mut color) in &mut fatigues {
        let_some!(individual = individual.0, continue);
        let_some!(individual = world.individual(individual), continue);
        text.0 = fatigue_label(g, individual);
        color.0 = fatigue_color(g, individual);
    }

    for (individual, mut text) in &mut secondaries {
        let_some!(i = individual.0, continue);
        let_some!(individual = world.individual(i), continue);
        text.0 = secondary_label(&g.mod_, &world, i, individual);
    }
}

/// Pinned: suppressed enough to hide instead of executing orders (same threshold as server)
fn pinned(g: &oc_network::GameConfig, individual: &Individual) -> bool {
    individual.suppress >= g.w.individual_suppress_limit_hide()
}

/// Fatigue label, replaced by "Pinned" when individual is pinned
fn fatigue_label(g: &oc_network::GameConfig, individual: &Individual) -> String {
    match individual.status {
        Status::Dead => String::new(),
        Status::Operational | Status::Stunned(_) if pinned(g, individual) => "Pinned".to_string(),
        Status::Operational | Status::Stunned(_) => {
            individual.fatigue_state().hud_label().to_string()
        }
    }
}

fn fatigue_color(g: &oc_network::GameConfig, individual: &Individual) -> Color {
    if pinned(g, individual) {
        return PINNED_COLOR;
    }
    match individual.fatigue_state() {
        FatigueState::Ok => FATIGUE_OK_COLOR,
        FatigueState::Fatigued => FATIGUE_FATIGUED_COLOR,
        FatigueState::Exhausted => FATIGUE_EXHAUSTED_COLOR,
    }
}

fn grenades_label(mod_: &Mod, individual: &Individual) -> String {
    let (mut frag, mut smoke) = (0, 0);
    for grenade in &individual.weapons.grenades {
        match mod_.grenade(*grenade).nature {
            GrenadeNature::Frag => frag += 1,
            GrenadeNature::Smoke => smoke += 1,
        }
    }
    format!("gr. {frag} sm. {smoke}")
}

fn weapon_name(mod_: &Mod, weapon: Option<&oc_individual::Weapon>) -> String {
    weapon
        .map(|w| truncate(mod_.weapon(w.i).name(), WEAPON_NAME_MAX_CHARS))
        .unwrap_or_default()
}

/// Support weapon (mortar) label if any, else anti-tank weapon name
fn secondary_label(
    mod_: &Mod,
    world: &World,
    i: IndividualIndex,
    individual: &Individual,
) -> String {
    match individual.weapons.support.as_ref() {
        Some(support) => support_label(mod_, world, i, support),
        None => weapon_name(mod_, individual.weapons.anti_tank.as_ref()),
    }
}

/// Support weapon (mortar) name, deployed state and bombs carried by its squad mates
fn support_label(
    mod_: &Mod,
    world: &World,
    i: IndividualIndex,
    support: &oc_individual::Weapon,
) -> String {
    let name = weapon_name(mod_, Some(support));
    let compatibles = mod_.weapon(support.i).magazines();
    let shells = world
        .individual_squad(i)
        .map(|(_, squad)| {
            squad
                .members
                .iter()
                .filter_map(|i| world.individual(*i))
                .filter(|member| member.can_act())
                .flat_map(|member| member.magazines.iter())
                .filter(|m| compatibles.iter().any(|c| c.index() == **m))
                .count()
        })
        .unwrap_or(0)
        + support.filled_count as usize;
    let deployed = if support.deployed { ", ready" } else { "" };
    format!("{name} ({shells} shells{deployed})")
}

fn truncate(value: &str, max: usize) -> String {
    if value.chars().count() <= max {
        return value.to_string();
    }
    let mut cut: String = value.chars().take(max - 1).collect();
    cut = cut.trim_end().to_string();
    cut.push('.');
    cut
}

/// Outline rows of hovered individuals (hovered on battle or through their row)
pub fn outline_hovered_rows(
    mut commands: Commands,
    rows: Query<(Entity, &IndividualRow, Has<Outline>)>,
    individuals: Res<EntityMapping<IndividualIndex>>,
    hovered: Query<&Hovered>,
) {
    for (row, individual, outlined) in &rows {
        let is_hovered = individuals
            .get(&individual.0)
            .and_then(|entity| hovered.get(*entity).ok())
            .is_some_and(|h| **h);
        match (is_hovered, outlined) {
            (true, false) => {
                commands
                    .entity(row)
                    .try_insert(Outline::new(px(1), Val::ZERO, HOVER_COLOR));
            }
            (false, true) => {
                commands.entity(row).try_remove::<Outline>();
            }
            _ => {}
        }
    }
}

fn on_hover(
    e: On<PointerOver>,
    rows: Query<&IndividualRow>,
    individuals: Res<EntityMapping<IndividualIndex>>,
    mut hovered: Query<&mut Hovered>,
) {
    let_ok!(row = rows.get(e.entity), return);
    let_some!(entity = individuals.get(&row.0), return);
    let_ok!(mut h = hovered.get_mut(*entity), return);
    **h = true;
}

fn on_click(
    e: On<PointerClick>,
    mut commands: Commands,
    rows: Query<&IndividualRow>,
    world: Res<World>,
) {
    if e.button != PointerButton::Primary {
        return;
    }
    let_ok!(row = rows.get(e.entity), return);
    let_some!(individual = world.individual(row.0), return);
    commands.trigger(GoToPoint(individual.position.into()));
}

fn on_out(
    e: On<PointerOut>,
    rows: Query<&IndividualRow>,
    individuals: Res<EntityMapping<IndividualIndex>>,
    mut hovered: Query<&mut Hovered>,
) {
    let_ok!(row = rows.get(e.entity), return);
    let_some!(entity = individuals.get(&row.0), return);
    let_ok!(mut h = hovered.get_mut(*entity), return);
    **h = false;
}

fn status_label(
    g: &oc_network::GameConfig,
    world: &World,
    i: IndividualIndex,
    individual: &Individual,
) -> String {
    match individual.status {
        Status::Dead => String::new(),
        Status::Operational => match individual.embarked {
            Some((vehicle, role)) => crew_label(&g.mod_, world, vehicle, role).to_string(),
            None => match mortar_assisting(g, world, i) {
                Some(true) => "Assisting".to_string(),
                Some(false) | None => individual.action_hud_label().to_string(),
            },
        },
        Status::Stunned(_) => individual.status.hud_label().to_string(),
    }
}

/// If `i` assists a squad mate serving its mortar (see [`Individual::mortar_assistant`]), true
/// when near enough to give it shells, false while joining it
fn mortar_assisting(g: &oc_network::GameConfig, world: &World, i: IndividualIndex) -> Option<bool> {
    let (_, squad) = world.individual_squad(i)?;
    let max = MORTAR_ASSISTANT_DISTANCE.pixels(&g.w);
    let mates = || {
        squad
            .members
            .iter()
            .filter_map(|m| world.individual(*m).map(|mate| (*m, mate)))
    };

    mates()
        .filter(|(m, gunner)| *m != i && gunner.can_act() && gunner.serves_mortar())
        .find_map(|(gunner_i, gunner)| {
            let (assistant, distance) = gunner.mortar_assistant(&g.mod_, gunner_i, mates())?;
            (assistant == i).then_some(distance <= max)
        })
}

/// What does an embarked individual according to its crew `role` and its `vehicle` state
fn crew_label(
    mod_: &Mod,
    world: &World,
    vehicle: oc_vehicle::VehicleIndex,
    role: CrewRole,
) -> &'static str {
    let_some!(vehicle_ = world.vehicle(vehicle), return "");
    // Without operational loader, gunner loads the gun himself
    let gunner_loads = !world.vehicle_crew(vehicle).iter().any(|i| {
        world.individual(*i).is_some_and(|i| {
            i.embarked.is_some_and(|(_, r)| r == CrewRole::Loader) && i.status.is_target()
        })
    });
    vehicle_.crew_hud_label(mod_.vehicle(vehicle_.type_), role, gunner_loads)
}

/// Primary weapon rounds or, when embarked, ammunition of the vehicle weapons operated by its
/// crew role: shells (gunner) and gun rounds
fn rounds_label(mod_: &Mod, world: &World, individual: &Individual) -> String {
    let Some((vehicle, role)) = individual.embarked else {
        return format!("{} rnds.", primary_rounds(mod_, individual));
    };
    let_some!(vehicle = world.vehicle(vehicle), return String::new());
    let gun = mod_
        .vehicle(vehicle.type_)
        .gun_of(role)
        .and_then(|(i, _)| vehicle.weapon(i))
        .map(|gun| format!("{} rnds.", gun.ammo.count()));

    match (role, gun) {
        (CrewRole::Gunner, Some(gun)) => format!("{} shells, {gun}", vehicle.shells_count()),
        (CrewRole::Gunner, None) => format!("{} shells", vehicle.shells_count()),
        (_, Some(gun)) => gun,
        (_, None) => format!("{} rnds.", primary_rounds(mod_, individual)),
    }
}

fn kia_visibility(status: Status) -> Visibility {
    if matches!(status, Status::Dead) {
        Visibility::Inherited
    } else {
        Visibility::Hidden
    }
}

pub fn status_color(status: Status) -> Color {
    match status {
        Status::Operational => STATUS_OPERATIONAL_BG,
        Status::Stunned(_) => STATUS_STUNNED_BG,
        Status::Dead => STATUS_DEAD_BG,
    }
}

fn primary_rounds(mod_: &Mod, individual: &Individual) -> u32 {
    let_some!(primary = &individual.weapons.primary, return 0);
    let weapon = mod_.weapon(primary.i);
    let compatibles = weapon.magazines();
    let carried: u32 = individual
        .magazines
        .iter()
        .filter_map(|carried| compatibles.iter().find(|m| m.index() == *carried))
        .map(|m| m.capacity() as u32)
        .sum();

    primary.filled_count as u32 + carried
}
