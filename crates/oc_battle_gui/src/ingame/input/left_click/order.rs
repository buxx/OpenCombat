use bevy::picking::hover::HoverMap;
use bevy::picking::pointer::PointerId;
use bevy::prelude::*;
use oc_geo::tile::TileXy;
use oc_geo::tile::WorldTileIndex;
use oc_individual::BodyGesture;
use oc_individual::order::Order;
use oc_individual::order::OrderType;
use oc_network::ToServer;
use oc_root::WcfgFrom;
use oc_root::WorldConfig;
use oc_root::geo::{ScreenVec2, WorldVec2};
use oc_root::y::V;
use oc_utils::d2::Direction;
use oc_utils::let_ok;
use oc_utils::let_some;
use oc_utils::return_if;
use oc_utils::true_;

use crate::cursor_to;
use crate::entity::individual::IndividualIndex;
use crate::ingame::behavior::DespawnPendingSquadOrders;
use crate::ingame::behavior::DirectionSquadOrder;
use crate::ingame::behavior::PositionSquadOrder;
use crate::ingame::behavior::SpawnSquadOrder;
use crate::ingame::input::left_click::LeftClick;
use crate::ingame::input::left_click::LeftClickMode;
use crate::ingame::input::left_click::SetLeftClick;
use crate::ingame::input::left_click::formation;
use crate::ingame::lov::DespawnLov;
use crate::ingame::lov::LovPalette;
use crate::ingame::lov::SetBeginningLovs;
use crate::ingame::lov::SpawnLovProfile;
use crate::ingame::mortar;
use crate::ingame::path::ComputeDisplayPaths;
use crate::ingame::path::SpawnPathProfile;
use crate::ingame::path::SpawnPathProfileKey;
use crate::ingame::vehicle::VehicleIndex;
use crate::network::output::ToServerEvent;
use crate::sprites::{SpriteRect, order::SquadOrderSprite};
use crate::states::GameConfig;
use crate::utils::drag::Phantom;
use crate::utils::hover::Hovered;

/// World pixels around a trace (lost opposite individual) where cursor is considered as over it
pub const TRACE_PICK_RADIUS: f32 = 10.;

/// Marker which indicate order is pending (player prepare to give it)
#[derive(Debug, Clone, Component)]
pub struct PendingOrder;

#[allow(clippy::too_many_arguments)]
pub fn system(
    mut commands: Commands,
    g: Res<GameConfig>,
    window: Single<&Window>,
    camera: Single<(&Camera, &GlobalTransform)>,
    buttons: Res<ButtonInput<MouseButton>>,
    mode: Res<LeftClick>,
    keys: Res<ButtonInput<KeyCode>>,
    world: Res<crate::world::World>,
    mut ingame: ResMut<crate::ingame::state::State>,
    drag: Query<&Phantom>,
    position_markers: Query<&PositionSquadOrder>,
    mut direction_markers: Query<(&DirectionSquadOrder, &mut Transform), With<PendingOrder>>,
    network: Res<crate::network::state::State>,
    vehicles: Query<&VehicleIndex>,
    hover_map: Res<HoverMap>,
) {
    let_some!(g = &g.0, return);
    let w = &g.w;
    let_some!(cursor = window.cursor_position(), return);
    let point = cursor_to!(cursor, camera, w, WorldVec2);

    let LeftClickMode::Order(order) = &mode.0 else {
        return;
    };
    tracing::trace!(name="ingame-input-left-click-order", order=?order);

    return_if!(maybe_cancel(&mut commands, &buttons, &keys, &mut ingame));
    // When cursor is over an opposite vehicle, lov are computed from anti-tank weapon owners
    let on_vehicle = network.identity.as_ref().is_some_and(|identity| {
        vehicle_hovered(&world, identity.side.opposite(), &vehicles, &hover_map)
    });
    // TODO: maybe too CPU consumer (compute it not at each frames ?)
    show(
        w,
        &g.mod_,
        on_vehicle,
        point,
        order,
        &mut commands,
        &mode,
        &ingame,
        &world,
        &drag,
        &position_markers,
        &mut direction_markers,
    );
}

