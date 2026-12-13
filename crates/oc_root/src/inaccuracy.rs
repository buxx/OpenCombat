use derive_more::{Add, Mul};

/// Fire spread or contribution to a fire spread (degrees)
#[oc_derive::archivable(serde)]
#[derive(Debug, Clone, Copy, PartialEq, PartialOrd, Default, Add, Mul)]
pub struct Inaccuracy(pub f32);

impl Inaccuracy {
    pub const ZERO: Self = Self(0.);
}

impl std::iter::Sum for Inaccuracy {
    fn sum<I: Iterator<Item = Self>>(iter: I) -> Self {
        iter.fold(Self::default(), |a, b| a + b)
    }
}

/// Kind of contribution to a fire spread
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FactorKind {
    Base,
    Experience,
    Gesture,
    Weapon,
    Moving,
    Suppression,
}

/// Fire spread made of given factors
pub fn spread(factors: &[(FactorKind, Inaccuracy)]) -> Inaccuracy {
    factors.iter().map(|(_, inaccuracy)| *inaccuracy).sum()
}
