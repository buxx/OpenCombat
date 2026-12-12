// WARNING: AI generated
//! Debug display of fire accuracy: for each selected individual (or vehicle gunner), show what a
//! fire to the cursor would be (engaging the hovered enemy, or suppressing the cursor point).
//! Only displayed while giving an engage or suppress order. Enabled/disabled with CTRL+I.
//!
//! Displayed (world): line of fire colored by cumulated opacity, inaccuracy cone, simulated
//! impacts (computed with the same deviation than the server, see
//! [`oc_projectile::fire::deviated_aim`]), the aim error zone caused by opacity (see
//! [`oc_projectile::fire::deviated_perceived_target`]) and the target zone. Displayed (panel stuck to
//! the window right side): each inaccuracy factor contribution, total spread, aim error, hit and
//! ground impact ratios.
//!
//! Simulated impacts take both into account: each simulated fire is aimed at a perceived target
//! (aim error caused by opacity, the same for a whole burst on server side), then deviated by the
//! fire spread. The spread cone itself doesn't depend on opacity.
//!
//! Inaccuracy factors mirror server ones (`individual/weapon.rs` `inaccuracy` and
//! `individual/embarked.rs` `shell_inaccuracy`). Known differences: target movement
//! anticipation is ignored, and opacity is computed with the client known world (tiles and
//! smoke only).
use bevy::prelude::*;
use bevy_egui::{EguiContexts, egui};
use oc_individual::{Individual, IndividualIndex};
use oc_mod::vehicle::CrewRole;
use oc_projectile::fire::{deviated_aim, deviated_perceived_target};
use oc_root::{
    WcfgFrom, WorldConfig,
    geo::{ScreenVec2, WorldVec2, WorldVec3},
    opacity::CumulatedOpacity,
    physics::Meters,
};
use oc_utils::let_some;
use oc_world::trace::TargetIndividual;

use crate::{
    cursor_to,
    ingame::{
        draw,
        input::left_click::{LeftClick, LeftClickMode},
    },
    states::GameConfig,
    world::World,
};

/// Simulated fires by shooter
const SAMPLES: u32 = 160;
/// Maximum shooters displayed (first selected ones)
const MAX_SHOOTERS: usize = 6;
/// Radius (pixels) around cursor to consider an enemy as hovered (aimed)
const HOVER_RADIUS: f32 = 10.;
/// Simulated fires not reaching the ground before this factor of the target distance are
/// considered as flying away
const MISS_MAX_DISTANCE_FACTOR: f32 = 3.0;
/// Distance (meters) around the target point under which a simulated fire is considered as a hit
const HIT_RADIUS: Meters = Meters(0.35);
/// Width (egui points) of the widest factors bar
const BAR_WIDTH: f32 = 260.;

const CONE_COLOR: Color = Color::srgba(1.0, 0.85, 0.2, 0.6);
const HIT_COLOR: Color = Color::srgb(0.2, 1.0, 0.2);
const MISS_COLOR: Color = Color::srgba(1.0, 1.0, 1.0, 0.8);
const GROUND_COLOR: Color = Color::srgb(1.0, 0.45, 0.0);
const TARGET_COLOR: Color = Color::srgb(1.0, 0.1, 0.1);
const AIM_ERROR_COLOR: Color = Color::srgb(0.25, 0.8, 1.0);

#[derive(Debug, Event)]
pub struct ToggleShowAccuracy;

#[derive(Debug, Resource, Deref, DerefMut)]
pub struct ShowAccuracy(pub bool);

impl Default for ShowAccuracy {
    fn default() -> Self {
        Self(true)
    }
}

#[derive(Debug, Resource, Default)]
pub struct Accuracies(pub Vec<Accuracy>);

#[derive(Default, Reflect, GizmoConfigGroup)]
pub struct AccuracyGizmos;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FactorKind {
    Base,
    Experience,
    Gesture,
    Weapon,
    Moving,
    Suppression,
}

impl FactorKind {
    const ALL: [FactorKind; 6] = [
        FactorKind::Base,
        FactorKind::Experience,
        FactorKind::Gesture,
        FactorKind::Weapon,
        FactorKind::Moving,
        FactorKind::Suppression,
    ];