#[allow(clippy::too_many_arguments)]
fn show(
    w: &WorldConfig,
    mod_: &oc_mod::Mod,
    on_vehicle: bool,
    point: WorldVec2,
    order: &OrderType,
    commands: &mut Commands,
    mode: &LeftClick,
    ingame: &crate::ingame::state::State,
    world: &crate::world::World,
    drag: &Query<&Phantom>,
    position_markers: &Query<&PositionSquadOrder>,
    direction_markers: &mut Query<(&DirectionSquadOrder, &mut Transform), With<PendingOrder>>,
) {
    tracing::trace!(name="ingame-input-left_click-show-order", mode=?mode.0, point=?point);

    match order {
        OrderType::Idle | OrderType::Defend | OrderType::Hide => {
            rotate_direction_markers(point, world, direction_markers);
        }
        OrderType::MoveTo | OrderType::MoveFastTo | OrderType::SneakTo => {
            let spawns = path_profiles(w, point, mode, ingame, world, drag, position_markers);
            commands.trigger(ComputeDisplayPaths(spawns));
        }
        OrderType::Engage | OrderType::Suppress => {
            let kind = LovKind::Fire { on_vehicle };
            let spawns = lov_profiles(mod_, kind, ingame, world, drag, position_markers);
            commands.trigger(SetBeginningLovs(spawns));
        }
        OrderType::Grenade | OrderType::Smoke => {
            let kind = LovKind::Throw;
            let spawns = lov_profiles(mod_, kind, ingame, world, drag, position_markers);
            commands.trigger(SetBeginningLovs(spawns));
        }
    }
}

fn rotate_direction_markers(
    point: WorldVec2,
    world: &crate::world::World,
    direction_markers: &mut Query<(&DirectionSquadOrder, &mut Transform), With<PendingOrder>>,
) {
    for (order, mut transform) in direction_markers.iter_mut() {
        let_some!(squad = world.squad(order.squad()), continue);
        let reference = squad.position;
        let direction = Direction::from_points2d(reference.into(), point.into());
        *transform = transform.with_rotation(direction.bquat(V::Gui));
    }
}

/// What lov are displayed for
#[derive(Debug, Clone, Copy)]
enum LovKind {
    /// Grenade, smoke: from squad leader, until the throw distance
    Throw,
    /// Engage, suppress. When `on_vehicle` (cursor is over an opposite vehicle), lov start from
    /// squad members owning an anti-tank weapon and fade to black until its range. If there is
    /// none, or not on vehicle, lov start from squad leader: until the mortar range with
    /// [`LovPalette::Mortar`] for squads with a mortar, else without limit.
    Fire { on_vehicle: bool },
}

/// Lov profiles of selected (or dragged) squads
fn lov_profiles(
    mod_: &oc_mod::Mod,
    kind: LovKind,
    state: &crate::ingame::state::State,
    world: &crate::world::World,
    drag: &Query<&Phantom>,
    markers: &Query<&PositionSquadOrder>,
) -> Vec<SpawnLovProfile> {
    let mut profiles = vec![];

    // Spawns points from selected squads (not when dragging a marker, which has its own)
    for squad in state.selected_squads().iter().filter(|_| drag.is_empty()) {
        tracing::trace!(name = "ingame-input-left-click-lov-selected-squads-squad", squad=?squad);
        let_some!(squad = world.squad(*squad), continue);
        profiles.extend(squad_lov_profiles(mod_, kind, world, squad));
    }

    for dragged in drag {
        let_ok!(marker = markers.get(dragged.0), continue);
        let PositionSquadOrder(squad, _) = marker;
        let_some!(squad = world.squad(*squad), continue);
        profiles.extend(squad_lov_profiles(mod_, kind, world, squad));
    }

    profiles
}

