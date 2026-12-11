use std::ops::Deref;

use derive_more::{Add, Deref, Div, Mul, Sub};

use crate::WorldConfig;

#[oc_derive::archivable(serde)]
#[derive(Debug, PartialEq, PartialOrd, Clone, Copy, Default, Deref)]
pub struct Seconds(pub f32);

impl Seconds {
    pub fn duration(&self) -> std::time::Duration {
        std::time::Duration::from_secs_f32(self.0)
    }
}

impl std::ops::Div<f32> for Seconds {
    type Output = Seconds;

    fn div(self, rhs: f32) -> Self::Output {
        Self(self.0 / rhs)
    }
}

impl std::ops::Add<f32> for Seconds {
    type Output = Seconds;

    fn add(self, rhs: f32) -> Self::Output {
        Self(self.0 + rhs)
    }
}

impl std::ops::Mul<f32> for Seconds {
    type Output = Seconds;

    fn mul(self, rhs: f32) -> Self::Output {
        Self(self.0 * rhs)
    }
}

/// Weight (mass), in grams
#[oc_derive::archivable(serde)]
#[derive(Debug, PartialEq, Eq, PartialOrd, Ord, Clone, Copy, Default, Add, Sub)]
pub struct Grams(pub u32);

impl Grams {
    pub const ZERO: Grams = Grams(0);

    pub fn kilograms(&self) -> f32 {
        self.0 as f32 / 1000.
    }
}

impl std::ops::Mul<f32> for Grams {
    type Output = Grams;

    fn mul(self, rhs: f32) -> Self::Output {
        Self((self.0 as f32 * rhs).round().max(0.) as u32)
    }
}

impl std::iter::Sum for Grams {
    fn sum<I: Iterator<Item = Self>>(iter: I) -> Self {
        Self(iter.map(|g| g.0).sum())
    }
}

#[oc_derive::archivable(serde)]
#[derive(Debug, PartialEq, PartialOrd, Clone, Copy, Default, Add, Sub)]
pub struct Meters(pub f32);

impl Meters {
    pub const ZERO: Meters = Meters(0.);

    pub fn total_cmp(&self, other: &Self) -> std::cmp::Ordering {
        self.0.total_cmp(&other.0)
    }

    pub fn max(self, other: Self) -> Self {
        Self(self.0.max(other.0))
    }

    pub fn min(self, other: Self) -> Self {
        Self(self.0.min(other.0))
    }

    pub const fn pixels(&self, w: &WorldConfig) -> f32 {
        self.0 * w.geo_pixels_per_meters
    }

    pub const fn from_pixels(pixels: f32, w: &WorldConfig) -> Self {
        Self(pixels / w.geo_pixels_per_meters)
    }
}

impl std::ops::Mul<f32> for Meters {
    type Output = Meters;

    fn mul(self, rhs: f32) -> Self::Output {
        Self(self.0 * rhs)
    }
}

impl std::ops::Div<f32> for Meters {
    type Output = Meters;

    fn div(self, rhs: f32) -> Self::Output {
        Self(self.0 / rhs)
    }
}

/// Ratio between two distances
impl std::ops::Div for Meters {
    type Output = f32;

    fn div(self, rhs: Self) -> Self::Output {
        self.0 / rhs.0
    }
}

impl std::ops::Mul<Meters> for f32 {
    type Output = Meters;

    fn mul(self, rhs: Meters) -> Self::Output {
        Meters(self * rhs.0)
    }
}

impl std::ops::Neg for Meters {
    type Output = Meters;

    fn neg(self) -> Self::Output {
        Self(-self.0)
    }
}

impl std::ops::AddAssign for Meters {
    fn add_assign(&mut self, rhs: Self) {
        self.0 += rhs.0
    }
}

impl std::ops::SubAssign for Meters {
    fn sub_assign(&mut self, rhs: Self) {
        self.0 -= rhs.0
    }
}

#[oc_derive::archivable(serde)]
#[derive(Debug, PartialEq, Clone, Copy, PartialOrd, Add, Sub, Mul, Div)]
pub struct MetersSeconds(pub f32);

impl Deref for MetersSeconds {
    type Target = f32;

    fn deref(&self) -> &Self::Target {
        &self.0
    }
}

impl MetersSeconds {
    /// Pixels covered at this speed during `delta` seconds
    pub fn pixels(&self, delta: f32, w: &WorldConfig) -> f32 {
        self.0 * delta * w.geo_pixels_per_meters()
    }
}

/// Distance covered at this speed during given time
impl std::ops::Mul<Seconds> for MetersSeconds {
    type Output = Meters;

    fn mul(self, rhs: Seconds) -> Self::Output {
        Meters(self.0 * rhs.0)
    }
}

/// Amount of `T` per second of game time. Use it for values applied periodically so they don't
/// depend on the tick rate.
#[oc_derive::archivable(serde, bare)]
#[rkyv(
    compare(PartialEq),
    derive(Debug),
    archive_bounds(<T as rkyv::Archive>::Archived: std::fmt::Debug)
)]
#[derive(Debug, PartialEq, PartialOrd, Clone, Copy, Default)]
pub struct PerSeconds<T>(pub T);

impl<T: std::ops::Mul<f32, Output = T>> PerSeconds<T> {
    /// Amount accumulated during `elapsed`
    pub fn over(self, elapsed: Seconds) -> T {
        self.0 * elapsed.0
    }
}

/// Rotation speed
#[oc_derive::archivable(serde)]
#[derive(Debug, PartialEq, Clone, Copy, PartialOrd)]
pub struct DegreesPerSeconds(pub f32);

impl DegreesPerSeconds {
    /// Angle (radians) covered in `delta` seconds
    pub fn radians(&self, delta: f32) -> f32 {
        self.0.to_radians() * delta
    }
}

#[cfg(test)]
mod tests {
    use rstest::rstest;

    use super::*;

    #[rstest]
    #[case(0., 0.)]
    #[case(0.5, 1.)]
    fn meters_seconds_pixels(#[case] delta: f32, #[case] meters: f32) {
        // Given
        let w = WorldConfig::new(100, 100);

        // When
        let pixels = MetersSeconds(2.).pixels(delta, &w);

        // Then
        assert_eq!(pixels, meters * w.geo_pixels_per_meters());
    }
}