    fn name(&self) -> &'static str {
        match self {
            FactorKind::Base => "Base",
            FactorKind::Experience => "Experience",
            FactorKind::Gesture => "Gesture",
            FactorKind::Weapon => "Weapon",
            FactorKind::Moving => "Vehicle moving",
            FactorKind::Suppression => "Suppression",
        }
    }

    fn color(&self) -> egui::Color32 {
        match self {
            FactorKind::Base => egui::Color32::from_rgb(150, 150, 150),
            FactorKind::Experience => egui::Color32::from_rgb(80, 140, 255),
            FactorKind::Gesture => egui::Color32::from_rgb(190, 110, 255),
            FactorKind::Weapon => egui::Color32::from_rgb(230, 190, 60),
            FactorKind::Moving => egui::Color32::from_rgb(255, 120, 200),
            FactorKind::Suppression => egui::Color32::from_rgb(240, 70, 60),
        }
    }
}

#[derive(Debug, Clone)]
pub struct Factor {
    pub kind: FactorKind,
    /// Precision about the value origin (ex: gesture name, suppress level)
    pub detail: String,
    /// Inaccuracy (degrees)
    pub degrees: f32,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Aim {
    /// Visible enemy individual
    Individual(IndividualIndex),
    /// Lost enemy individual (only its trace is known), aimed at the ground of its trace
    Trace(IndividualIndex),
    /// Suppress fire on the ground
    Ground,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Impact {
    /// Pass near target point
    Hit(WorldVec2),
    /// Fly away without touching target nor ground (displayed at target distance)
    Miss(WorldVec2),
    /// Hit the ground (before or behind the target)
    Ground(WorldVec2),
}

#[derive(Debug, Clone)]
pub struct Accuracy {
    pub shooter: IndividualIndex,
    /// What fires (weapon name, vehicle name)
    pub source: String,
    pub aim: Aim,
    pub from: WorldVec3,
    pub target: WorldVec3,
    pub distance: Meters,
    /// Line of fire sections with their cumulated opacity
    pub sections: Vec<(WorldVec2, WorldVec2, f32)>,
    pub opacity: CumulatedOpacity,
    /// Opaque distance of the line of fire (see [`oc_root::opacity::FireOpacity`])
    pub opaque: Meters,
    /// Aim error radius caused by opacity (see [`oc_root::opacity::FireOpacity::aim_error`])
    pub aim_error: Meters,
    pub factors: Vec<Factor>,
    /// Spread forced by debug config (see `WorldConfig::debug_inaccuracy_spread`)
    pub forced: Option<f32>,
    /// Total inaccuracy (degrees): maximum deviation from aim
    pub spread: f32,
    /// Width factor of spread and aim error (see `WorldConfig::inaccuracy_lateral_factor`)
    pub lateral_factor: f32,
    /// Simulated impacts, with fire spread and aim error
    pub impacts: Vec<Impact>,
}

impl Accuracy {
    pub fn computed_spread(&self) -> f32 {
        self.factors.iter().map(|f| f.degrees).sum()
    }

    pub fn hit_ratio(&self) -> Option<f32> {
        matches!(self.aim, Aim::Individual(_))
            .then(|| ratio(&self.impacts, |i| matches!(i, Impact::Hit(_))))
    }

    pub fn ground_ratio(&self) -> f32 {
        ratio(&self.impacts, |i| matches!(i, Impact::Ground(_)))
    }

    /// Maximum lateral deviation at target distance
    pub fn lateral(&self) -> Meters {
        Meters(self.distance.0 * self.spread.to_radians().tan() * self.lateral_factor)
    }

    /// Maximum lateral deviation angle (radians), spread angle widened by lateral factor
    pub fn lateral_angle(&self) -> f32 {
        (self.spread.to_radians().tan() * self.lateral_factor).atan()
    }
}

fn ratio(impacts: &[Impact], filter: impl Fn(&Impact) -> bool) -> f32 {
    match impacts.len() {
        0 => 0.,
        len => impacts.iter().filter(|i| filter(i)).count() as f32 / len as f32,
    }
}

pub fn setup(mut config: ResMut<GizmoConfigStore>) {
    let (gizmos, _) = config.config_mut::<AccuracyGizmos>();
    gizmos.line.width = 2.0;
}

pub fn on_toggle_show_accuracy(
    _: On<ToggleShowAccuracy>,
    mut show: ResMut<ShowAccuracy>,
    mut accuracies: ResMut<Accuracies>,
) {
    show.0 = !show.0;
    accuracies.0.clear();
}

#[allow(clippy::too_many_arguments)]
pub fn compute_accuracies(
    g: Res<GameConfig>,
    show: Res<ShowAccuracy>,
    world: Res<World>,
    ingame: Res<crate::ingame::state::State>,
    camera: Single<(&Camera, &GlobalTransform)>,
    window: Single<&Window>,
    mode: Res<LeftClick>,
    mut accuracies: ResMut<Accuracies>,
) {
    accuracies.0.clear();
    if !show.0 || !fire_order(&mode.0) {
        return;
    }
    let_some!(g = &g.0, return);
    let_some!(cursor = window.cursor_position(), return);
    let point = cursor_to!(cursor, camera, &g.w, WorldVec2);

    let mut shooters: Vec<IndividualIndex> = vec![];
    for i in ingame
        .selected_squads_individuals()
        .iter()
        .chain(ingame.selected_individuals())
    {
        if !shooters.contains(i) {
            shooters.push(*i);
        }
    }

    accuracies.0 = shooters
        .into_iter()
        .filter_map(|i| accuracy(&g.w, &g.mod_, &world, i, point))
        .take(MAX_SHOOTERS)
        .collect();
}

/// True when player is giving an order implying fire to the cursor (engage or suppress)
fn fire_order(mode: &LeftClickMode) -> bool {
    matches!(
        mode,
        LeftClickMode::Order(oc_individual::order::OrderType::Engage)
            | LeftClickMode::Order(oc_individual::order::OrderType::Suppress)
    )
}

/// What would be a fire of individual `i` to `point` (engage the enemy near `point`, or
/// suppress `point`). None if this individual can't fire (dead, not gunner, no weapon)
fn accuracy(
    w: &WorldConfig,
    mod_: &oc_mod::Mod,
    world: &World,
    i: IndividualIndex,
    point: WorldVec2,
) -> Option<Accuracy> {
    let individual = world.individual(i)?;
    if individual.status.is_dead() {
        return None;
    }
    let ground = |xy: WorldVec2| world.tile_at(w, xy).map_or(0., |t| t.z_pixels(w));
    let enemy = individual.side.opposite();

    let target_ = world
        .individual_nearest(point, HOVER_RADIUS, enemy)
        .and_then(|t| world.target(t, enemy));
    let (aim, target, target_embarked) = match target_ {
        Some(TargetIndividual::Visible(t)) => {
            let target = world.individual(t)?;
            let plus_z = target.gesture.body.target_z().pixels(w);
            let position = target.position;
            let position = WorldVec3::new(position.x, position.y, position.z + plus_z);
            (Aim::Individual(t), position, target.is_embarked())
        }
        Some(TargetIndividual::Trace(t, trace)) => {
            let embarked = world.individual(t).is_some_and(|t| t.is_embarked());
            (
                Aim::Trace(t),
                trace.position.extend(ground(trace.position)),
                embarked,
            )
        }
        None => (Aim::Ground, point.extend(ground(point)), false),
    };

    let (source, from, factors) = match individual.embarked {
        Some((vehicle, role)) => {
            let vehicle = world.vehicle(vehicle)?;
            let type_ = mod_.vehicle(vehicle.type_);
            let from = vehicle.position;
            let from = WorldVec3::new(from.x, from.y, from.z + type_.height.pixels(w));
            let moving = match vehicle.forces.is_empty() {
                true => 0.,
                false => w.vehicle_moving_inaccuracy(),
            };
            // Like the server: role gun (while it has rounds) except gunner against an armored
            // target, gunner cannon otherwise
            let gun = type_
                .gun_of(role)
                .filter(|(i, _)| vehicle.weapon(*i).is_some_and(|w| w.ammo.count() > 0))
                .filter(|_| !(role == CrewRole::Gunner && target_embarked));
            let (name, inaccuracy) = match (gun, role) {
                (Some((_, weapon)), _) => {
                    let weapon = mod_.weapon(weapon);
                    (weapon.name().to_string(), weapon.inaccuracy(w))
                }
                (None, CrewRole::Gunner) => {
                    let (_, cannon) = type_.cannon()?;
                    (format!("{} gun", type_.name), cannon.inaccuracy)
                }
                // Other crew members without gun don't fire
                (None, _) => return None,
            };
            let factors = vec![
                factor(FactorKind::Base, "", w.base_inaccuracy()),
                factor(FactorKind::Experience, "", individual.xp_inaccuracy(w)),
                factor(FactorKind::Weapon, &name, inaccuracy),
                factor(FactorKind::Moving, "", moving),
                // Vehicle protects its crew against suppression
            ];
            (name, from, factors)
        }
        None => {
            let weapon = match target_embarked {
                true => individual.weapons.anti_tank.as_ref(),
                false => individual.weapons.primary.as_ref(),
            }?;
            let weapon = mod_.weapon(weapon.i);
            let plus_z = individual.gesture.body.weapon_z().pixels(w);
            let from = individual.position;
            let from = WorldVec3::new(from.x, from.y, from.z + plus_z);
            let gesture = gesture_name(&individual.gesture.body);
            let factors = vec![
                factor(FactorKind::Base, "", w.base_inaccuracy()),
                factor(FactorKind::Experience, "", individual.xp_inaccuracy(w)),
                factor(
                    FactorKind::Gesture,
                    gesture,
                    individual.gesture.inaccuracy(w),
                ),
                factor(FactorKind::Weapon, weapon.name(), weapon.inaccuracy(w)),
                suppression(w, individual),
            ];
            (weapon.name().to_string(), from, factors)
        }
    };

    let distance = Meters::from_pixels(from.distance(target), w);
    let at = |xy, z, out: &mut Vec<oc_lov::Step>| {
        crate::ingame::lov::path_objects_at(w, mod_, world, xy, z, out)
    };
    let modifier = oc_lov::Modifier::Point;
    // Like server fire opacity, tiles nature ignored by projectile physics near `from` are ignored
    let path = oc_lov::PathBuilder::fire(w, at, target_embarked).build(from, target, modifier);
    let fire_opacity = path.fire_opacity(w);
    let (opacity, opaque) = (fire_opacity.opacity, fire_opacity.opaque);
    let sections = path
        .sections
        .iter()
        .map(|s| (s.start.into(), s.stop.into(), s.opacity.0))
        .collect();
    let aim_error = fire_opacity.aim_error(w);

    let forced = w.debug_inaccuracy_spread();
    let spread = forced.unwrap_or_else(|| factors.iter().map(|f| f.degrees).sum());
    let impacts = impacts(w, world, aim, from, target, spread, aim_error);

    Some(Accuracy {
        shooter: i,
        source,
        aim,
        from,
        target,
        distance,
        sections,
        opacity,
        opaque,
        aim_error,
        factors,
        forced,
        spread,
        lateral_factor: w.inaccuracy_lateral_factor(),
        impacts,
    })
}

fn factor(kind: FactorKind, detail: &str, degrees: f32) -> Factor {
    Factor {
        kind,
        detail: detail.to_string(),
        degrees,
    }
}

fn suppression(w: &WorldConfig, individual: &Individual) -> Factor {
    factor(
        FactorKind::Suppression,
        &format!("{:.0}%", individual.suppress.normalize() * 100.),
        individual.suppress_inaccuracy(w),
    )
}

fn gesture_name(body: &oc_individual::BodyGesture) -> &'static str {
    match body {
        oc_individual::BodyGesture::StandUp(_) => "stand up",
        oc_individual::BodyGesture::Walking(_) => "walking",
        oc_individual::BodyGesture::Running(_) => "running",
        oc_individual::BodyGesture::Crawling(_) => "crawling",
        oc_individual::BodyGesture::Prone(_) => "prone",
    }
}

/// Simulated fires from `from` to `target` with `spread` and `aim_error`, using a deterministic low
/// discrepancy sequence (stable display) with the server deviation functions. Each fire flies
/// (straight) until it reaches the ground, or [`MISS_MAX_DISTANCE_FACTOR`] times the target
/// distance.
fn impacts(
    w: &WorldConfig,
    world: &World,
    aim: Aim,
    from: WorldVec3,
    target: WorldVec3,
    spread: f32,
    aim_error: Meters,
) -> Vec<Impact> {
    // World space math (oc_projectile::fire works on glam Vec3)
    let from_ = Vec3::from(from);
    let target_ = Vec3::from(target);
    let horizontal = from_.truncate().distance(target_.truncate());
    if horizontal <= 0. {
        return vec![];
    }

    let ground = |p: Vec3| {
        world
            .tile_at(w, WorldVec2::new(p.x, p.y))
            .map_or(f32::MIN, |t| t.z_pixels(w))
    };
    let ground_z = |p: Vec3| {
        world
            .tile_at(w, WorldVec2::new(p.x, p.y))
            .map_or(0., |t| t.z_pixels(w))
    };
    let aim_error = aim_error.pixels(w);
    let step = w.geo_pixels_per_tile() as f32;
    let hit_radius = HIT_RADIUS.pixels(w);
    let max = horizontal * MISS_MAX_DISTANCE_FACTOR;
    let xy = |p: Vec3| WorldVec2::new(p.x, p.y);

    (1..=SAMPLES)
        .map(|k| {
            let uv = (halton(k, 7), halton(k, 11));
            let perceived = deviated_perceived_target(
                from_,
                target_,
                ground_z(target_),
                aim_error,
                w.inaccuracy_lateral_factor(),
                uv,
            );
            let uvw = (halton(k, 2), halton(k, 3), halton(k, 5));
            let aimed = deviated_aim(
                from_,
                perceived,
                ground_z(perceived),
                spread,
                w.inaccuracy_depth_factor(),
                w.inaccuracy_lateral_factor(),
                uvw,
            );
            let direction = (aimed - from_).normalize_or_zero();
            let horizontal_speed = direction.truncate().length();
            if horizontal_speed <= f32::EPSILON {
                return Impact::Ground(xy(from_));
            }
            let at = |travelled: f32| from_ + direction * (travelled / horizontal_speed);

            let mut travelled = step;
            let mut passed = false;
            while travelled < max {
                if !passed && travelled >= horizontal {
                    passed = true;
                    let point = at(horizontal);
                    if matches!(aim, Aim::Individual(_)) && point.distance(target_) <= hit_radius {
                        return Impact::Hit(xy(point));
                    }
                }
                let point = at(travelled);
                if point.z < ground(point) {
                    return Impact::Ground(xy(point));
                }
                travelled += step;
            }

            // Flies away: displayed at target distance
            Impact::Miss(xy(at(horizontal)))
        })
        .collect()
}

/// Halton low discrepancy sequence value (in `[0, 1)`) for `index` and `base`
fn halton(mut index: u32, base: u32) -> f32 {
    let (mut result, mut fraction) = (0., 1.);
    while index > 0 {
        fraction /= base as f32;
        result += fraction * (index % base) as f32;
        index /= base;
    }
    result
}

fn opacity_color(opacity: f32) -> Color {
    let opacity = opacity.clamp(0., 1.);
    Color::srgb(opacity, 1.0 - opacity, 0.0)
}

pub fn draw_accuracies(
    g: Res<GameConfig>,
    accuracies: Res<Accuracies>,
    mut gizmos: Gizmos<AccuracyGizmos>,
) {
    let_some!(g = &g.0, return);
    let w = &g.w;
    let screen = |p: WorldVec2| {
        let p = ScreenVec2::from_(p, w);
        Vec3::from(p.extend(draw::Z_LOV))
    };

    for accuracy in &accuracies.0 {
        // Line of fire, colored by cumulated opacity
        for (start, stop, opacity) in &accuracy.sections {
            let color = opacity_color(*opacity);
            gizmos.line(screen(*start), screen(*stop), color);
        }

        // Inaccuracy cone (horizontal projection) and its arc at target distance
        let from = Vec2::new(accuracy.from.x, accuracy.from.y);
        let target = Vec2::new(accuracy.target.x, accuracy.target.y);
        let length = from.distance(target);
        if length > 0. {
            let angle = (target - from).to_angle();
            let spread = accuracy.lateral_angle();
            let point = |angle: f32, length: f32| {
                let p = from + Vec2::from_angle(angle) * length;
                screen(WorldVec2::new(p.x, p.y))
            };
            let start = screen(WorldVec2::new(from.x, from.y));
            gizmos.line(start, point(angle - spread, length * 1.15), CONE_COLOR);
            gizmos.line(start, point(angle + spread, length * 1.15), CONE_COLOR);
            let arc =
                (0..=24).map(|k| point(angle - spread + 2. * spread * k as f32 / 24., length));
            gizmos.linestrip(arc, CONE_COLOR);
        }

        // Aim error zone (horizontal projection of the disc perpendicular to the line of fire)
        let aim_error = accuracy.aim_error.pixels(w) * accuracy.lateral_factor;
        if length > 0. && aim_error > 0. {
            let lateral = (target - from).normalize().perp() * aim_error;
            let (left, right) = (target - lateral, target + lateral);
            let (left, right) = (
                screen(WorldVec2::new(left.x, left.y)),
                screen(WorldVec2::new(right.x, right.y)),
            );
            gizmos.line(left, right, AIM_ERROR_COLOR);
            gizmos.circle_2d(left.truncate(), 2.0, AIM_ERROR_COLOR);
            gizmos.circle_2d(right.truncate(), 2.0, AIM_ERROR_COLOR);
        }

        // Simulated impacts
        for impact in &accuracy.impacts {
            let (position, color) = match impact {
                Impact::Hit(p) => (p, HIT_COLOR),
                Impact::Miss(p) => (p, MISS_COLOR),
                Impact::Ground(p) => (p, GROUND_COLOR),
            };
            gizmos.circle_2d(screen(*position).truncate(), 1.0, color);
        }

        // Target zone
        let target = screen(accuracy.target.to_vec2());
        let radius = HIT_RADIUS.pixels(w).max(2.);
        gizmos.circle_2d(target.truncate(), radius, TARGET_COLOR);
    }
}

/// Panel (stuck to the window right side) detailing accuracy factors of each shooter
pub fn show_accuracies_panel(
    mut contexts: EguiContexts,
    accuracies: Res<Accuracies>,
    world: Res<World>,
) -> Result {
    if accuracies.0.is_empty() {
        return Ok(());
    }
    let ctx = contexts.ctx_mut()?;

    // Same scale for all shooters bars, to compare them
    let max = accuracies
        .0
        .iter()
        .map(|a| a.computed_spread().max(a.spread))
        .fold(1.0_f32, f32::max);
    let scale = BAR_WIDTH / max;

    egui::Area::new(egui::Id::new("debug-fire-accuracy"))
        .anchor(egui::Align2::RIGHT_TOP, egui::vec2(-10., 10.))
        .order(egui::Order::Tooltip)
        .interactable(false)
        .show(ctx, |ui| {
            egui::Frame::popup(ui.style()).show(ui, |ui| {
                ui.set_max_width(BAR_WIDTH + 20.);
                ui.label(egui::RichText::new("Fire accuracy (debug)").strong());
                legend(ui);

                for accuracy in &accuracies.0 {
                    ui.separator();
                    shooter(ui, &world, accuracy, scale);
                }
            });
        });

    Ok(())
}

fn legend(ui: &mut egui::Ui) {
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing.x = 6.;
        for kind in FactorKind::ALL {
            ui.label(egui::RichText::new("■").color(kind.color()));
            ui.label(egui::RichText::new(kind.name()).small());
        }
    });
    ui.horizontal_wrapped(|ui| {
        let dot = |ui: &mut egui::Ui, color: Color, text: &str| {
            let color = color.to_srgba();
            let color = egui::Color32::from_rgb(
                (color.red * 255.) as u8,
                (color.green * 255.) as u8,
                (color.blue * 255.) as u8,
            );
            ui.label(egui::RichText::new("●").color(color));
            ui.label(egui::RichText::new(text).small());
        };
        dot(ui, HIT_COLOR, "hit");
        dot(ui, MISS_COLOR, "miss");
        dot(ui, GROUND_COLOR, "ground");
        dot(ui, CONE_COLOR, "spread cone");
        dot(ui, AIM_ERROR_COLOR, "aim error (opacity)");
    });
}

