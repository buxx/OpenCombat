//! Ratios (0.0 to 1.0) used by AIs, typed by what they measure

macro_rules! ratio {
    ($(#[$doc:meta])* $name:ident) => {
        $(#[$doc])*
        #[derive(Debug, Clone, Copy, PartialEq, PartialOrd, Default)]
        pub struct $name(pub f32);

        impl $name {
            pub const ZERO: Self = Self(0.0);
            pub const FULL: Self = Self(1.0);

            pub fn total_cmp(&self, other: &Self) -> std::cmp::Ordering {
                self.0.total_cmp(&other.0)
            }

            pub fn min(self, other: Self) -> Self {
                Self(self.0.min(other.0))
            }
        }

        impl std::ops::Add for $name {
            type Output = Self;

            fn add(self, rhs: Self) -> Self {
                Self(self.0 + rhs.0)
            }
        }

        impl std::ops::Sub for $name {
            type Output = Self;

            fn sub(self, rhs: Self) -> Self {
                Self(self.0 - rhs.0)
            }
        }

        impl std::ops::Mul<f32> for $name {
            type Output = Self;

            fn mul(self, rhs: f32) -> Self {
                Self(self.0 * rhs)
            }
        }

        /// Ratio between two values
        impl std::ops::Div for $name {
            type Output = f32;

            fn div(self, rhs: Self) -> f32 {
                self.0 / rhs.0
            }
        }
    };
}

ratio!(
    /// Elapsed part of the battle duration (0.0 at fight start, 1.0 at its end). Also used for
    /// durations expressed as part of the battle duration.
    BattleProgress
);

ratio!(
    /// Part of the individuals of a side still operational (1.0: no losses)
    Morale
);

ratio!(
    /// Part of the individuals of a side not operational anymore (0.0: no losses)
    Losses
);

ratio!(
    /// Protection of a position (0.0: exposed, 1.0: fully covered), from opacity of surrounding
    /// tiles or from tiles intercepting fire
    Cover
);

impl Morale {
    pub fn losses(&self) -> Losses {
        Losses(1.0 - self.0)
    }
}

impl Losses {
    pub fn morale(&self) -> Morale {
        Morale(1.0 - self.0)
    }
}
