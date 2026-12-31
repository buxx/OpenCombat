use oc_root::{WcfgFrom, WcfgInto, WorldConfig};
use oc_utils::d2::Xy;

use crate::tile::{TileXy, WorldTileIndex};

#[oc_derive::archivable]
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct RegionXy(pub Xy);

impl RegionXy {
    /// Size in tiles: border regions are smaller, see [`WorldConfig::region_size`]
    pub fn size(&self, w: &WorldConfig) -> Xy {
        let (width, height) = w.region_size(self.0.0, self.0.1);
        Xy(width, height)
    }

    /// Size in pixels: border regions are smaller, see [`WorldConfig::region_size_pixels`]
    pub fn size_pixels(&self, w: &WorldConfig) -> Xy {
        let (width, height) = w.region_size_pixels(self.0.0, self.0.1);
        Xy(width, height)
    }

    /// World pixel position of region top left corner
    pub fn origin_pixels(&self, w: &WorldConfig) -> Xy {
        Xy(
            self.0.0 * w.region_width() * w.geo_pixels_per_tile(),
            self.0.1 * w.region_height() * w.geo_pixels_per_tile(),
        )
    }

    /// World pixel position of region center (for sprites and meshes centered on region)
    pub fn center_pixels(&self, w: &WorldConfig) -> (f32, f32) {
        let origin = self.origin_pixels(w);
        let size = self.size_pixels(w);
        (
            origin.0 as f32 + size.0 as f32 / 2.,
            origin.1 as f32 + size.1 as f32 / 2.,
        )
    }
}

impl From<RegionXy> for (u64, u64) {
    fn from(value: RegionXy) -> Self {
        (value.0.0, value.0.1)
    }
}

oc_utils::index_type! {
    pub struct WorldRegionIndex(pub u64);
}

impl WorldRegionIndex {
    pub fn background_file_name(&self) -> String {
        format!("{}.png", self.0)
    }
}

impl WcfgFrom<WorldRegionIndex> for RegionXy {
    fn from_(WorldRegionIndex(i): WorldRegionIndex, w: &WorldConfig) -> Self {
        let x = i % w.regions_width();
        let y = i / w.regions_width();
        Self(Xy(x, y))
    }
}

impl WcfgFrom<WorldRegionIndex> for Xy {
    fn from_(WorldRegionIndex(i): WorldRegionIndex, w: &WorldConfig) -> Self {
        let x = i % w.regions_width();
        let y = i / w.regions_width();
        Xy(x, y)
    }
}

impl WcfgFrom<RegionXy> for WorldRegionIndex {
    fn from_(RegionXy(Xy(x, y)): RegionXy, w: &WorldConfig) -> Self {
        Self(y * w.regions_width() + x)
    }
}

impl WcfgFrom<WorldTileIndex> for WorldRegionIndex {
    fn from_(tile: WorldTileIndex, w: &WorldConfig) -> Self {
        let tile_xy: TileXy = tile.into_(w);
        let region_xy: RegionXy = tile_xy.into_(w);
        region_xy.into_(w)
    }
}

impl WcfgFrom<TileXy> for RegionXy {
    fn from_(value: TileXy, w: &WorldConfig) -> Self {
        Self(Xy(
            value.0.0 / w.region_width(),
            value.0.1 / w.region_height(),
        ))
    }
}

impl WcfgFrom<TileXy> for WorldRegionIndex {
    fn from_(tile: TileXy, w: &WorldConfig) -> Self {
        let region_xy: RegionXy = tile.into_(w);
        region_xy.into_(w)
    }
}

pub trait Region {
    fn region(&self) -> WorldRegionIndex;
    fn set_region(&mut self, value: WorldRegionIndex);
}

#[cfg(test)]
mod tests {
    use rstest::rstest;

    use super::*;

    #[rstest]
    #[case(9, 0, 9)]
    #[case(10, 0, 10)]
    #[case(9, 1, 19)]
    #[case(11, 1, 21)]
    pub fn test_world_region_index_from_world_region_xy(
        #[case] x: u64,
        #[case] y: u64,
        #[case] i: u64,
    ) {
        // Given

        let w = WorldConfig::new(1000, 1000)
            .with_region_width(100)
            .with_region_height(100);

        // When
        let index = WorldRegionIndex::from_(RegionXy(Xy(x, y)), &w);

        // Then
        assert_eq!(index.0, i);
    }

    #[rstest]
    #[case(0, 0, 0)] // Top left tile is de facto in first region
    #[case(100, 0, 1)] // First tile in second region
    #[case(0, 1, 0)] // First tile in second world row is first region of world
    #[case(0, 100, 10)]
    pub fn test_world_region_index_from_world_tile_index(
        #[case] x: u64,
        #[case] y: u64,
        #[case] i: u64,
    ) {
        // Given

        let w = WorldConfig::new(1000, 1000)
            .with_region_width(100)
            .with_region_height(100);

        // When
        let tile_index = WorldTileIndex::from_(TileXy(Xy(x, y)), &w);
        let region_index = WorldRegionIndex::from_(tile_index, &w);

        // Then
        assert_eq!(region_index.0, i);
    }

    fn not_multiple_world() -> WorldConfig {
        // 3 x 2 regions: last column is 50 tiles wide, last row 40 tiles high
        WorldConfig::new(250, 90)
            .with_geo_pixels_per_tile(5)
            .with_region_width(100)
            .with_region_height(50)
    }

    #[rstest]
    #[case::first(0, 0, 0)]
    #[case::last_column_start(200, 0, 2)]
    #[case::right_border(249, 0, 2)]
    #[case::second_row(0, 50, 3)]
    #[case::bottom_border(0, 89, 3)]
    #[case::corner(249, 89, 5)]
    fn test_world_region_index_from_tile_with_border_regions(
        #[case] x: u64,
        #[case] y: u64,
        #[case] i: u64,
    ) {
        // Given
        let w = not_multiple_world();

        // When
        let region = WorldRegionIndex::from_(TileXy(Xy(x, y)), &w);

        // Then
        assert_eq!(region.0, i);
        assert!(region.0 < w.regions_count());
    }

    #[test]
    fn test_world_region_index_round_trip_with_border_regions() {
        // Given
        let w = not_multiple_world();

        for i in 0..w.regions_count() {
            // When
            let xy: RegionXy = WorldRegionIndex(i).into_(&w);
            let back: WorldRegionIndex = xy.into_(&w);

            // Then
            assert_eq!(back.0, i);
        }
    }

    #[test]
    fn test_every_tile_in_its_region_bounds() {
        // Given
        let w = not_multiple_world();

        for y in 0..w.world_height() {
            for x in 0..w.world_width() {
                // When
                let region: RegionXy = TileXy(Xy(x, y)).into_(&w);
                let origin: TileXy = region.into_(&w);
                let size = region.size(&w);

                // Then
                assert!(
                    x >= origin.0.0 && x < origin.0.0 + size.0,
                    "x={x} {region:?}"
                );
                assert!(
                    y >= origin.0.1 && y < origin.0.1 + size.1,
                    "y={y} {region:?}"
                );
            }
        }
    }

    #[rstest]
    #[case::inner(0, 0, (250., 125.))]
    #[case::last_column(2, 0, (1125., 125.))]
    #[case::corner(2, 1, (1125., 350.))]
    fn test_region_center_pixels_with_border_regions(
        #[case] x: u64,
        #[case] y: u64,
        #[case] expected: (f32, f32),
    ) {
        // Given
        let w = not_multiple_world();

        // When
        let center = RegionXy(Xy(x, y)).center_pixels(&w);

        // Then
        assert_eq!(center, expected);
    }
}
