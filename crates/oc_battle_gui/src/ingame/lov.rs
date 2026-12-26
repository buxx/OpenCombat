use bevy::color::Mix;
use bevy::prelude::*;

use derive_more::Deref;
use oc_geo::tile::TileXy;
use oc_mod::DEFAULT_HUMAN_DEFAULT_STAND_UP_FIRE_METERS;
use oc_root::WcfgFrom;
use oc_root::geo::{ScreenVec2, WorldVec2, WorldVec3};
use oc_root::opacity::CumulatedOpacity;
use oc_root::{Wcfg, WorldConfig, physics::Meters};
use oc_utils::{d2::Xy, let_ok, let_some};
use strum_macros::{Display, EnumIter};

use crate::cursor_to;
use crate::ingame::input::left_click::LeftClick;

use crate::states::GameConfig;

use crate::{ingame::InGameState, ingame::draw, world::World};

#[derive(Debug, Event, Deref)]
pub struct SpawnBeginningLov(pub SpawnLovProfile);

#[derive(Debug, Event, Deref)]
pub struct SpawnLov(pub Lov);

#[derive(Debug, Event, Deref)]
pub struct SetBeginningLovs(pub Vec<SpawnLovProfile>);

#[derive(Debug, Event)]
pub struct UpdateLovFor(pub Entity, pub WorldVec2);

#[derive(Debug, Event)]
pub struct DespawnLov;

#[derive(Debug, Clone)]
pub struct SpawnLovConfig {
    pub click: LovClickMode,
    pub start_plus_z: Meters,
    pub stop_plus_z: Meters,
}

impl Default for SpawnLovConfig {
    fn default() -> Self {
        Self {
            click: LovClickMode::DraggedClick,
            start_plus_z: DEFAULT_HUMAN_DEFAULT_STAND_UP_FIRE_METERS,
            stop_plus_z: Meters(0.),
        }
    }
}

#[derive(Debug, Clone)]
pub struct SpawnLovProfile {
    pub start: WorldVec2,
    pub start_plus_z: Meters,
    pub stop_plus_z: Meters,
    /// Maximum distance before "dark" (used for weapons like anti tank)
    pub max: Option<Meters>,
    /// When true (and `max` is set), color fades to black until `max`
    pub fade: bool,
    pub palette: LovPalette,
}

/// Colors of a lov according to opacity
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum LovPalette {
    /// Green (clear) to red (opaque)
    #[default]
    Standard,
    /// Indirect fire (mortar): orange while opacity is under 1.0, then red (less accurate)
    Mortar,
}

/// Color of a lov section with cumulated `opacity`
pub fn lov_color(palette: LovPalette, opacity: f32) -> Color {
    match palette {
        LovPalette::Standard => Color::srgb(0.0 + opacity, 1.0 - opacity, 0.0),
        LovPalette::Mortar => match opacity < 1.0 {
            true => Color::srgb(1.0, 0.5, 0.0),
            false => Color::srgb(1.0, 0.0, 0.0),
        },
    }
}

/// Lov section: start, stop, start color and stop color (gradient)
pub type LovSection = (WorldVec2, WorldVec2, Color, Color);

#[derive(Debug, Clone, Component)]
pub struct Lov {
    pub start: WorldVec3,
    pub stop: WorldVec3,
    pub stop_plus_z: Meters,
    pub sections: Vec<LovSection>,
    /// Maximum distance before "dark" (used for weapons like anti tank)
    pub max: Option<Meters>,
    /// When true (and `max` is set), color fades to black until `max`
    pub fade: bool,
    pub palette: LovPalette,
    /// Cumulated opacity at the end of the path (`None` until path is computed)
    pub opacity: Option<CumulatedOpacity>,
}

#[cfg(feature = "debug")]
#[derive(Debug, Clone, Copy, Default, Display, EnumIter, PartialEq, Eq)]
pub enum SpawnProjectileClickMode {
    TwoClicks,
    #[default]
    DraggedClick,
}

#[derive(Debug, Clone, Copy, Default, Display, EnumIter, PartialEq, Eq)]
pub enum LovClickMode {
    TwoClicks,
    #[default]
    DraggedClick,
    // SelectedSquads,
}

#[derive(Default, Reflect, GizmoConfigGroup)]
struct LovGizmos;

pub struct LovPlugin;

impl Plugin for LovPlugin {
    fn build(&self, app: &mut App) {
        app.init_gizmo_group::<LovGizmos>()
            .add_systems(Startup, setup)
            .add_observer(on_spawn_beginning_lov)
            .add_observer(on_spawn_lov)
            .add_observer(on_set_beginning_lovs)
            .add_observer(on_update_lov_for)
            .add_observer(on_despawn_lov)
            .add_systems(
                Update,
                (update_lov, draw_lovs).run_if(in_state(InGameState::Battle)),
            );
    }
}

fn setup(mut config: ResMut<GizmoConfigStore>) {
    let (gizmos, _) = config.config_mut::<LovGizmos>();
    gizmos.line.width = 5.0;
}

