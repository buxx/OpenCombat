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

/// Fire spread (degrees) made of given factors
pub fn spread(factors: &[(FactorKind, f32)]) -> f32 {
    factors.iter().map(|(_, degrees)| degrees).sum()
}
