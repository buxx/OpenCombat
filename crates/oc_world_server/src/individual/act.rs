use glam::Vec2;
use oc_geo::tile::WorldTileIndex;
use oc_individual::{
    Individual, IndividualIndex,
    behavior::{Behavior, Intent, MovePath},
};
use oc_mod::nature::{IndividualMovement, MovementForce};
use oc_physics::Force;
use oc_root::WcfgFrom;
use oc_root::geo::{WorldVec2, WorldVec3};
use oc_utils::{d2::Direction, let_some};

use super::{Processor, situation::Situation};

/// Cosine of the maximum angle between movement direction and target direction to fire while
/// moving (90°: individual doesn't fire behind it).
const MOVE_FIRE_MIN_COS: f32 = 0.0; // 0.0 is 90° cos

impl Processor<'_> {
    // TODO: Ex. idle -> Behavior::TakingCover when under fire
    pub fn act(&self, individual: &Individual, situation: &Situation, intent: &Intent) -> Behavior {
        let behavior = match intent {
            Intent::Idle(direction) => Behavior::Idle(*direction),
            Intent::MoveTo(_, path) => {
                self.move_behavior(individual, path, "move", |d| Behavior::Walk(d, None))
            }
            Intent::MoveFastTo(_, path) => {
                self.move_behavior(individual, path, "move-fast", |d| Behavior::Run(d, None))
            }
            Intent::SneakTo(_, path) => {
                self.move_behavior(individual, path, "sneak", |d| Behavior::Crawl(d, None))
            }
            Intent::Defend(direction) => Behavior::Defend(*direction),
            Intent::Hide(direction) => Behavior::Hide(*direction),
            Intent::Engage(target) => Behavior::Engage(*target),
            Intent::Suppress(position) => Behavior::Suppress(*position),
            Intent::Grenade(position) => Behavior::Grenade(*position),
            Intent::Smoke(position) => Behavior::Smoke(*position),
            Intent::Mortar(target) => Behavior::Mortar(*target),
        };

        match self.world.phase.fight() {
            true => {
                let behavior = self.bahavior_modified_by_tile(individual, behavior);
                self.with_move_fire_target(individual, situation, behavior)
            }
            false => self.act_direction(individual, behavior),
        }
    }

    /// While moving, individual decides by itself to fire on a visible target: it keeps its
    /// current target if still eligible, else it takes the nearest eligible one.
    fn with_move_fire_target(
        &self,
        individual: &Individual,
        situation: &Situation,
        behavior: Behavior,
    ) -> Behavior {
        let_some!(
            max_distance = behavior.move_fire_max_distance(&self.world.w),
            return behavior
        );
        let direction = match &behavior {
            Behavior::Walk(direction, _)
            | Behavior::Run(direction, _)
            | Behavior::Crawl(direction, _) => *direction,
            _ => return behavior,
        };

        let eligible = |target: IndividualIndex| {
            if target == self.i {
                return false;
            }
            let Some(visible) = situation.visible(target) else {
                return false;
            };
            if visible.distance.0 > max_distance.0 {
                return false;
            }
            let target_ = self.world.individual(target);
            if !target_.status.is_target() || self.weapon(individual, target_).is_none() {
                return false;
            }
            let from: Vec2 = individual.position.to_vec2().into();
            let to: Vec2 = target_.position.to_vec2().into();
            let toward = (to - from).normalize_or_zero();
            Vec2::new(direction.x, direction.y).dot(toward) >= MOVE_FIRE_MIN_COS
        };

        let target = individual
            .behavior
            .fire_target()
            .filter(|t| eligible(*t))
            .or_else(|| {
                situation
                    .visibles
                    .iter()
                    .map(|v| v.individual)
                    .find(|t| eligible(*t))
            });
        tracing::trace!(name="individual-processor-act-move-fire-target", i=?self.i, target=?target);

        behavior.with_fire_target(target)
    }

    fn move_behavior(
        &self,
        individual: &Individual,
        path: &MovePath,
        trace_name: &'static str,
        movement: fn(Direction) -> Behavior,
    ) -> Behavior {
        match self.direction_to_next(individual, path, trace_name) {
            Some(direction) => movement(direction),
            None => Behavior::Idle(Direction::NORTH),
        }
    }

    fn act_direction(&self, individual: &Individual, behavior: Behavior) -> Behavior {
        let from = individual.position;
        match behavior {
            Behavior::Idle(direction)
            | Behavior::Walk(direction, _)
            | Behavior::Run(direction, _)
            | Behavior::Crawl(direction, _)
            | Behavior::Defend(direction)
            | Behavior::Hide(direction) => Behavior::Idle(direction),
            Behavior::Engage(target) => {
                let target = self.world.individual(target);
                Behavior::Idle(Direction::from_points2d(
                    from.to_vec2().into(),
                    target.position.to_vec2().into(),
                ))
            }
            Behavior::Suppress(position)
            | Behavior::Grenade(position)
            | Behavior::Smoke(position) => Behavior::Idle(Direction::from_points2d(
                from.to_vec2().into(),
                position.into(),
            )),
            Behavior::Mortar(target) => Behavior::Idle(Direction::from_points2d(
                from.to_vec2().into(),
                self.mortar_target_position(&target).into(),
            )),
        }
    }

    fn bahavior_modified_by_tile(&self, individual: &Individual, behavior: Behavior) -> Behavior {
        let (direction, target) = match &behavior {
            Behavior::Walk(direction, target)
            | Behavior::Run(direction, target)
            | Behavior::Crawl(direction, target) => (*direction, *target),
            // Other behavior than movement are keep as it
            _ => return behavior,
        };

        let force = self.tile_movement(individual).force;
        // Forced behavior only replaces behaviors "superior" (faster) or equal to it
        if !Self::tile_force_applies(force, &behavior) {
            return behavior;
        }

        match force {
            MovementForce::None => behavior,
            MovementForce::Sneak => Behavior::Crawl(direction, target),
            MovementForce::Walk => Behavior::Walk(direction, target),
            MovementForce::Run => Behavior::Run(direction, target),
        }
    }

    /// Tile movement force concerns the behavior only if it is "superior" (faster) or equal to it.
    fn tile_force_applies(force: MovementForce, behavior: &Behavior) -> bool {
        matches!(
            (force, behavior),
            (MovementForce::Sneak, _)
                | (MovementForce::Walk, Behavior::Walk(..) | Behavior::Run(..))
                | (MovementForce::Run, Behavior::Run(..))
        )
    }

    fn tile_movement(&self, individual: &Individual) -> IndividualMovement {
        let w = &self.world.w;
        let tile_i = WorldTileIndex::from_(WorldVec2::from(individual.position), w);
        match self.world.tile(tile_i) {
            Some(tile) => self.world.mod_.nature(tile.nature).movement.individual,
            None => IndividualMovement::default(),
        }
    }

    fn direction_to_next(
        &self,
        individual: &Individual,
        path: &MovePath,
        trace_name: &'static str,
    ) -> Option<Direction> {
        let Some(next) = path.iter().next() else {
            tracing::trace!(name = format!("individual-step-act-{trace_name}-no-next"), i=?self.i);
            return None;
        };

        let from = WorldVec2::from(individual.position);
        let direction = (*next - from).normalize_or_zero();
        Some(Direction::from(direction))
    }

    /// Compute forces for the current behavior.
    pub fn forces(
        &self,
        individual: &Individual,
        behavior: &Behavior,
        _intent: &Intent,
    ) -> Vec<Force> {
        match behavior {
            Behavior::Walk(direction, _)
            | Behavior::Run(direction, _)
            | Behavior::Crawl(direction, _) => {
                let nominal_speed = behavior.nominal_speed(&self.world.w);
                // TODO: here use injures, etc
                let fatigue_factor = individual.fatigue_speed_factor(&self.world.w);
                // Tile factor applies in the same condition than the tile behavior modification
                let tile_movement = self.tile_movement(individual);
                let move_disability_factor =
                    if Self::tile_force_applies(tile_movement.force, behavior) {
                        tile_movement.factor
                    } else {
                        1.0
                    };
                let direction = WorldVec3::new(direction.x, direction.y, 0.);
                vec![Force::Translation(
                    direction,
                    nominal_speed * move_disability_factor * fatigue_factor,
                )]
            }
            Behavior::Idle(_)
            | Behavior::Defend(_)
            | Behavior::Hide(_)
            | Behavior::Engage(_)
            | Behavior::Suppress(_)
            | Behavior::Grenade(_)
            | Behavior::Smoke(_)
            | Behavior::Mortar(_) => vec![],
        }
    }
}