fn on_spawn_beginning_lov(
    spawn: On<SpawnBeginningLov>,
    w: Res<Wcfg>,
    mut commands: Commands,
    world: Res<World>,
) {
    tracing::trace!(name = "lov-spawn-beginning", spawn=?spawn);
    let_some!(w = &w.0, return);
    let_some!(tile = world.tile_at(w, spawn.start), return);
    let z = tile.physic_z_pixels(w) + spawn.start_plus_z.0 * w.geo_pixels_per_meters();
    let start = spawn.start.extend(z);

    tracing::trace!(name = "lov-spawn-beginning", start=?start);
    commands.spawn(Lov {
        start,
        stop: start,
        stop_plus_z: spawn.stop_plus_z,
        sections: vec![],
        max: spawn.max,
        fade: spawn.fade,
        palette: spawn.palette,
        opacity: None,
    });
}

fn on_set_beginning_lovs(
    set: On<SetBeginningLovs>,
    w: Res<Wcfg>,
    mut commands: Commands,
    world: Res<World>,
    mut lovs: Query<(Entity, &mut Lov)>,
) {
    tracing::trace!(name = "lov-set-beginning", count = set.len());
    let_some!(w = &w.0, return);
    let mut existing = lovs.iter_mut();

    for profile in set.iter() {
        let_some!(tile = world.tile_at(w, profile.start), continue);
        let z = tile.physic_z_pixels(w) + profile.start_plus_z.0 * w.geo_pixels_per_meters();
        let start = profile.start.extend(z);

        match existing.next() {
            Some((_, mut lov)) => {
                lov.start = start;
                lov.stop_plus_z = profile.stop_plus_z;
                lov.max = profile.max;
                lov.fade = profile.fade;
                lov.palette = profile.palette;
            }
            None => {
                commands.spawn(Lov {
                    start,
                    stop: start,
                    stop_plus_z: profile.stop_plus_z,
                    sections: vec![],
                    max: profile.max,
                    fade: profile.fade,
                    palette: profile.palette,
                    opacity: None,
                });
            }
        }
    }

    for (entity, _) in existing {
        commands.entity(entity).despawn();
    }
}

fn on_spawn_lov(spawn: On<SpawnLov>, mut commands: Commands) {
    tracing::trace!(name = "lov-spawn", lov=?spawn.0);
    commands.spawn(spawn.0.clone());
}

fn update_lov(
    g: Res<GameConfig>,
    mut commands: Commands,
    lovs: Query<Entity, With<Lov>>,
    camera: Single<(&Camera, &GlobalTransform)>,
    window: Single<&Window>,
    mode: Res<LeftClick>,
) {
    let_some!(g = &g.0, return);
    if !mode.0.display_lov() {
        return;
    }
    let_some!(cursor = window.cursor_position(), return);
    let position = cursor_to!(cursor, camera, &g.w, WorldVec2);

    for lov in lovs {
        tracing::trace!(name="update-lov-trigger-for", lov=?lov, position=?position);
        commands.trigger(UpdateLovFor(lov, position));
    }
}

fn draw_lovs(g: Res<GameConfig>, lovs: Query<&Lov>, mut gizmos: Gizmos) {
    let_some!(g = &g.0, return);

    for lov in lovs {
        for (start, end, start_color, end_color) in &lov.sections {
            let start = ScreenVec2::from_(*start, &g.w);
            let end = ScreenVec2::from_(*end, &g.w);
            gizmos.line_gradient(
                start.extend(draw::Z_LOV).into(),
                end.extend(draw::Z_LOV).into(),
                *start_color,
                *end_color,
            );
        }
    }
}

fn on_update_lov_for(
    update: On<UpdateLovFor>,
    g: Res<GameConfig>,
    mut lovs: Query<&mut Lov>,
    world: Res<World>,
) {
    tracing::trace!(name = "on-update-lov-for-try");
    let_some!(g = &g.0, return);
    let (lov, position) = (update.0, update.1);
    let_ok!(mut lov = lovs.get_mut(lov), return);

    let start = lov.start;
    let stop_tile = world.tile_at(&g.w, position);
    let_some!(stop_tile = stop_tile, return);
    tracing::trace!(name = "on-update-lov-for");

    let stop = position.extend(stop_tile.physic_z_pixels(&g.w) + lov.stop_plus_z.pixels(&g.w));
    let at =
        |xy, z, out: &mut Vec<oc_lov::Step>| path_objects_at(&g.w, &g.mod_, &world, xy, z, out);
    let modifier = oc_lov::Modifier::Point;
    // Like server visibilities, ignore firsts tiles (like the wall the individual stands against)
    let path = oc_lov::PathBuilder::sight(&g.w, at).build(start, stop, modifier);

    let max_distance = lov.max.map(|m| m.pixels(&g.w));
    let origin = Vec2::from(WorldVec2::from(start));
    let sections = path
        .sections
        .iter()
        .flat_map(|section| {
            let color = lov_color(lov.palette, section.opacity.0);
            let (start, stop) = (section.start.into(), section.stop.into());
            tracing::trace!(name = "on-update-lov-for-section", start=?start, stop=?stop, color=?color);
            clip_section(start, stop, color, origin, max_distance, lov.fade)
        })
        .collect();

    lov.start = start;
    lov.stop = stop;
    lov.sections = sections;
    lov.opacity = path.sections.last().map(|section| section.opacity);
}

