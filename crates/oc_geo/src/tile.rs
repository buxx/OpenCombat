use oc_root::{
    WcfgFrom, WorldConfig,
    geo::{WorldVec2, WorldVec3},
};
use oc_utils::{d2::Xy, true_};

use crate::region::RegionXy;

#[oc_derive::archivable]
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TileXy(pub Xy);

impl TileXy {
    pub fn clamped(&self, w: &WorldConfig) -> Self {
        Self(Xy(
            self.0.0.min(w.world_width() - 1),
            self.0.1.min(w.world_height() - 1),
        ))
    }

    /// Tile containing the given world position, None when the position is outside of the world
    /// (negative or beyond the last tile). Unlike `TileXy::from_`, negative pixels do not
    /// silently map to tile 0 and `x >= width` does not spill into the next row.
    pub fn try_from_pixels(p: WorldVec2, w: &WorldConfig) -> Option<Self> {
        if !(p.x >= 0. && p.y >= 0.) {
            return None;
        }
        let tile = Self(Xy(
            p.x as u64 / w.geo_pixels_per_tile(),
            p.y as u64 / w.geo_pixels_per_tile(),
        ));
        tile.in_world(w).then_some(tile)
    }

    /// False for tile coordinates beyond the world size (e.g. x >= width), which would wrap
    /// into the next row when converted to an index
    pub fn in_world(&self, w: &WorldConfig) -> bool {
        self.0.0 < w.world_width() && self.0.1 < w.world_height()
    }

    /// Tiles of the square of given `radius` centered on `self`, rows by rows.
    pub fn square_around(self, radius: u64) -> impl Iterator<Item = Self> {
        let Xy(x, y) = self.0;
        let radius = radius as i64;
        (-radius..=radius)
            .flat_map(move |dy| (-radius..=radius).map(move |dx| (dx, dy)))
            .filter_map(move |(dx, dy)| {
                Some(Self(Xy(
                    x.checked_add_signed(dx)?,
                    y.checked_add_signed(dy)?,
                )))
            })
    }

    pub fn point(&self, w: &WorldConfig) -> [f32; 2] {
        [
            self.0.0 as f32 * w.geo_pixels_per_tile() as f32,
            self.0.1 as f32 * w.geo_pixels_per_tile() as f32,
        ]
    }

    /// World position of the center of the tile
    pub fn center(&self, w: &WorldConfig) -> WorldVec2 {
        let ppt = w.geo_pixels_per_tile() as f32;
        WorldVec2::new((self.0.0 as f32 + 0.5) * ppt, (self.0.1 as f32 + 0.5) * ppt)
    }
}

impl From<TileXy> for (u64, u64) {
    fn from(value: TileXy) -> Self {
        (value.0.0, value.0.1)
    }
}

impl WcfgFrom<TileXy> for WorldVec2 {
    fn from_(value: TileXy, w: &WorldConfig) -> Self {
        WorldVec2::new(
            value.0.0 as f32 * w.geo_pixels_per_tile() as f32,
            value.0.1 as f32 * w.geo_pixels_per_tile() as f32,
        )
    }
}

/// Assumes the point is in the world; use `try_from_pixels` otherwise.
impl WcfgFrom<WorldVec2> for TileXy {
    fn from_(value: WorldVec2, w: &WorldConfig) -> Self {
        TileXy::from_([value.x, value.y], w)
    }
}

impl WcfgFrom<TileXy> for WorldVec3 {
    fn from_(value: TileXy, w: &WorldConfig) -> Self {
        WorldVec3::new(
            value.0.0 as f32 * w.geo_pixels_per_tile() as f32,
            value.0.1 as f32 * w.geo_pixels_per_tile() as f32,
            0.,
        )
    }
}

impl WcfgFrom<WorldVec3> for TileXy {
    fn from_(value: WorldVec3, w: &WorldConfig) -> Self {
        TileXy::from_([value.x, value.y], w)
    }
}

// a little bit tricky ...
impl WcfgFrom<TileXy> for [f32; 2] {
    fn from_(value: TileXy, w: &WorldConfig) -> Self {
        [
            value.0.0 as f32 * w.geo_pixels_per_tile() as f32,
            value.0.1 as f32 * w.geo_pixels_per_tile() as f32,
        ]
    }
}

