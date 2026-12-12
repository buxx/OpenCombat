use derive_more::{Constructor, Deref, DerefMut};
use oc_individual::IndividualIndex;
#[cfg(feature = "debug")]
use oc_root::geo::WorldVec3;
use oc_root::opacity::CumulatedOpacity;
use oc_utils::index::AtIndex;

#[derive(Debug, Clone, Deref, DerefMut)]
pub struct Visibilities {
    /// Vector containing visibility for each individual for each individual
    values: Vec<Vec<Visibility>>,
}

#[oc_derive::archivable]
#[derive(Debug, Clone, PartialEq, Constructor)]
pub struct Visibility {
    pub visible: bool,
    pub opacity: CumulatedOpacity,
    #[cfg(feature = "debug")]
    pub sections: Vec<(WorldVec3, WorldVec3, CumulatedOpacity)>,
}

impl Default for Visibility {
    fn default() -> Self {
        Self {
            visible: false,
            opacity: CumulatedOpacity(1.0),
            #[cfg(feature = "debug")]
            sections: vec![],
        }
    }
}

impl Visibilities {
    pub fn empty(count: usize) -> Self {
        let values = vec![vec![Visibility::default(); count]; count];
        Self { values }
    }

    /// Reset all visibilities to default for `count` individuals, reusing memory when the
    /// individuals count didn't change
    pub fn reset(&mut self, count: usize) {
        if self.values.len() != count {
            *self = Self::empty(count);
            return;
        }
        self.values
            .iter_mut()
            .for_each(|row| row.fill(Visibility::default()));
    }

    pub fn for_(&self, i: IndividualIndex) -> &Vec<Visibility> {
        self.values.at(i)
    }

    #[cfg(feature = "tests")]
    pub fn values_mut(&mut self) -> &mut Vec<Vec<Visibility>> {
        &mut self.values
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_reset_clears_values_in_place() {
        let mut visibilities = Visibilities::empty(2);
        visibilities[0][1] = Visibility {
            visible: true,
            ..Default::default()
        };

        visibilities.reset(2);
        assert!(
            visibilities
                .iter()
                .flatten()
                .all(|v| *v == Visibility::default())
        );

        visibilities.reset(3);
        assert_eq!(visibilities.len(), 3);
        assert!(visibilities.iter().all(|row| row.len() == 3));
    }
}