fn squad_lov_profiles(
    mod_: &oc_mod::Mod,
    kind: LovKind,
    world: &crate::world::World,
    squad: &oc_individual::squad::Squad,
) -> Vec<SpawnLovProfile> {
    let profile = |individual: &oc_individual::Individual, max, fade, palette| SpawnLovProfile {
        start: individual.position.into(),
        start_plus_z: individual.gesture.body.weapon_z(),
        stop_plus_z: BodyGesture::Prone(Direction::NORTH).target_z(),
        max,
        fade,
        palette,
    };

    if let LovKind::Fire { on_vehicle: true } = kind {
        let profiles: Vec<_> = squad
            .members
            .iter()
            .filter_map(|i| world.individual(*i))
            .filter(|individual| individual.can_lov())
            .filter_map(|individual| {
                let weapon = individual.weapons.anti_tank.as_ref()?;
                let range = mod_.weapon(weapon.i).range();
                Some(profile(
                    individual,
                    range,
                    range.is_some(),
                    LovPalette::Standard,
                ))
            })
            .collect();
        if !profiles.is_empty() {
            return profiles;
        }
    }

    let_some!(leader = world.individual(squad.leader()), return vec![]);

    let (max, palette) = match kind {
        LovKind::Throw => (
            Some(oc_individual::behavior::THROW_MAX_DISTANCE),
            LovPalette::Standard,
        ),
        // Squad with a mortar: lov from its leader (observer) until the mortar range
        LovKind::Fire { .. } => match mortar::squad_mortar(mod_, world, squad) {
            Some(mortar) => (mortar.range(), LovPalette::Mortar),
            None => (None, LovPalette::Standard),
        },
    };

    vec![profile(leader, max, false, palette)]
}

fn path_profiles(
    w: &WorldConfig,
    point: WorldVec2,
    mode: &LeftClick,
    ingame: &crate::ingame::state::State,
    world: &crate::world::World,
    drag: &Query<&Phantom>,
    markers: &Query<&PositionSquadOrder>,
) -> Vec<SpawnPathProfile> {
    let mut spawns = vec![];
    // Spawns points from selected squads
    if drag.is_empty() {
        let size = w.size_pixels();
        spawns.extend(selected_offsets(ingame, world).into_iter().filter_map(|(i, offset)| {
            tracing::trace!(name="ingame-input-left_click-show-order-squad", mode=?mode.0, point=?point, squad=?i);
            // Moves of several squads keep their relative positions
            let pending: Vec<WorldVec2> = ingame.pending_orders().iter().filter_map(|o| o.position()).collect();
            let points = [pending, vec![point]]
                .concat()
                .into_iter()
                .map(|point| formation::shift_point(point, offset, size))
                .collect();

            let squad = world.squad(i)?;
            let leader = world.individual(squad.leader())?;
            paths_from(w, i, points, leader.position.into())
        }).flatten().collect::<Vec<_>>());
    }

    // Spawns points from dragged order markers
    spawns.extend(
        drag.iter()
            .filter_map(|dragged| {
                let mut profiles = vec![];

                let marker = markers.get(dragged.0).ok()?;
                let PositionSquadOrder(squad, index) = marker;
                let i = *squad;
                let squad = world.squad(*squad)?;
                let orders = &squad.orders;
                if orders.is_empty() {
                    return None;
                }

                // Dragged marker is the first marker of squad markers
                if index.0 as usize == orders.len() - 1 {
                    let leader = world.individual(squad.leader())?;
                    let paths = paths_from(w, i, vec![point], leader.position.into());
                    profiles.extend(paths.unwrap_or_default())
                // If not, there is a marker before it
                } else {
                    let index = index.0 + 1;
                    let mut orders = orders.iter().rev();
                    if let Some(order) = orders.nth(index as usize)
                        && let Some(position) = order.position()
                    {
                        let paths = paths_from(w, i, vec![point], position);
                        profiles.extend(paths.unwrap_or_default())
                    }
                }

                // There is another marker after it
                if index.0 != 0 {
                    let index = index.0 - 1;
                    let mut orders = orders.iter().rev();
                    if let Some(order) = orders.nth(index as usize)
                        && let Some(position) = order.position()
                    {
                        let paths = paths_from(w, i, vec![point], position);
                        profiles.extend(paths.unwrap_or_default())
                    }
                }

                Some(profiles)
            })
            .flatten()
            .collect::<Vec<_>>(),
    );

    spawns
}

