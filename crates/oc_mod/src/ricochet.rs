use crate::nature::ImpactKind;

#[oc_derive::archivable(serde)]
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Ricochet {
    /// Critical grazing angle (degrees): no ricochet at or above it
    pub critical_angle: f32,
    /// Ricochet chance (0.0 to 1.0)
    pub chance: f32,
    /// Exit angle factor range (exit angle / incident angle): lower than 1.0 for hard surfaces,
    /// greater for yielding ones
    pub exit_factor: (f32, f32),
}

impl Ricochet {
    pub const NEVER: Self = Self {
        critical_angle: 0.0,
        chance: 0.0,
        exit_factor: (1.0, 1.0),
    };

    /// Default ricochet of a nature, by its impact kind
    pub fn of_impact(impact: ImpactKind) -> Self {
        match impact {
            ImpactKind::Ground => Self {
                critical_angle: 8.0,
                chance: 0.6,
                exit_factor: (1.0, 1.8),
            },
            ImpactKind::Wall => Self {
                critical_angle: 20.0,
                chance: 0.6,
                exit_factor: (0.6, 1.0),
            },
            ImpactKind::Metal => Self {
                critical_angle: 30.0,
                chance: 0.8,
                exit_factor: (0.5, 0.9),
            },
        }
    }

    /// Default ricochet on vehicle armor
    pub fn armor() -> Self {
        Self {
            critical_angle: 35.0,
            chance: 0.85,
            exit_factor: (0.5, 0.9),
        }
    }

    /// Ricochet chance (0.0 to 1.0) of an impact with `grazing` angle (degrees, between trajectory
    /// and surface). Critical angle is multiplied by `angle_factor` (projectile kind).
    pub fn probability(&self, grazing: f32, angle_factor: f32) -> f32 {
        let critical = self.critical_angle * angle_factor;
        if critical <= 0.0 || !(0.0..critical).contains(&grazing) {
            return 0.0;
        }

        let full = critical * 0.5;
        let falloff = match grazing <= full {
            true => 1.0,
            false => (critical - grazing) / (critical - full),
        };

        self.chance.clamp(0.0, 1.0) * falloff
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ricochet() -> Ricochet {
        Ricochet {
            critical_angle: 20.0,
            chance: 0.8,
            exit_factor: (1.0, 1.0),
        }
    }

    #[test]
    fn test_probability_max_when_grazing() {
        assert_eq!(ricochet().probability(0.0, 1.0), 0.8);
        assert_eq!(ricochet().probability(10.0, 1.0), 0.8);
    }

    #[test]
    fn test_probability_decreases_to_critical() {
        let p = ricochet().probability(15.0, 1.0);
        assert!((p - 0.4).abs() < 1e-5, "{p}");
    }

    #[test]
    fn test_probability_zero_from_critical() {
        assert_eq!(ricochet().probability(20.0, 1.0), 0.0);
        assert_eq!(ricochet().probability(60.0, 1.0), 0.0);
    }

    #[test]
    fn test_probability_angle_factor() {
        // Critical angle become 10.0
        assert_eq!(ricochet().probability(12.0, 0.5), 0.0);
        assert_eq!(ricochet().probability(4.0, 0.5), 0.8);
    }

    #[test]
    fn test_probability_never() {
        assert_eq!(Ricochet::NEVER.probability(0.0, 1.0), 0.0);
    }
}
