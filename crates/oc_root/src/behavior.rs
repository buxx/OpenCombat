/// Under this stamina, individual is fatigued
pub const FATIGUE_FATIGUED_STAMINA: f32 = 0.50;
/// Under this stamina, individual is exhausted
pub const FATIGUE_EXHAUSTED_STAMINA: f32 = 0.25;

#[oc_derive::archivable(serde)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct Suppress(pub u8);

impl Suppress {
    pub fn zero() -> Self {
        Self(0)
    }

    pub fn normalize(&self) -> f32 {
        self.0 as f32 / 255.0
    }

    pub fn decrease(mut self, value: Suppress) -> Suppress {
        self.0 = self.0.saturating_sub(value.0);
        self
    }
}

#[oc_derive::archivable(serde)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct Stun(pub u8);

impl Stun {
    pub fn zero() -> Self {
        Self(0)
    }

    pub fn is_zero(&self) -> bool {
        self.0 == 0
    }

    pub fn decrease(mut self, value: Stun) -> Stun {
        self.0 = self.0.saturating_sub(value.0);
        self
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