fn paths_from(
    w: &WorldConfig,
    i: oc_individual::squad::SquadIndex,
    points: Vec<WorldVec2>,
    start: WorldVec2,
) -> Option<Vec<SpawnPathProfile>> {
    let mut start = start;
    Some(
        points
            .into_iter()
            .map(|point| {
                let end: WorldVec2 = point;
                let start_tile = TileXy::from_([start.x, start.y], w);
                let start_tile = WorldTileIndex::from_(start_tile, w);
                let key = SpawnPathProfileKey::Squad {
                    i,
                    start: start_tile,
                    end,
                };
                let profile = SpawnPathProfile { key, start, end };
                start = end;
                profile
            })
            .collect::<Vec<_>>(),
    )
}

fn maybe_cancel(
    commands: &mut Commands,
    _buttons: &ButtonInput<MouseButton>,
    keys: &ButtonInput<KeyCode>,
    ingame: &mut crate::ingame::state::State,
) -> bool {
    if keys.just_pressed(KeyCode::Escape) {
        tracing::trace!(name = "ingame-input-left-click-order-cancel");
        cancel(commands, ingame);
        return true;
    }
    false
}

fn cancel(commands: &mut Commands, ingame: &mut crate::ingame::state::State) {
    commands.trigger(ComputeDisplayPaths(vec![]));
    commands.trigger(SetLeftClick(LeftClickMode::Select));
    commands.trigger(DespawnLov);
    ingame.clear_pending_orders();
}

#[allow(clippy::too_many_arguments)]
pub fn on_click(
    mut click: On<PointerClick>,
    g: Res<GameConfig>,
    mut commands: Commands,
    _buttons: Res<ButtonInput<MouseButton>>,
    keys: Res<ButtonInput<KeyCode>>,
    mut ingame: ResMut<crate::ingame::state::State>,
    camera: Single<(&Camera, &GlobalTransform)>,
    left_click: Res<LeftClick>,
    world: Res<crate::world::World>,
    individuals: Query<&IndividualIndex>,
    vehicles: Query<&VehicleIndex>,
    parents: Query<&ChildOf>,
    network: Res<crate::network::state::State>,
    input: Res<crate::ingame::input::State>,
    entities: Query<Entity>,
) {
    let_some!(g = &g.0, return);
    let_some!(identity = &network.identity, return);

    // Prevent drop order while moving cursor to place it
    if !entities.contains(click.event_target()) {
        tracing::trace!(name = "ingame-input-left-click-order-ignore-despawned-target");
        click.propagate(false);
        return;
    }

    // Release after a map drag (right, or ctrl + left) is not an order click: keep pending orders
    if input.dragged(click.button) {
        tracing::trace!(name = "ingame-input-left-click-order-ignore-drag-release");
        click.propagate(false);
        return;
    }

    let point = click.pointer.position;
    let point = cursor_to!(point, camera, &g.w, WorldVec2);
    let target = engage_target(
        click.event_target(),
        point,
        &world,
        identity.side.opposite(),
        &individuals,
        &vehicles,
        &parents,
    );

    match click.button {
        PointerButton::Primary => {
            let adding = keys.any_pressed([KeyCode::ShiftLeft, KeyCode::ShiftRight]);
            let LeftClickMode::Order(order_type) = left_click.0 else {
                return;
            };
            let mut order_type = order_type;
            if target.is_none() && matches!(order_type, OrderType::Engage) {
                tracing::trace!("Switch order 'engage' to 'suppress'");
                // Transform engage order into suppress if cursor is not over an opposite individual
                order_type = OrderType::Suppress;
            }
            tracing::trace!(name = "ingame-input-left-click-order-action", order_type=?order_type);

            // Its a final order give
            if !adding {
                give_orders(
                    &g.w,
                    &mut commands,
                    &ingame,
                    &world,
                    point,
                    Some(order_type),
                    target,
                );
                cancel(&mut commands, &mut ingame);
            // User want stack order
            } else {
                if let Some(order) = match order_type {
                    OrderType::MoveTo => Some(Order::MoveTo(point)),
                    OrderType::MoveFastTo => Some(Order::MoveFastTo(point)),
                    OrderType::SneakTo => Some(Order::SneakTo(point)),
                    // These orders can't be stacked
                    OrderType::Idle
                    | OrderType::Defend
                    | OrderType::Hide
                    | OrderType::Engage
                    | OrderType::Suppress
                    | OrderType::Grenade
                    | OrderType::Smoke => None,
                } {
                    ingame.push_pending_orders(order);
                }
            }
        }
        PointerButton::Secondary => {
            give_orders(&g.w, &mut commands, &ingame, &world, point, None, None);
            cancel(&mut commands, &mut ingame);
        }
        PointerButton::Middle => {
            ingame.pop_pending_order();
        }
    };

    click.propagate(false);
}