// a little bit tricky ...
impl WcfgFrom<(f32, f32)> for TileXy {
    fn from_(value: (f32, f32), w: &WorldConfig) -> Self {
        TileXy(Xy(
            value.0 as u64 / w.geo_pixels_per_tile(),
            value.1 as u64 / w.geo_pixels_per_tile(),
        ))
    }
}

// a little bit tricky ...
impl WcfgFrom<glam::Vec2> for TileXy {
    fn from_(value: glam::Vec2, w: &WorldConfig) -> Self {
        TileXy(Xy(
            value.x as u64 / w.geo_pixels_per_tile(),
            value.y as u64 / w.geo_pixels_per_tile(),
        ))
    }
}

// a little bit tricky ...
impl WcfgFrom<glam::Vec3> for TileXy {
    fn from_(value: glam::Vec3, w: &WorldConfig) -> Self {
        TileXy(Xy(
            value.x as u64 / w.geo_pixels_per_tile(),
            value.y as u64 / w.geo_pixels_per_tile(),
        ))
    }
}

// a little bit tricky ...
impl WcfgFrom<TileXy> for [f32; 3] {
    fn from_(value: TileXy, w: &WorldConfig) -> Self {
        [
            value.0.0 as f32 * w.geo_pixels_per_tile() as f32,
            value.0.1 as f32 * w.geo_pixels_per_tile() as f32,
            0.0,
        ]
    }
}

oc_utils::index_type! {
    pub struct WorldTileIndex(pub u64);
}

impl WorldTileIndex {
    /// Index of the tile containing the given world position, None when outside of the world
    pub fn try_from_pixels(p: WorldVec2, w: &WorldConfig) -> Option<Self> {
        TileXy::try_from_pixels(p, w).map(|tile| Self::from_(tile, w))
    }

    // WARNING: AI generated
    /// Deterministic pseudo-random number (splitmix64) from tile index and salt: always the same
    /// for a given tile
    pub fn seeded(&self, salt: u64) -> u64 {
        let mut z = self
            .0
            .wrapping_add(salt.wrapping_mul(0xD1B5_4A32_D192_ED03))
            .wrapping_add(0x9E37_79B9_7F4A_7C15);
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }

    /// Pick one of `items` seeded by tile index and salt
    pub fn pick<'a, T>(&self, items: &'a [T], salt: u64) -> Option<&'a T> {
        true_!(!items.is_empty(), return None);
        items.get((self.seeded(salt) % items.len() as u64) as usize)
    }
}

oc_utils::index_type! {
    pub struct WorldHeightIndex(pub u64);
}

impl From<WorldHeightIndex> for WorldTileIndex {
    fn from(value: WorldHeightIndex) -> Self {
        Self(value.0)
    }
}

impl WcfgFrom<WorldHeightIndex> for WorldTileIndex {
    fn from_(value: WorldHeightIndex, _: &WorldConfig) -> Self {
        Self(value.0)
    }
}

impl WcfgFrom<WorldTileIndex> for WorldTileIndex {
    fn from_(value: WorldTileIndex, _: &WorldConfig) -> Self {
        Self(value.0)
    }
}

impl From<WorldTileIndex> for WorldHeightIndex {
    fn from(value: WorldTileIndex) -> Self {
        Self(value.0)
    }
}

impl WcfgFrom<WorldTileIndex> for WorldHeightIndex {
    fn from_(value: WorldTileIndex, _: &WorldConfig) -> Self {
        Self(value.0)
    }
}

impl WcfgFrom<WorldTileIndex> for TileXy {
    fn from_(WorldTileIndex(i): WorldTileIndex, w: &WorldConfig) -> Self {
        let x = i % w.world_width();
        let y = i / w.world_width();
        Self(Xy(x, y))
    }
}

impl WcfgFrom<WorldTileIndex> for Xy {
    fn from_(WorldTileIndex(i): WorldTileIndex, w: &WorldConfig) -> Self {
        let x = i % w.world_width();
        let y = i / w.world_width();
        Xy(x, y)
    }
}

impl WcfgFrom<WorldHeightIndex> for Xy {
    fn from_(WorldHeightIndex(i): WorldHeightIndex, w: &WorldConfig) -> Self {
        let x = i % w.world_width();
        let y = i / w.world_width();
        Xy(x, y)
    }
}

impl WcfgFrom<TileXy> for WorldTileIndex {
    fn from_(TileXy(Xy(x, y)): TileXy, w: &WorldConfig) -> Self {
        Self(y * w.world_width() + x)
    }
}

