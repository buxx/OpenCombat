#[oc_derive::archivable(serde)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum ExplosionSprite {
    /// Fire ball turning into a large grey smoke cloud
    #[default]
    Classic,
    Fireball,
    BlackSmoke,
    Burst,
    Flare,
    Sparks,
    Starburst,
}

impl ExplosionSprite {
    pub const ALL: [ExplosionSprite; 7] = [
        ExplosionSprite::Classic,
        ExplosionSprite::Fireball,
        ExplosionSprite::BlackSmoke,
        ExplosionSprite::Burst,
        ExplosionSprite::Flare,
        ExplosionSprite::Sparks,
        ExplosionSprite::Starburst,
    ];

    /// Row of this explosion in the explosions sprite sheet
    pub fn row(&self) -> usize {
        *self as usize
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_all_rows_follow_variants_order() {
        // Given / When
        let rows: Vec<usize> = ExplosionSprite::ALL.iter().map(|e| e.row()).collect();

        // Then
        assert_eq!(rows, (0..ExplosionSprite::ALL.len()).collect::<Vec<_>>());
    }
}