/// Shift release while stacking orders: send stacked orders as if the last click was done
/// without shift.
pub fn on_shift_release(
    mut commands: Commands,
    g: Res<GameConfig>,
    keys: Res<ButtonInput<KeyCode>>,
    mut ingame: ResMut<crate::ingame::state::State>,
    world: Res<crate::world::World>,
) {
    let released = keys.any_just_released([KeyCode::ShiftLeft, KeyCode::ShiftRight]);
    let still = keys.any_pressed([KeyCode::ShiftLeft, KeyCode::ShiftRight]);
    if !released || still || ingame.pending_orders().is_empty() {
        return;
    }

    tracing::trace!(name = "ingame-input-left-click-order-shift-release");
    let_some!(
        last = ingame.pending_orders().last().and_then(|o| o.position()),
        return
    );
    let_some!(g = &g.0, return);
    give_orders(&g.w, &mut commands, &ingame, &world, last, None, None);
    cancel(&mut commands, &mut ingame);
}

/// Individual to engage when cursor is over `entity`: an opposite (`side`) engageable individual,
/// or a crew member of an opposite vehicle (its chassis act as its crew squad). Else, the trace
/// of a lost opposite individual near `point`. Clicked `entity` can be a child sprite (like a
/// vehicle turret): its root entity is considered.
pub fn engage_target(
    entity: Entity,
    point: WorldVec2,
    world: &crate::world::World,
    side: oc_root::side::Side,
    individuals: &Query<&IndividualIndex>,
    vehicles: &Query<&VehicleIndex>,
    parents: &Query<&ChildOf>,
) -> Option<oc_individual::IndividualIndex> {
    let entity = parents.root_ancestor(entity);
    let hovered = match individuals.get(entity) {
        Ok(individual) => Some(individual.0).filter(|&i| world.engageable(i, side)),
        Err(_) => vehicles
            .get(entity)
            .ok()
            .and_then(|vehicle| world.vehicle_engageable(vehicle.0, side)),
    };
    hovered.or_else(|| world.trace_nearest(point, TRACE_PICK_RADIUS, side))
}

/// Selected squads (existing in `world`) with their offset from the center of selected squads
fn selected_offsets(
    ingame: &crate::ingame::state::State,
    world: &crate::world::World,
) -> Vec<(oc_individual::squad::SquadIndex, WorldVec2)> {
    let squads: Vec<_> = ingame
        .selected_squads()
        .iter()
        .filter_map(|i| world.squad(*i).map(|squad| (*i, squad.position)))
        .collect();
    let positions: Vec<_> = squads.iter().map(|(_, position)| *position).collect();
    let offsets = formation::offsets(&positions);
    squads.into_iter().map(|(i, _)| i).zip(offsets).collect()
}

