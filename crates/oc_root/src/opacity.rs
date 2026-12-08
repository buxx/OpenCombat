use derive_more::{Add, Deref};

use crate::physics::Meters;

#[oc_derive::archivable]
#[derive(Debug, Clone, Copy, Deref, PartialEq)]
pub struct Opacity(pub f32);

#[oc_derive::archivable]
#[derive(Debug, Clone, Copy, Deref, PartialEq, PartialOrd, Add)]
pub struct CumulatedOpacity(pub f32);

/// Opacity of a line of fire
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct FireOpacity {
    /// Cumulated opacity at target
    pub opacity: CumulatedOpacity,
    /// Opaque distance: sum, for each line of fire section, of its length multiplied by its
    /// cumulated opacity (bounded to 1). An obstacle near the shooter hides the rest of the line
    /// of fire (long opaque distance), one near the target hides only its end (short opaque
    /// distance).
    pub opaque: Meters,
}

impl FireOpacity {
    pub const ZERO: Self = Self {
        opacity: CumulatedOpacity(0.),
        opaque: Meters(0.),
    };

    /// Build from line of fire `sections` (length, cumulated opacity)
    pub fn from_sections(sections: impl IntoIterator<Item = (Meters, CumulatedOpacity)>) -> Self {
        sections
            .into_iter()
            .fold(Self::ZERO, |fire, (length, opacity)| Self {
                opacity,
                opaque: Meters(fire.opaque.0 + length.0 * opacity.0.clamp(0., 1.)),
            })
    }

    /// Aim error radius caused by this opacity: the shooter doesn't see precisely where its
    /// target is (see [`crate::WorldConfig::opacity_aim_error`])
    pub fn aim_error(&self, w: &crate::WorldConfig) -> Meters {
        Meters(self.opaque.0 * w.opacity_aim_error())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::WorldConfig;

    fn w() -> WorldConfig {
        WorldConfig::new(100, 100).with_opacity_aim_error(0.1)
    }

    #[test]
    fn no_opacity_no_aim_error() {
        let fire = FireOpacity::from_sections([(Meters(1000.), CumulatedOpacity(0.))]);
        assert_eq!(fire.aim_error(&w()), Meters(0.));
    }

    #[test]
    fn opaque_distance_accumulated_by_section() {
        let fire = FireOpacity::from_sections([
            (Meters(50.), CumulatedOpacity(0.)),
            (Meters(30.), CumulatedOpacity(0.5)),
            (Meters(20.), CumulatedOpacity(1.)),
        ]);
        assert_eq!(fire.opacity, CumulatedOpacity(1.));
        assert!((fire.opaque.0 - 35.).abs() < 1e-4);
        assert!((fire.aim_error(&w()).0 - 3.5).abs() < 1e-4);
    }

    #[test]
    fn obstacle_near_shooter_is_worse_than_near_target() {
        let near_shooter = FireOpacity::from_sections([
            (Meters(5.), CumulatedOpacity(0.)),
            (Meters(95.), CumulatedOpacity(0.5)),
        ]);
        let near_target = FireOpacity::from_sections([
            (Meters(95.), CumulatedOpacity(0.)),
            (Meters(5.), CumulatedOpacity(0.5)),
        ]);
        assert_eq!(near_shooter.opacity, near_target.opacity);
        assert!(near_shooter.opaque.0 > near_target.opaque.0 * 10.);
    }

    #[test]
    fn section_opacity_is_bounded() {
        let fire = FireOpacity::from_sections([(Meters(10.), CumulatedOpacity(3.))]);
        assert_eq!(fire.opaque, Meters(10.));
    }
}
