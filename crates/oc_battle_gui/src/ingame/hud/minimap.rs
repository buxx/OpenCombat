use crate::states::GuiFiles;
use crate::{
    ingame::{
        camera::GoToPoint,
        hud::{GAP, HUD_HEIGHT},
    },
    network,
    states::GameConfig,
};

use bevy::prelude::*;
use oc_individual::Status;
use oc_root::geo::WorldVec2;
use oc_utils::{every, let_some};
use std::time::{Duration, Instant};

pub const MINIMAP_SIZE: f32 = HUD_HEIGHT - 2. * GAP;
const MARKER_SIZE: f32 = 4.;
const MARKER_REFRESH: Duration = Duration::from_secs(3);
const VIEWPORT_COLOR: Color = Color::srgba(0.9, 0.9, 0.9, 0.7);
const SQUAD_MARKER_COLOR_OPPOSITE: Color = Color::srgb(1., 0.1, 0.1);
const SQUAD_MARKER_COLOR_OWNED: Color = Color::srgb(0.2, 0.4, 1.);

#[derive(Component, Default, Clone)]
pub struct Minimap;

#[derive(Component, Default, Clone)]
pub struct MinimapMarker;

#[derive(Component, Default, Clone)]
pub struct MinimapViewport;

/// Minimap size (in hud pixels) fitting the map ratio into the `MINIMAP_SIZE` square
fn map_size(g: &oc_network::GameConfig) -> Vec2 {
    let world = g.w.size_pixels();
    world * (MINIMAP_SIZE / world.max_element())
}

pub fn minimap() -> impl Scene {
    bsn! {
        Node {
            width: px(MINIMAP_SIZE),
            height: px(MINIMAP_SIZE),
            flex_shrink: 0.,
            justify_content: JustifyContent::Center,
            align_items: AlignItems::Center,
        }
        BackgroundColor(Color::BLACK)
        Children [
            Minimap
            Node {
                width: px(MINIMAP_SIZE),
                height: px(MINIMAP_SIZE),
                flex_shrink: 0.,
            }
            on(on_press)
            on(on_drag)
            Children [
                MinimapViewport
                Node {
                    position_type: PositionType::Absolute,
                    border: UiRect::all(px(1)),
                }
                BorderColor::all(VIEWPORT_COLOR)
                Pickable::IGNORE
            ]
        ]
    }
}

fn on_press(
    e: On<PointerPress>,
    mut commands: Commands,
    minimap: Single<(&ComputedNode, &UiGlobalTransform), With<Minimap>>,
    g: Res<GameConfig>,
) {
    if e.button == PointerButton::Primary {
        go_to(&mut commands, e.pointer.position, *minimap, &g);
    }
}

fn on_drag(
    e: On<PointerDrag>,
    mut commands: Commands,
    minimap: Single<(&ComputedNode, &UiGlobalTransform), With<Minimap>>,
    g: Res<GameConfig>,
) {
    if e.button == PointerButton::Primary {
        go_to(&mut commands, e.pointer.position, *minimap, &g);
    }
}

fn go_to(
    commands: &mut Commands,
    cursor: Vec2,
    (node, transform): (&ComputedNode, &UiGlobalTransform),
    g: &GameConfig,
) {
    let_some!(g = &g.0, return);
    let normalized = normalized(cursor, node, transform);
    let_some!(normalized = normalized, return);
    commands.trigger(GoToPoint(to_world(normalized, g)));
}

/// World point under `cursor` (window logical position) when it is over the minimap
pub fn world_point(
    cursor: Vec2,
    (node, transform): (&ComputedNode, &UiGlobalTransform),
    g: &oc_network::GameConfig,
) -> Option<WorldVec2> {
    let normalized = normalized(cursor, node, transform)?;
    let neg = Vec2::splat(-0.5);
    let pos = Vec2::splat(-0.5);
    let inside = normalized.cmpge(neg).all() && normalized.cmple(pos).all();
    inside.then(|| to_world(normalized, g))
}

fn normalized(cursor: Vec2, node: &ComputedNode, transform: &UiGlobalTransform) -> Option<Vec2> {
    let physical = cursor / node.inverse_scale_factor();
    node.normalize_point(*transform, physical)
}

fn to_world(normalized: Vec2, g: &oc_network::GameConfig) -> WorldVec2 {
    let relative = (normalized + 0.5).clamp(Vec2::ZERO, Vec2::ONE);
    WorldVec2::new(
        relative.x * g.w.world_width_pixels() as f32,
        relative.y * g.w.world_height_pixels() as f32,
    )
}

#[allow(clippy::type_complexity)]
pub fn load_image(
    mut commands: Commands,
    mut slot: Single<(Entity, &mut Node), (With<Minimap>, Without<ImageNode>)>,
    assets: Res<AssetServer>,
    files: Res<GuiFiles>,
    g: Res<GameConfig>,
) {
    let_some!(files = &files.0, return);
    let_some!(g = &g.0, return);
    let size = map_size(g);
    let (entity, node) = &mut *slot;
    node.width = px(size.x);
    node.height = px(size.y);
    // Hud minimap image is generated as a square: stretch it back to the map ratio
    commands.entity(*entity).try_insert(
        ImageNode::new(assets.load(files.asset(oc_root::files::File::HudMinimap)))
            .with_mode(NodeImageMode::Stretch),
    );
}