/// Part of the section further than max distance from origin is black. When `fade`, color
/// progressively darken to black until max distance.
fn clip_section(
    start: WorldVec2,
    stop: WorldVec2,
    color: Color,
    origin: Vec2,
    max_distance: Option<f32>,
    fade: bool,
) -> Vec<LovSection> {
    let Some(max) = max_distance else {
        return vec![(start, stop, color, color)];
    };

    let shade = |distance: f32| match fade && max > 0. {
        true => color.mix(&Color::BLACK, (distance / max).clamp(0., 1.)),
        false => color,
    };
    let (a, b) = (Vec2::from(start), Vec2::from(stop));
    let (from, to) = (a.distance(origin), b.distance(origin));

    if to <= max {
        vec![(start, stop, shade(from), shade(to))]
    } else if from >= max {
        vec![(start, stop, Color::BLACK, Color::BLACK)]
    } else {
        let cut = a.lerp(b, (max - from) / (to - from));
        let cut = WorldVec2::new(cut.x, cut.y);
        vec![
            (start, cut, shade(from), shade(max)),
            (cut, stop, Color::BLACK, Color::BLACK),
        ]
    }
}

pub fn path_objects_at(
    w: &WorldConfig,
    mod_: &oc_mod::Mod,
    world: &World,
    at: Xy,
    z: f32,
    out: &mut Vec<oc_lov::Step>,
) {
    if let Some(t) = world.tile(w, TileXy(at)) {
        // Interior is opaque until its last floor (where occupants are)
        let tile_z = t.physic_z_pixels(w);
        let smoke = world.smoke_at(TileXy(at), w);
        oc_lov::tile_steps(w, mod_.nature(t.nature), tile_z, z, smoke, out);
    }
}

fn on_despawn_lov(_: On<DespawnLov>, mut commands: Commands, lovs: Query<(Entity, &Lov)>) {
    tracing::trace!(name = "lov-despawn");
    for (entity, _lov) in lovs {
        commands.entity(entity).despawn();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn clip_(start: f32, stop: f32, max: Option<f32>, fade: bool) -> Vec<(f32, f32, Color, Color)> {
        let (start, stop) = (WorldVec2::new(start, 0.), WorldVec2::new(stop, 0.));
        clip_section(start, stop, Color::WHITE, Vec2::ZERO, max, fade)
            .into_iter()
            .map(|(a, b, from, to)| (a.x, b.x, from, to))
            .collect()
    }

    fn clip(start: f32, stop: f32, max: Option<f32>) -> Vec<(f32, f32, Color)> {
        clip_(start, stop, max, false)
            .into_iter()
            .map(|(a, b, from, to)| {
                assert_eq!(from, to);
                (a, b, from)
            })
            .collect()
    }

    #[test]
    fn clip_without_max_keeps_section() {
        assert_eq!(clip(10., 50., None), vec![(10., 50., Color::WHITE)]);
    }

    #[test]
    fn clip_section_inside_max_keeps_color() {
        assert_eq!(clip(10., 50., Some(50.)), vec![(10., 50., Color::WHITE)]);
    }

    #[test]
    fn clip_section_beyond_max_is_black() {
        assert_eq!(clip(60., 80., Some(50.)), vec![(60., 80., Color::BLACK)]);
    }

    #[test]
    fn clip_section_across_max_is_split() {
        assert_eq!(
            clip(10., 90., Some(50.)),
            vec![(10., 50., Color::WHITE), (50., 90., Color::BLACK)]
        );
    }

    #[test]
    fn clip_fade_darken_until_max() {
        let half = Color::WHITE.mix(&Color::BLACK, 0.5);
        assert_eq!(
            clip_(0., 50., Some(100.), true),
            vec![(0., 50., Color::WHITE, half)]
        );
        assert_eq!(
            clip_(50., 150., Some(100.), true),
            vec![
                (50., 100., half, Color::BLACK),
                (100., 150., Color::BLACK, Color::BLACK)
            ]
        );
    }

    #[test]
    fn lov_color_mortar_orange_below_one() {
        assert_eq!(
            lov_color(LovPalette::Mortar, 0.6),
            Color::srgb(1.0, 0.5, 0.0)
        );
    }

    #[test]
    fn lov_color_mortar_red_from_one() {
        assert_eq!(
            lov_color(LovPalette::Mortar, 1.0),
            Color::srgb(1.0, 0.0, 0.0)
        );
        assert_eq!(
            lov_color(LovPalette::Mortar, 1.4),
            Color::srgb(1.0, 0.0, 0.0)
        );
    }

    #[test]
    fn lov_color_standard_unchanged() {
        assert_eq!(
            lov_color(LovPalette::Standard, 0.3),
            Color::srgb(0.3, 0.7, 0.0)
        );
    }
}