/// Give orders to selected squads: moves keep squads relative positions (see [`formation`]),
/// fires target the same point
fn give_orders(
    w: &WorldConfig,
    commands: &mut Commands,
    ingame: &crate::ingame::state::State,
    world: &crate::world::World,
    point: WorldVec2,
    order_type: Option<OrderType>,
    individual: Option<oc_individual::IndividualIndex>,
) {
    let size = w.size_pixels();
    for (squad, offset) in selected_offsets(ingame, world) {
        // Squad without leader able to lead can't receive orders
        let_some!(squad_ = world.squad(squad), continue);
        let_some!(leader = world.individual(squad_.leader()), continue);
        true_!(leader.can_leadership(), continue);

        let mut orders = ingame.pending_orders().to_vec();
        if let Some(order_type) = &order_type {
            let order = match order_type {
                OrderType::Idle => Order::Idle,
                OrderType::MoveTo => Order::MoveTo(point),
                OrderType::MoveFastTo => Order::MoveFastTo(point),
                OrderType::SneakTo => Order::SneakTo(point),
                OrderType::Suppress => Order::Suppress(point),
                OrderType::Grenade => Order::Grenade(point),
                OrderType::Smoke => Order::Smoke(point),
                OrderType::Defend => {
                    let direction = Direction::from_points2d(squad_.position.into(), point.into());
                    Order::Defend(direction)
                }
                OrderType::Hide => {
                    let direction = Direction::from_points2d(squad_.position.into(), point.into());
                    Order::Hide(direction)
                }
                OrderType::Engage => match individual {
                    Some(individual) => Order::Engage(individual),
                    None => {
                        tracing::trace!(
                            "Skip giving order type 'engage' as individual not provided"
                        );
                        return;
                    }
                },
            };

            orders.push(order);
        }

        let orders = orders
            .into_iter()
            .map(|order| formation::shift(order, offset, size))
            .collect();
        let set_orders = oc_network::SquadMessage::SetOrders(orders);
        commands.trigger(ToServerEvent(ToServer::Squad(squad, set_orders)));
    }
}

/// React to left click mode change to defend/hide order and spawn position order marker on selected squads
pub fn on_set_left_click(
    event: On<SetLeftClick>,
    mut commands: Commands,
    state: Res<crate::ingame::state::State>,
) {
    // Previous preview markers (cancelled or previous order type) must not remain
    commands.trigger(DespawnPendingSquadOrders);

    if let Some(order) = event.0.order()
        && let Some(order) = match order {
            OrderType::Defend => Some(Order::Defend(Direction::NORTH)),
            OrderType::Hide => Some(Order::Hide(Direction::NORTH)),
            OrderType::Idle
            | OrderType::MoveTo
            | OrderType::MoveFastTo
            | OrderType::SneakTo
            | OrderType::Engage
            | OrderType::Suppress
            | OrderType::Grenade
            | OrderType::Smoke => None,
        }
    {
        for squad in state.selected_squads() {
            tracing::trace!(name="ingame-input-left-click-order-on-set-left-click-trigger", squad=?squad, order=?order);
            commands.trigger(SpawnSquadOrder::Direction(*squad, order.clone(), true));
        }
    }
}

/// Sprite following cursor when about to give an engage/suppress/grenade/smoke order
#[derive(Debug, Component)]
pub struct OrderCursor;

