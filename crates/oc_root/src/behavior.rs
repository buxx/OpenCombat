/// Under this stamina, individual is fatigued
pub const FATIGUE_FATIGUED_STAMINA: f32 = 0.50;
/// Under this stamina, individual is exhausted
pub const FATIGUE_EXHAUSTED_STAMINA: f32 = 0.25;

#[oc_derive::archivable(serde)]
#[derive(Debug, Clone, Copy, PartialEq, PartialOrd, Default)]
pub struct Suppress(pub f32);

impl Suppress {
    pub const MAX: Suppress = Suppress(255.0);

    pub fn zero() -> Self {
        Self(0.0)
    }

    pub fn normalize(&self) -> f32 {
        self.0 / Self::MAX.0
    }

    /// Increased by `value`, bounded to [`Suppress::MAX`]
    pub fn increase(mut self, value: Suppress) -> Suppress {
        self.0 = (self.0 + value.0).min(Self::MAX.0);
        self
    }

    /// Decreased by `value`, bounded to zero
    pub fn decrease(mut self, value: Suppress) -> Suppress {
        self.0 = (self.0 - value.0).max(0.0);
        self
    }
}

impl std::ops::Mul<f32> for Suppress {
    type Output = Suppress;

    fn mul(self, rhs: f32) -> Suppress {
        Suppress(self.0 * rhs)
    }
}

#[oc_derive::archivable(serde)]
#[derive(Debug, Clone, Copy, PartialEq, PartialOrd, Default)]
pub struct Stun(pub f32);

impl Stun {
    pub const MAX: Stun = Stun(255.0);

    pub fn zero() -> Self {
        Self(0.0)
    }

    pub fn is_zero(&self) -> bool {
        self.0 <= 0.0
    }

    /// Decreased by `value`, bounded to zero
    pub fn decrease(mut self, value: Stun) -> Stun {
        self.0 = (self.0 - value.0).max(0.0);
        self
    }
}

impl std::ops::Mul<f32> for Stun {
    type Output = Stun;

    fn mul(self, rhs: f32) -> Stun {
        Stun(self.0 * rhs)
    }
}

/// Fatigue of an individual: `0.0` is fully rested, `1.0` is fully exhausted
#[oc_derive::archivable(serde)]
#[derive(Debug, Clone, Copy, PartialEq, PartialOrd, Default)]
pub struct Fatigue(pub f32);

impl Fatigue {
    pub const ZERO: Fatigue = Fatigue(0.0);

    /// Fatigue increased by `increase` and decreased by `decrease`, clamped in `0.0..=1.0`
    pub fn tick(self, increase: f32, decrease: f32) -> Fatigue {
        Fatigue((self.0 + increase - decrease).clamp(0.0, 1.0))
    }

    /// Remaining stamina, `1.0` when fully rested, `0.0` when fully exhausted
    pub fn stamina(&self) -> f32 {
        1.0 - self.0
    }

    pub fn state(&self) -> FatigueState {
        let stamina = self.stamina();
        if stamina < FATIGUE_EXHAUSTED_STAMINA {
            FatigueState::Exhausted
        } else if stamina < FATIGUE_FATIGUED_STAMINA {
            FatigueState::Fatigued
        } else {
            FatigueState::Ok
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FatigueState {
    Ok,
    Fatigued,
    Exhausted,
}

impl FatigueState {
    pub fn hud_label(&self) -> &str {
        match self {
            FatigueState::Ok => "Ok",
            FatigueState::Fatigued => "Fatigue",
            FatigueState::Exhausted => "Exhausted",
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn recovery_does_not_depend_on_tick_rate() {
        use crate::physics::{PerSeconds, Seconds};

        let rate = PerSeconds(Stun(5.0));
        let once = Stun(150.0).decrease(rate.over(Seconds(1.0)));
        let four_times = (0..4).fold(Stun(150.0), |stun, _| {
            stun.decrease(rate.over(Seconds(0.25)))
        });
        assert_eq!(once, four_times);

        let rate = PerSeconds(Suppress(20.0));
        let once = Suppress(100.0).decrease(rate.over(Seconds(1.0)));
        let four_times = (0..4).fold(Suppress(100.0), |suppress, _| {
            suppress.decrease(rate.over(Seconds(0.25)))
        });
        assert_eq!(once, four_times);
    }

    #[test]
    fn fatigue_tick_clamps() {
        assert_eq!(Fatigue(0.9).tick(0.5, 0.0), Fatigue(1.0));
        assert_eq!(Fatigue(0.1).tick(0.0, 0.5), Fatigue(0.0));
    }

    #[test]
    fn fatigue_states() {
        assert_eq!(Fatigue(0.0).state(), FatigueState::Ok);
        assert_eq!(Fatigue(0.5).state(), FatigueState::Ok);
        assert_eq!(Fatigue(0.51).state(), FatigueState::Fatigued);
        assert_eq!(Fatigue(0.75).state(), FatigueState::Fatigued);
        assert_eq!(Fatigue(0.76).state(), FatigueState::Exhausted);
    }
}