/// Assumes the point is in the world; use `try_from_pixels` otherwise.
impl WcfgFrom<WorldVec2> for WorldTileIndex {
    fn from_(value: WorldVec2, w: &WorldConfig) -> Self {
        WorldTileIndex::from_(
            TileXy(Xy(
                value.x as u64 / w.geo_pixels_per_tile(),
                value.y as u64 / w.geo_pixels_per_tile(),
            )),
            w,
        )
    }
}

impl WcfgFrom<[f32; 2]> for TileXy {
    fn from_(value: [f32; 2], w: &WorldConfig) -> Self {
        Self(Xy(
            value[0] as u64 / w.geo_pixels_per_tile(),
            value[1] as u64 / w.geo_pixels_per_tile(),
        ))
    }
}

impl WcfgFrom<[f32; 3]> for TileXy {
    fn from_(value: [f32; 3], w: &WorldConfig) -> Self {
        Self(Xy(
            value[0] as u64 / w.geo_pixels_per_tile(),
            value[1] as u64 / w.geo_pixels_per_tile(),
        ))
    }
}

impl WcfgFrom<RegionXy> for TileXy {
    fn from_(value: RegionXy, w: &WorldConfig) -> Self {
        let x = value.0.0 * w.region_width();
        let y = value.0.1 * w.region_height();
        Self(Xy(x, y))
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn square_around_skips_negative_coordinates() {
        use super::TileXy;
        use oc_utils::d2::Xy;

        assert_eq!(TileXy(Xy(0, 0)).square_around(1).count(), 4);
        assert_eq!(TileXy(Xy(5, 5)).square_around(1).count(), 9);
        assert_eq!(TileXy(Xy(5, 5)).square_around(2).count(), 25);
        assert_eq!(
            TileXy(Xy(5, 5)).square_around(0).collect::<Vec<_>>(),
            [TileXy(Xy(5, 5))]
        );
    }

    use rstest::rstest;

    use super::*;

    #[rstest]
    #[case(999, 0, 999)]
    #[case(1000, 0, 1000)]
    #[case(1000, 1, 2000)]
    #[case(1001, 1, 2001)]
    pub fn test_world_tile_index(#[case] x: u64, #[case] y: u64, #[case] i: u64) {
        // Given

        let w = WorldConfig::new(1000, 1000);

        // When
        let index = WorldTileIndex::from_(TileXy(Xy(x, y)), &w);

        // Then
        assert_eq!(index.0, i);
    }

    #[test]
    pub fn test_tile_center() {
        // Given
        let w = WorldConfig::new(10, 10);
        let ppt = w.geo_pixels_per_tile() as f32;

        // When
        let first = TileXy(Xy(0, 0)).center(&w);
        let last = TileXy(Xy(9, 9)).center(&w);

        // Then
        assert_eq!(first, WorldVec2::new(ppt / 2., ppt / 2.));
        assert!(last.x < w.world_width_pixels() as f32);
    }

    /// Cases are expressed in tiles (fractional), converted to pixels in the test
    #[rstest]
    #[case(f32::NAN, 0.0, None)]
    #[case(-0.1, 5.0, None)]
    #[case(5.0, -0.1, None)]
    #[case(10.0, 0.0, None)]
    #[case(0.0, 10.0, None)]
    #[case(0.0, 0.0, Some(TileXy(Xy(0, 0))))]
    #[case(9.5, 9.5, Some(TileXy(Xy(9, 9))))]
    pub fn test_try_from_pixels(
        #[case] x_tiles: f32,
        #[case] y_tiles: f32,
        #[case] expected: Option<TileXy>,
    ) {
        // Given
        let w = WorldConfig::new(10, 10);
        let ppt = w.geo_pixels_per_tile() as f32;

        // When
        let tile = TileXy::try_from_pixels(WorldVec2::new(x_tiles * ppt, y_tiles * ppt), &w);

        // Then
        assert_eq!(tile, expected);
    }

    #[test]
    pub fn test_world_tile_index_try_from_pixels_no_row_spill() {
        // Given
        let w = WorldConfig::new(10, 10);
        let ppt = w.geo_pixels_per_tile() as f32;

        // When
        let outside = WorldTileIndex::try_from_pixels(WorldVec2::new(ppt * 10.5, 0.), &w);
        let inside = WorldTileIndex::try_from_pixels(WorldVec2::new(ppt * 9.5, ppt), &w);

        // Then
        assert_eq!(outside, None);
        assert_eq!(inside, Some(WorldTileIndex(19)));
    }
}