fn shooter(ui: &mut egui::Ui, world: &World, accuracy: &Accuracy, scale: f32) {
    let aim = match accuracy.aim {
        Aim::Individual(t) => format!("engage {}", t.0),
        Aim::Trace(t) => format!("engage trace {}", t.0),
        Aim::Ground => "suppress".to_string(),
    };
    let gunner = world
        .individual(accuracy.shooter)
        .is_some_and(|i| i.is_embarked());
    let who = match gunner {
        true => format!("#{} (gunner)", accuracy.shooter.0),
        false => format!("#{}", accuracy.shooter.0),
    };
    ui.label(
        egui::RichText::new(format!(
            "{who} · {} · {aim} · {:.0} m",
            accuracy.source, accuracy.distance.0
        ))
        .strong(),
    );

    // Stacked bar of factors contribution
    let total = accuracy.computed_spread();
    let height = 14.;
    let (rect, _) = ui.allocate_exact_size(egui::vec2(BAR_WIDTH, height), egui::Sense::hover());
    let painter = ui.painter();
    painter.rect_filled(rect, 2., egui::Color32::from_gray(40));
    let mut x = rect.left();
    for factor in &accuracy.factors {
        let width = factor.degrees.max(0.) * scale;
        if width <= 0. {
            continue;
        }
        let segment =
            egui::Rect::from_min_size(egui::pos2(x, rect.top()), egui::vec2(width, height));
        painter.rect_filled(segment, 0., factor.kind.color());
        x += width;
    }
    if let Some(forced) = accuracy.forced {
        let x = rect.left() + forced * scale;
        painter.line_segment(
            [
                egui::pos2(x, rect.top() - 2.),
                egui::pos2(x, rect.bottom() + 2.),
            ],
            egui::Stroke::new(2., egui::Color32::WHITE),
        );
    }

    // Factors values
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing.x = 4.;
        for factor in &accuracy.factors {
            let mut text = format!("{} {:.2}°", factor.kind.name(), factor.degrees);
            if !factor.detail.is_empty() {
                text = format!("{text} ({})", factor.detail);
            }
            let color = match factor.degrees > 0. {
                true => factor.kind.color(),
                false => egui::Color32::GRAY,
            };
            ui.label(egui::RichText::new(text).small().color(color));
        }
    });

    if let Some(forced) = accuracy.forced {
        ui.label(
            egui::RichText::new(format!(
                "Spread forced by debug config: {forced:.2}° (computed {total:.2}°)"
            ))
            .color(egui::Color32::LIGHT_RED),
        );
    }

    ui.label(format!(
        "Spread ±{:.2}° → ±{:.1} m wide (x{:.2}) · ground {:.0}%",
        accuracy.spread,
        accuracy.lateral().0,
        accuracy.lateral_factor,
        accuracy.ground_ratio() * 100.,
    ));
    let aim_error = format!(
        "Aim error ±{:.2} m wide, ±{:.2} m high (opaque {:.1} m · opacity {:.2})",
        accuracy.aim_error.0 * accuracy.lateral_factor,
        accuracy.aim_error.0,
        accuracy.opaque.0,
        accuracy.opacity.0,
    );
    let color = match accuracy.aim_error.0 > 0. {
        true => egui::Color32::from_rgb(64, 204, 255),
        false => egui::Color32::GRAY,
    };
    ui.label(egui::RichText::new(aim_error).color(color));
    if let Some(hit) = accuracy.hit_ratio() {
        ui.label(format!("Hit ≈{:.0}% (spread + aim error)", hit * 100.));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn halton_values() {
        assert_eq!(halton(1, 2), 0.5);
        assert_eq!(halton(2, 2), 0.25);
        assert_eq!(halton(3, 2), 0.75);
        assert!((halton(1, 3) - 1. / 3.).abs() < 1e-6);
        assert!((1..=SAMPLES).all(|k| (0. ..1.).contains(&halton(k, 3))));
    }
}