#[allow(clippy::too_many_arguments)]
pub fn update_squad_markers(
    mut commands: Commands,
    time: Res<Time>,
    mut timer: Local<Option<Timer>>,
    minimap: Single<Entity, With<Minimap>>,
    markers: Query<Entity, With<MinimapMarker>>,
    world: Res<crate::world::World>,
    g: Res<GameConfig>,
    network: Res<network::state::State>,
    config: Res<crate::config::Config>,
) {
    every!(timer, time, MARKER_REFRESH);
    let_some!(g = &g.0, return);
    let_some!(identity = &network.identity, return);
    let world_width = g.w.world_width_pixels() as f32;
    let world_height = g.w.world_height_pixels() as f32;
    let size = map_size(g);
    let mut points: Vec<(WorldVec2, Color)> = vec![];

    // TODO: bevy 0.20: use https://docs.rs/bevy/0.20.0/bevy/ecs/system/command/fn.despawn_all.html
    for marker in &markers {
        commands.entity(marker).despawn();
    }

    let all = config.see_all_enemies;
    points.extend(owned_squad_points(&world, identity.side));
    points.extend(opposite_squad_points(world, identity.side.opposite(), all));

    for (position, color) in points {
        let x = (position.x / world_width).clamp(0., 1.) * size.x;
        let y = (position.y / world_height).clamp(0., 1.) * size.y;
        commands
            .spawn_scene(marker(x, y, color))
            .insert(ChildOf(*minimap));
    }
}

fn marker(x: f32, y: f32, color: Color) -> impl Scene {
    bsn! {
        MinimapMarker
        Node {
            position_type: PositionType::Absolute,
            left: {px(x - MARKER_SIZE / 2.)},
            top: {px(y - MARKER_SIZE / 2.)},
            width: px(MARKER_SIZE),
            height: px(MARKER_SIZE),
        }
        BackgroundColor({color})
        Pickable::IGNORE
    }
}

fn opposite_squad_points(
    world: Res<'_, crate::world::World>,
    side: oc_root::side::Side,
    see_all: bool,
) -> Vec<(WorldVec2, Color)> {
    let mut points = vec![];
    let now = Instant::now();

    for (_, squad) in world.side_squads(side) {
        let visible = squad
            .members
            .iter()
            .any(|i| world.operational(*i) && (see_all || world.individual_visible(*i)));
        if visible {
            let_some!(leader = world.individual(squad.leader()), continue);
            points.push((leader.position.into(), SQUAD_MARKER_COLOR_OPPOSITE));
            continue;
        }

        // Squad not visible anymore: show its most recent member trace, fading with time
        let trace = squad
            .members
            .iter()
            .filter_map(|i| world.traces.get(*i))
            .max_by_key(|trace| trace.last);
        if let Some(trace) = trace {
            let alpha = trace.freshness(now);
            let color = SQUAD_MARKER_COLOR_OPPOSITE.with_alpha(alpha);
            points.push((trace.position, color));
        }
    }

    points
}

fn owned_squad_points(
    world: &Res<'_, crate::world::World>,
    side: oc_root::side::Side,
) -> Vec<(WorldVec2, Color)> {
    let mut points = vec![];

    for (_, squad) in world.side_squads(side) {
        let visible = squad.members.iter().any(|i| {
            world
                .individual(*i)
                .is_some_and(|individual| individual.status == Status::Operational)
        });
        if visible {
            let_some!(leader = world.individual(squad.leader()), continue);
            points.push((leader.position.into(), SQUAD_MARKER_COLOR_OWNED));
        }
    }

    points
}

pub fn update_viewport(
    mut viewport: Single<&mut Node, With<MinimapViewport>>,
    transform: Single<&Transform, With<Camera2d>>,
    window: Single<&Window>,
    g: Res<GameConfig>,
) {
    let_some!(g = &g.0, return);
    let world = g.w.size_pixels();
    let map = map_size(g);
    // Map area seen through the (maybe rotated) window: its bounding box
    let x_axis = transform.rotation * Vec3::X;
    let (cos, sin) = (x_axis.x.abs(), x_axis.y.abs());
    let window = window.size();
    let size = Vec2::new(
        window.x * cos + window.y * sin,
        window.x * sin + window.y * cos,
    );
    let center = Vec2::new(transform.translation.x, world.y - transform.translation.y);
    let top_left = (center - size / 2.) / world * map;
    let size = (size / world * map).min(map);
    let left = top_left.x.max(0.);
    let top = top_left.y.max(0.);
    let width = size.x.min(map.x - left);
    let height = size.y.min(map.y - top);

    viewport.left = px(left);
    viewport.top = px(top);
    viewport.width = px(width);
    viewport.height = px(height);
}
