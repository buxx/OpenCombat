use derive_more::{Deref, DerefMut};
use oc_root::{
    WorldConfig,
    geo::WorldVec2,
    physics::{Meters, MetersSeconds},
};
use oc_utils::d2::Direction;

use crate::IndividualIndex;

/// Maximum distance a grenade or smoke can be thrown. Further, individual moves to be near enough.
pub const THROW_MAX_DISTANCE: Meters = Meters(30.0);

/// Target of a mortar fire: an individual (its position is read before each shot) or a position
#[oc_derive::archivable]
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum MortarTarget {
    Individual(IndividualIndex),
    Position(WorldVec2),
}

#[oc_derive::archivable]
#[derive(Debug, Clone, PartialEq)]
pub enum Intent {
    Idle(Direction),
    MoveTo(WorldVec2, MovePath),
    MoveFastTo(WorldVec2, MovePath),
    SneakTo(WorldVec2, MovePath),
    Defend(Direction),
    Hide(Direction),
    Engage(IndividualIndex),
    Suppress(WorldVec2),
    Grenade(WorldVec2),
    Smoke(WorldVec2),
    Mortar(MortarTarget),
}

#[oc_derive::archivable]
#[derive(Debug, Clone, PartialEq)]
pub enum Behavior {
    Idle(Direction),
    Walk(Direction, Option<IndividualIndex>),
    Run(Direction, Option<IndividualIndex>),
    Crawl(Direction, Option<IndividualIndex>),
    Defend(Direction),
    Hide(Direction),
    Engage(IndividualIndex),
    Suppress(WorldVec2),
    Grenade(WorldVec2),
    Smoke(WorldVec2),
    Mortar(MortarTarget),
}

impl Intent {
    pub fn path(&self) -> Option<(WorldVec2, &MovePath)> {
        match self {
            Intent::Idle(_)
            | Intent::Defend(_)
            | Intent::Hide(_)
            | Intent::Engage(_)
            | Intent::Suppress(_)
            | Intent::Mortar(_)
            | Intent::Grenade(_)
            | Intent::Smoke(_) => None,
            Intent::MoveTo(target, path)
            | Intent::MoveFastTo(target, path)
            | Intent::SneakTo(target, path) => Some((*target, path)),
        }
    }

    pub fn path_mut(&mut self) -> Option<&mut MovePath> {
        match self {
            Intent::Idle(_)
            | Intent::Defend(_)
            | Intent::Hide(_)
            | Intent::Engage(_)
            | Intent::Suppress(_)
            | Intent::Mortar(_)
            | Intent::Grenade(_)
            | Intent::Smoke(_) => None,
            Intent::MoveTo(_, path) | Intent::MoveFastTo(_, path) | Intent::SneakTo(_, path) => {
                Some(path)
            }
        }
    }

    /// Remove `step` from path if it is its first point. Applying it twice (individual stepped
    /// twice from the same state, by its tick and after a physics stop) doesn't remove next step.
    pub fn move_step_accomplished(&mut self, step: WorldVec2) {
        if let Some(path) = self.path_mut()
            && path.first() == Some(&step)
        {
            path.remove(0);
        }
    }
}

impl Behavior {
    /// Individual fired on by this behavior (if any)
    pub fn target(&self) -> Option<IndividualIndex> {
        match self {
            Behavior::Walk(_, target) | Behavior::Run(_, target) | Behavior::Crawl(_, target) => {
                *target
            }
            Behavior::Engage(target) => Some(*target),
            Behavior::Idle(_)
            | Behavior::Defend(_)
            | Behavior::Hide(_)
            | Behavior::Suppress(_)
            | Behavior::Mortar(_)
            | Behavior::Grenade(_)
            | Behavior::Smoke(_) => None,
        }
    }

    pub fn nominal_speed(&self, w: &WorldConfig) -> MetersSeconds {
        match self {
            Behavior::Idle(_)
            | Behavior::Defend(_)
            | Behavior::Hide(_)
            | Behavior::Engage(_)
            | Behavior::Suppress(_)
            | Behavior::Mortar(_)
            | Behavior::Grenade(_)
            | Behavior::Smoke(_) => MetersSeconds(0.0),
            Behavior::Walk(..) => w.walk_nominal_speed(),
            Behavior::Run(..) => w.run_nominal_speed(),
            Behavior::Crawl(..) => w.crawl_nominal_speed(),
        }
    }

