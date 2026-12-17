use bevy::prelude::*;
use oc_individual::order::Order;
use oc_mod::illustration::Illustration;

#[cfg(feature = "debug")]
use crate::sprites::IntoIndividualSprite;
use crate::sprites::{IntoSprite, SpriteRect};

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum SquadOrderSprite {
    Idle,
    Move,
    MoveFast,
    Crawl,
    Engage,
    Suppress,
    Grenade,
    Smoke,
    /// Engage or suppress given to a squad firing with its mortar
    Mortar,
    Defend,
    Hide,
}

#[cfg(feature = "debug")]
pub enum IndividualOrderSprite {
    Idle,
    Move,
    MoveFast,
    Crawl,
    Engage,
    Suppress,
    Grenade,
    Smoke,
    Defend,
    Hide,
}

impl IntoSprite<SquadOrderSprite> for Order {
    fn sprite(&self) -> SquadOrderSprite {
        match self {
            Order::Idle => SquadOrderSprite::Idle,
            Order::MoveTo(_) => SquadOrderSprite::Move,
            Order::MoveFastTo(_) => SquadOrderSprite::MoveFast,
            Order::SneakTo(_) => SquadOrderSprite::Crawl,
            Order::Defend(_) => SquadOrderSprite::Defend,
            Order::Hide(_) => SquadOrderSprite::Hide,
            Order::Engage(_) => SquadOrderSprite::Engage,
            Order::Suppress(_) => SquadOrderSprite::Suppress,
            Order::Grenade(_) => SquadOrderSprite::Grenade,
            Order::Smoke(_) => SquadOrderSprite::Smoke,
        }
    }
}

/// Sprites grid of an UI file area
struct Grid {
    start: Vec2,
    cell: Vec2,
}

impl Grid {
    fn rect(&self, column: u8, row: u8) -> Rect {
        let start = self.start + self.cell * Vec2::new(column.into(), row.into());
        Rect::from_corners(start, start + self.cell)
    }
}

const POSITIONS: Grid = Grid {
    start: Vec2::new(0., 145.),
    cell: Vec2::new(11., 11.),
};
const DIRECTIONS: Grid = Grid {
    start: Vec2::new(0., 190.),
    cell: Vec2::new(50., 45.),
};
#[cfg(feature = "debug")]
const INDIVIDUAL_POSITIONS: Grid = Grid {
    start: Vec2::new(22., 145.),
    cell: Vec2::new(11., 11.),
};

impl SpriteRect for SquadOrderSprite {
    fn rect(&self) -> Rect {
        match self {
            SquadOrderSprite::Idle => Rect::EMPTY, // Should never happen
            SquadOrderSprite::Move => POSITIONS.rect(0, 0),
            SquadOrderSprite::MoveFast => POSITIONS.rect(0, 1),
            SquadOrderSprite::Crawl => POSITIONS.rect(0, 2),
            SquadOrderSprite::Engage => POSITIONS.rect(0, 3),
            SquadOrderSprite::Grenade => POSITIONS.rect(1, 0),
            SquadOrderSprite::Smoke => POSITIONS.rect(1, 1),
            SquadOrderSprite::Mortar => POSITIONS.rect(1, 2),
            SquadOrderSprite::Suppress => POSITIONS.rect(1, 3),
            SquadOrderSprite::Hide => DIRECTIONS.rect(0, 0),
            SquadOrderSprite::Defend => DIRECTIONS.rect(0, 1),
        }
    }
}

#[cfg(feature = "debug")]
impl IntoIndividualSprite<IndividualOrderSprite> for Order {
    fn individual_sprite(&self) -> IndividualOrderSprite {
        match self {
            Order::Idle => IndividualOrderSprite::Idle,
            Order::MoveTo(_) => IndividualOrderSprite::Move,
            Order::MoveFastTo(_) => IndividualOrderSprite::MoveFast,
            Order::SneakTo(_) => IndividualOrderSprite::Crawl,
            Order::Defend(_) => IndividualOrderSprite::Defend,
            Order::Hide(_) => IndividualOrderSprite::Hide,
            Order::Engage(_) => IndividualOrderSprite::Engage,
            Order::Suppress(_) => IndividualOrderSprite::Suppress,
            Order::Grenade(_) => IndividualOrderSprite::Grenade,
            Order::Smoke(_) => IndividualOrderSprite::Smoke,
        }
    }
}

#[cfg(feature = "debug")]
impl SpriteRect for IndividualOrderSprite {
    fn rect(&self) -> Rect {
        match self {
            IndividualOrderSprite::Move => INDIVIDUAL_POSITIONS.rect(0, 0),
            IndividualOrderSprite::MoveFast => INDIVIDUAL_POSITIONS.rect(0, 1),
            IndividualOrderSprite::Crawl => INDIVIDUAL_POSITIONS.rect(0, 2),
            IndividualOrderSprite::Engage | IndividualOrderSprite::Suppress => {
                INDIVIDUAL_POSITIONS.rect(0, 3)
            }
            IndividualOrderSprite::Grenade => INDIVIDUAL_POSITIONS.rect(1, 0),
            IndividualOrderSprite::Smoke => INDIVIDUAL_POSITIONS.rect(1, 1),
            // Should never happen
            IndividualOrderSprite::Idle
            | IndividualOrderSprite::Defend
            | IndividualOrderSprite::Hide => Rect::EMPTY,
        }
    }
}

impl SpriteRect for Illustration {
    fn rect(&self) -> Rect {
        let (x, y) = (self.x as f32, self.y as f32);
        Rect::new(x, y, x + self.width as f32, y + self.height as f32)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn squad_order_rects() {
        assert_eq!(
            SquadOrderSprite::Engage.rect(),
            Rect::new(0., 178., 11., 189.)
        );
        assert_eq!(
            SquadOrderSprite::Mortar.rect(),
            Rect::new(11., 167., 22., 178.)
        );
        assert_eq!(
            SquadOrderSprite::Defend.rect(),
            Rect::new(0., 235., 50., 280.)
        );
    }
}