/// Draw under cursor the sprite of order which would be given (see [`cursor_order_sprite`])
#[allow(clippy::too_many_arguments)]
pub fn cursor_sprite(
    mut commands: Commands,
    g: Res<GameConfig>,
    asset_server: Res<AssetServer>,
    window: Single<&Window>,
    camera: Single<(&Camera, &GlobalTransform)>,
    mode: Res<LeftClick>,
    dragging: Res<crate::utils::drag::Cursor>,
    world: Res<crate::world::World>,
    ingame: Res<crate::ingame::state::State>,
    network: Res<crate::network::state::State>,
    individuals: Query<(&IndividualIndex, &Hovered)>,
    vehicles: Query<&VehicleIndex>,
    hover_map: Res<HoverMap>,
    mut cursors: Query<(Entity, &mut Sprite, &mut Transform), With<OrderCursor>>,
) {
    let order = match &mode.0 {
        // When dragging an existing marker, its phantom is the only sprite to show
        LeftClickMode::Order(order) if dragging.0.is_none() => Some(order),
        _ => None,
    };
    let Some(
        order @ (OrderType::Engage | OrderType::Suppress | OrderType::Grenade | OrderType::Smoke),
    ) = order
    else {
        for (entity, _, _) in &cursors {
            commands.entity(entity).despawn();
        }
        return;
    };
    let_some!(g = &g.0, return);
    let_some!(identity = &network.identity, return);
    let_some!(cursor = window.cursor_position(), return);
    let point = cursor_to!(cursor, camera, &g.w, WorldVec2);

    let opposite = identity.side.opposite();
    let vehicle = vehicle_hovered(&world, opposite, &vehicles, &hover_map);
    let individual = individual_hovered(&world, opposite, &individuals)
        || world
            .trace_nearest(point, TRACE_PICK_RADIUS, opposite)
            .is_some();
    let mortar = mortar::any_squad_mortar(&g.mod_, &world, ingame.selected_squads());
    let rect = cursor_order_sprite(order, vehicle, individual, mortar).rect();
    let translation: Vec3 = ScreenVec2::from_(point, &g.w)
        .extend(crate::ingame::draw::Z_SQUAD_ORDER_CURSOR)
        .into();

    match cursors.single_mut() {
        // When sprite already exist, update its rect (to adapt hover target or not)
        Ok((_, mut sprite, mut transform)) => {
            sprite.rect = Some(rect);
            transform.translation = translation;
        }
        // Else, create it
        Err(_) => {
            commands.spawn((
                OrderCursor,
                Sprite {
                    image: asset_server.load(crate::ingame::draw::UI_FILE),
                    rect: Some(rect),
                    ..default()
                },
                Transform::from_translation(translation),
                // Must not capture pointer: clicks go to what is under it
                Pickable::IGNORE,
            ));
        }
    }
}

/// Sprite of `order` which would be given with an opposite `vehicle` or `individual` under the
/// cursor: engage it, else suppress. Squads with a `mortar` fire with it, except on vehicles.
fn cursor_order_sprite(
    order: &OrderType,
    vehicle: bool,
    individual: bool,
    mortar: bool,
) -> SquadOrderSprite {
    match order {
        OrderType::Grenade => SquadOrderSprite::Grenade,
        OrderType::Smoke => SquadOrderSprite::Smoke,
        _ if vehicle => SquadOrderSprite::Engage,
        _ if mortar => SquadOrderSprite::Mortar,
        _ if individual => SquadOrderSprite::Engage,
        _ => SquadOrderSprite::Suppress,
    }
}

fn individual_hovered(
    world: &crate::world::World,
    side: oc_root::side::Side,
    individuals: &Query<(&IndividualIndex, &Hovered)>,
) -> bool {
    individuals
        .iter()
        .any(|(i, hovered)| **hovered && world.engageable(i.0, side))
}

fn vehicle_hovered(
    world: &crate::world::World,
    side: oc_root::side::Side,
    vehicles: &Query<&VehicleIndex>,
    hover_map: &HoverMap,
) -> bool {
    let_some!(hits = hover_map.get(&PointerId::Mouse), return false);
    hits.keys()
        .filter_map(|entity| vehicles.get(*entity).ok())
        .any(|vehicle| world.vehicle_engageable(vehicle.0, side).is_some())
}

/// Cursor sprite must not remain when leaving order mode
pub fn despawn_cursor_sprite(mut commands: Commands, cursors: Query<Entity, With<OrderCursor>>) {
    for entity in &cursors {
        commands.entity(entity).despawn();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cursor_sprite_of_mortar_squads() {
        let sprite = |vehicle, individual, mortar| {
            cursor_order_sprite(&OrderType::Engage, vehicle, individual, mortar)
        };

        assert_eq!(sprite(false, false, true), SquadOrderSprite::Mortar);
        assert_eq!(sprite(false, true, true), SquadOrderSprite::Mortar);
        // Mortars don't fire on vehicles
        assert_eq!(sprite(true, false, true), SquadOrderSprite::Engage);
        assert_eq!(sprite(false, true, false), SquadOrderSprite::Engage);
        assert_eq!(sprite(false, false, false), SquadOrderSprite::Suppress);
    }
}