    /// Individual currently fired (or aimed, reloaded for), if any
    pub fn fire_target(&self) -> Option<IndividualIndex> {
        match self {
            Behavior::Engage(target) => Some(*target),
            Behavior::Walk(_, target) | Behavior::Run(_, target) | Behavior::Crawl(_, target) => {
                *target
            }
            Behavior::Idle(_)
            | Behavior::Defend(_)
            | Behavior::Hide(_)
            | Behavior::Suppress(_)
            | Behavior::Mortar(_)
            | Behavior::Grenade(_)
            | Behavior::Smoke(_) => None,
        }
    }

    /// Maximum distance to fire on a target chosen by the individual while moving (`None` when
    /// behavior is not a movement)
    pub fn move_fire_max_distance(&self, w: &WorldConfig) -> Option<Meters> {
        match self {
            Behavior::Walk(..) => Some(w.walk_fire_max_distance()),
            Behavior::Run(..) => Some(w.run_fire_max_distance()),
            Behavior::Crawl(..) => Some(w.crawl_fire_max_distance()),
            _ => None,
        }
    }

    /// Same movement behavior with given fire target (unchanged if not a movement)
    pub fn with_fire_target(self, target: Option<IndividualIndex>) -> Self {
        match self {
            Behavior::Walk(direction, _) => Behavior::Walk(direction, target),
            Behavior::Run(direction, _) => Behavior::Run(direction, target),
            Behavior::Crawl(direction, _) => Behavior::Crawl(direction, target),
            other => other,
        }
    }

    #[cfg(feature = "bevy")]
    pub fn color(&self, alpha: f32) -> bevy::color::Color {
        let (r, g, b) = match self {
            Behavior::Idle(_) => (0.5, 0.5, 0.5),
            Behavior::Walk(..) => (0.0, 0.0, 1.0),
            Behavior::Run(..) => (0.0, 0.0, 0.55),
            Behavior::Crawl(..) => (0.0, 1.0, 0.0),
            Behavior::Engage(_) => (1.0, 0.0, 0.0),
            Behavior::Suppress(_) => (0.55, 0.0, 0.0),
            Behavior::Defend(_) => (1.0, 0.65, 0.0),
            Behavior::Hide(_) => (1.0, 1.0, 0.0),
            Behavior::Grenade(_) => (1.0, 0.2, 0.0),
            Behavior::Smoke(_) => (1.0, 0.5, 0.0),
            Behavior::Mortar(_) => (0.8, 0.3, 0.0),
        };
        bevy::color::Color::srgba(r, g, b, alpha)
    }
}

#[oc_derive::archivable]
#[derive(Debug, Clone, Deref, DerefMut, PartialEq)]
pub struct MovePath(pub Vec<WorldVec2>);

#[cfg(feature = "polyanya")]
impl From<polyanya::Path> for MovePath {
    fn from(value: polyanya::Path) -> Self {
        let path = value.path.iter().map(|p| [p.x, p.y].into()).collect();
        Self(path)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn move_step_accomplished() {
        let step = WorldVec2::new(1., 1.);
        let target = WorldVec2::new(2., 2.);
        let path = MovePath(vec![step, target]);
        let mut intent = Intent::MoveTo(target, path);

        intent.move_step_accomplished(step);
        assert_eq!(intent.path().map(|(_, p)| p.0.clone()), Some(vec![target]));
        // Same step accomplished twice: next step is kept
        intent.move_step_accomplished(step);
        assert_eq!(intent.path().map(|(_, p)| p.0.clone()), Some(vec![target]));
        intent.move_step_accomplished(target);
        intent.move_step_accomplished(target); // Empty path: nothing happens
        assert_eq!(intent.path().map(|(_, p)| p.0.len()), Some(0));

        let mut idle = Intent::Idle(Direction::default());
        idle.move_step_accomplished(step);
        assert!(idle.path_mut().is_none());
    }
}
