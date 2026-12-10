use derive_more::Constructor;
use oc_root::geo::WorldVec2;
use oc_root::side::Side;
use oc_utils::d2::Shape;
use oc_utils::polygon::Polygon;

use crate::spawn::SpawnZone;

#[oc_derive::archivable(serde)]
#[derive(Debug, Constructor, Clone, PartialEq)]
pub struct FlagName(pub String);

#[oc_derive::archivable(serde)]
#[derive(Debug, Clone, PartialEq)]
pub struct Flag {
    pub name: FlagName,
    pub start: WorldVec2,
    pub width: f32,
    pub height: f32,
    pub corners: [WorldVec2; 4],
}

impl Flag {
    pub fn new(name: FlagName, start: WorldVec2, width: f32, height: f32) -> Self {
        let (x, y) = (start.x, start.y);
        let corners = [
            WorldVec2::new(x, y),
            WorldVec2::new(x + width, y),
            WorldVec2::new(x + width, y + height),
            WorldVec2::new(x, y + height),
        ];

        Self {
            name,
            start,
            width,
            height,
            corners,
        }
    }

    pub fn center(&self) -> WorldVec2 {
        WorldVec2::new(
            self.start.x + self.width / 2.,
            self.start.y + self.height / 2.,
        )
    }

    pub fn shape(&self) -> Shape {
        Shape {
            top_left: self.corners[0].into(),
            top_right: self.corners[1].into(),
            bottom_right: self.corners[2].into(),
            bottom_left: self.corners[3].into(),
        }
    }
}

impl Polygon for Flag {
    fn points(&self) -> &[WorldVec2] {
        &self.corners
    }
}

#[oc_derive::archivable(serde)]
#[derive(Debug, Clone, PartialEq)]
pub enum Ownership {
    Nobody,
    A,
    B,
    Both,
}

impl Ownership {
    /// Ownership given which sides are present
    pub fn from_presence(a: bool, b: bool) -> Self {
        match (a, b) {
            (true, true) => Ownership::Both,
            (true, false) => Ownership::A,
            (false, true) => Ownership::B,
            (false, false) => Ownership::Nobody,
        }
    }

    /// The single side owning this flag (`None` if nobody or contested)
    pub fn owner(&self) -> Option<Side> {
        match self {
            Ownership::A => Some(Side::A),
            Ownership::B => Some(Side::B),
            Ownership::Nobody | Ownership::Both => None,
        }
    }

    /// True if `side` owns (or shares) this flag
    pub fn owned_by(&self, side: Side) -> bool {
        *self == Ownership::Both || self.owner() == Some(side)
    }
}

impl From<Side> for Ownership {
    fn from(side: Side) -> Self {
        match side {
            Side::A => Ownership::A,
            Side::B => Ownership::B,
        }
    }
}

#[oc_derive::archivable(serde)]
#[derive(Debug, Constructor, Clone, PartialEq, Default)]
pub struct Flags(Vec<(Flag, Ownership)>);

impl Flags {
    pub fn from_control(flags: Vec<Flag>, a_spawns: &[SpawnZone], b_spawns: &[SpawnZone]) -> Self {
        let mut ownerships = vec![];

        for flag in flags {
            let is_a_control = a_spawns.iter().any(|s| s.include_shape(&flag.shape()));
            let is_b_control = b_spawns.iter().any(|s| s.include_shape(&flag.shape()));

            ownerships.push((flag, Ownership::from_presence(is_a_control, is_b_control)));
        }

        Self(ownerships)
    }

    pub fn iter(&self) -> impl Iterator<Item = &(Flag, Ownership)> {
        self.0.iter()
    }

    pub fn iter_mut(&mut self) -> impl Iterator<Item = &mut (Flag, Ownership)> {
        self.0.iter_mut()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rstest::rstest;

    #[rstest]
    #[case(Ownership::A, Some(Side::A))]
    #[case(Ownership::B, Some(Side::B))]
    #[case(Ownership::Nobody, None)]
    #[case(Ownership::Both, None)]
    fn test_owner(#[case] ownership: Ownership, #[case] expected: Option<Side>) {
        assert_eq!(ownership.owner(), expected);
    }

    #[rstest]
    #[case(Ownership::A, Side::A, true)]
    #[case(Ownership::A, Side::B, false)]
    #[case(Ownership::B, Side::A, false)]
    #[case(Ownership::B, Side::B, true)]
    #[case(Ownership::Both, Side::A, true)]
    #[case(Ownership::Both, Side::B, true)]
    #[case(Ownership::Nobody, Side::A, false)]
    #[case(Ownership::Nobody, Side::B, false)]
    fn test_owned_by(#[case] ownership: Ownership, #[case] side: Side, #[case] expected: bool) {
        assert_eq!(ownership.owned_by(side), expected);
    }

    #[rstest]
    #[case(Side::A, Ownership::A)]
    #[case(Side::B, Ownership::B)]
    fn test_from_side(#[case] side: Side, #[case] expected: Ownership) {
        assert_eq!(Ownership::from(side), expected);
        assert_eq!(expected.owner(), Some(side));
    }

    #[rstest]
    #[case(true, true, Ownership::Both)]
    #[case(true, false, Ownership::A)]
    #[case(false, true, Ownership::B)]
    #[case(false, false, Ownership::Nobody)]
    fn test_from_presence(#[case] a: bool, #[case] b: bool, #[case] expected: Ownership) {
        assert_eq!(Ownership::from_presence(a, b), expected);
    }
}
