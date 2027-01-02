// WARNING: AI generated module
use bevy::asset::RenderAssetUsages;
use bevy::mesh::{Indices, PrimitiveTopology};
use bevy::prelude::*;
use geo::{BooleanOps, Coord, LineString, Rect, TriangulateEarcut};
use oc_geo::region::{RegionXy, WorldRegionIndex};
use oc_geo::tile::TileXy;
use oc_root::geo::{ScreenVec3, WorldVec2, WorldVec3};
use oc_root::{WcfgFrom, WcfgInto, WorldConfig};
use oc_utils::d2::Xy;
use oc_utils::polygon::Polygon;
use oc_world::interior::Interior;

#[derive(Component, Debug, Clone, Copy, PartialEq)]
pub struct InteriorVolume {
    /// Lowest ground under the interior: the volume starts here
    pub ground_min: f32,
    /// Highest ground under the interior: walls height is counted from here
    pub ground_max: f32,
    /// Real height of the building above the ground
    pub height: f32,
}

impl InteriorVolume {
    /// Volume of the interior from its tiles `(ground, nature)` heights.
    /// None when no tile under the interior is known.
    pub fn new(
        w: &WorldConfig,
        interior: &Interior,
        tile: impl Fn(TileXy) -> Option<(f32, f32)>,
    ) -> Option<Self> {
        let tiles: Vec<(f32, f32)> = tiles_inside(w, interior).filter_map(tile).collect();
        let (ground_min, ground_max) = min_max(tiles.iter().map(|(ground, _)| *ground))?;
        let walls = walls_height(w, interior, tiles.iter().map(|(_, nature)| *nature));

        Some(Self {
            ground_min,
            ground_max,
            height: interior.floor_z().pixels(w) + walls,
        })
    }

    /// Transform of the volume meshes (built from z 0.0 to 1.0) for given relief exaggeration.
    /// The ground is exaggerated (to follow the terrain), but not the building height.
    pub fn transform(&self, z_scale: f32) -> Transform {
        let exaggerated_ground = (self.ground_max - self.ground_min) * z_scale;
        Transform::from_xyz(0., 0., self.ground_min * z_scale).with_scale(Vec3::new(
            1.,
            1.,
            exaggerated_ground + self.height,
        ))
    }
}

/// Highest tile nature (the walls), or the floor height when the interior has no walls
fn walls_height(w: &WorldConfig, interior: &Interior, natures: impl Iterator<Item = f32>) -> f32 {
    let highest = natures.fold(0., f32::max);
    if highest > 0. {
        highest
    } else {
        interior.floor_height.pixels(w)
    }
}

/// Lowest and highest values, None when there is no value
fn min_max(values: impl Iterator<Item = f32>) -> Option<(f32, f32)> {
    values.fold(None, |acc, v| match acc {
        None => Some((v, v)),
        Some((min, max)) => Some((min.min(v), max.max(v))),
    })
}

/// Tiles whose center is inside the interior
fn tiles_inside(w: &WorldConfig, interior: &Interior) -> impl Iterator<Item = TileXy> {
    tiles_bounds(w, interior.points())
        .into_iter()
        .flat_map(|(start, end)| rectangle(start.0, end.0))
        .map(TileXy)
        .filter(move |xy| interior.contains(xy.center(w)))
}

/// First and last tiles of polygon bounding box
fn tiles_bounds(w: &WorldConfig, points: &[WorldVec2]) -> Option<(TileXy, TileXy)> {
    let (min_x, max_x) = min_max(points.iter().map(|p| p.x))?;
    let (min_y, max_y) = min_max(points.iter().map(|p| p.y))?;
    let tile = |x: f32, y: f32| TileXy::from_([x, y], w).clamped(w);
    Some((tile(min_x, min_y), tile(max_x, max_y)))
}

/// Coordinates of the rectangle from `start` to `end` (included), row by row
fn rectangle(Xy(x0, y0): Xy, Xy(x1, y1): Xy) -> impl Iterator<Item = Xy> {
    (y0..=y1).flat_map(move |y| (x0..=x1).map(move |x| Xy(x, y)))
}

/// Regions overlapped by the interior bounding box
pub fn interior_regions(w: &WorldConfig, interior: &Interior) -> Vec<WorldRegionIndex> {
    let Some((start, end)) = tiles_bounds(w, interior.points()) else {
        return vec![];
    };
    let (start, end): (RegionXy, RegionXy) = (start.into_(w), end.into_(w));
    rectangle(start.0, end.0)
        .map(|xy| RegionXy(xy).into_(w))
        .collect()
}

/// Mesh attributes of a volume part, in screen coordinates (z from 0.0 to 1.0)
#[derive(Debug, Default)]
pub struct VolumeMesh {
    pub positions: Vec<[f32; 3]>,
    pub normals: Vec<[f32; 3]>,
    pub uvs: Vec<[f32; 2]>,
}

impl VolumeMesh {
    pub fn is_empty(&self) -> bool {
        self.positions.is_empty()
    }

    pub fn build(self) -> Mesh {
        let indices = (0..self.positions.len() as u32).collect();
        Mesh::new(
            PrimitiveTopology::TriangleList,
            RenderAssetUsages::default(),
        )
        .with_inserted_attribute(Mesh::ATTRIBUTE_POSITION, self.positions)
        .with_inserted_attribute(Mesh::ATTRIBUTE_NORMAL, self.normals)
        .with_inserted_attribute(Mesh::ATTRIBUTE_UV_0, self.uvs)
        .with_inserted_indices(Indices::U32(indices))
    }

    fn push_vertex(&mut self, position: Vec3, normal: Vec3, uv: [f32; 2]) {
        self.positions.push(position.to_array());
        self.normals.push(normal.to_array());
        self.uvs.push(uv);
    }

    /// Vertical wall (two triangles, z from 0.0 to 1.0) along the edge from `p0` to `p1` of a
    /// counter clockwise polygon, facing outside (at the right of the edge)
    fn push_wall(&mut self, p0: Vec2, p1: Vec2) {
        let Some(direction) = (p1 - p0).try_normalize() else {
            return;
        };
        let outside = Vec3::new(direction.y, -direction.x, 0.);
        let (bottom0, bottom1) = (p0.extend(0.), p1.extend(0.));
        let (top0, top1) = (p0.extend(1.), p1.extend(1.));
        for (position, uv) in [
            (bottom0, [0., 1.]),
            (bottom1, [1., 1.]),
            (top1, [1., 0.]),
            (bottom0, [0., 1.]),
            (top1, [1., 0.]),
            (top0, [0., 0.]),
        ] {
            self.push_vertex(position, outside, uv);
        }
    }

    /// Roof triangle (at z 1.0) facing up, from its `(screen position, uv)` corners
    fn push_roof_triangle(&mut self, mut corners: [(Vec2, [f32; 2]); 3]) {
        let area = signed_area(&corners.map(|(p, _)| p));
        if area.abs() <= f32::EPSILON {
            return;
        }
        // Face up: counter clockwise when seen from above
        if area < 0. {
            corners.swap(1, 2);
        }
        for (p, uv) in corners {
            self.push_vertex(p.extend(1.), Vec3::Z, uv);
        }
    }
}

/// Vertical walls along the interior polygon, facing outside, from z 0.0 to 1.0
pub fn walls_mesh(w: &WorldConfig, interior: &Interior) -> VolumeMesh {
    let mut mesh = VolumeMesh::default();
    if let Some(outline) = counter_clockwise_outline(w, interior) {
        for (p0, p1) in edges(&outline) {
            mesh.push_wall(p0, p1);
        }
    }
    mesh
}

/// Interior polygon in screen coordinates, counter clockwise, without repeated points (nor
/// closing point). None when there are less than 3 points.
fn counter_clockwise_outline(w: &WorldConfig, interior: &Interior) -> Option<Vec<Vec2>> {
    let mut points: Vec<Vec2> = interior
        .points()
        .iter()
        .map(|p| screen_position(w, *p))
        .collect();
    points.dedup();
    if points.len() > 1 && points.first() == points.last() {
        points.pop();
    }
    if points.len() < 3 {
        return None;
    }
    if signed_area(&points) < 0. {
        points.reverse();
    }
    Some(points)
}

/// Roof (at z 1.0) of the interior part inside given region, with region background texture uvs
pub fn roof_mesh(w: &WorldConfig, interior: &Interior, region: WorldRegionIndex) -> VolumeMesh {
    let mut mesh = VolumeMesh::default();
    let Some(polygon) = geo_polygon(interior.points()) else {
        return mesh;
    };
    let background = RegionBackground::new(w, region);

    for part in polygon.intersection(&background.rect().to_polygon()) {
        for triangle in part.earcut_triangles() {
            let corners = [triangle.v1(), triangle.v2(), triangle.v3()]
                .map(|c| WorldVec2::new(c.x as f32, c.y as f32))
                .map(|p| (screen_position(w, p), background.uv(p)));
            mesh.push_roof_triangle(corners);
        }
    }
    mesh
}

/// None when there are less than 3 points
fn geo_polygon(points: &[WorldVec2]) -> Option<geo::Polygon<f64>> {
    if points.len() < 3 {
        return None;
    }
    let coords = points.iter().map(|p| geo_coord(p.x, p.y)).collect();
    Some(geo::Polygon::new(LineString::new(coords), vec![]))
}

fn geo_coord(x: f32, y: f32) -> Coord<f64> {
    Coord {
        x: x as f64,
        y: y as f64,
    }
}

/// World area covered by a region background image
struct RegionBackground {
    origin: Vec2,
    size: Vec2,
}

impl RegionBackground {
    fn new(w: &WorldConfig, region: WorldRegionIndex) -> Self {
        let region: RegionXy = region.into_(w);
        let origin = region.origin_pixels(w);
        // Border regions are smaller when world size isn't a multiple of region size
        let size = region.size_pixels(w);
        Self {
            origin: Vec2::new(origin.0 as f32, origin.1 as f32),
            size: Vec2::new(size.0 as f32, size.1 as f32),
        }
    }

    fn rect(&self) -> Rect<f64> {
        let end = self.origin + self.size;
        Rect::new(
            geo_coord(self.origin.x, self.origin.y),
            geo_coord(end.x, end.y),
        )
    }

    /// Background texture coordinates of the world position
    fn uv(&self, p: WorldVec2) -> [f32; 2] {
        ((Vec2::new(p.x, p.y) - self.origin) / self.size).to_array()
    }
}

fn screen_position(w: &WorldConfig, p: WorldVec2) -> Vec2 {
    let p: Vec3 = ScreenVec3::from_(WorldVec3::new(p.x, p.y, 0.), w).into();
    p.truncate()
}

/// Consecutive points pairs of a closed polygon (the last point is linked to the first one)
fn edges(points: &[Vec2]) -> impl Iterator<Item = (Vec2, Vec2)> {
    points
        .iter()
        .copied()
        .zip(points.iter().copied().cycle().skip(1))
}

/// Signed area (positive when counter clockwise)
fn signed_area(points: &[Vec2]) -> f32 {
    edges(points).map(|(a, b)| a.perp_dot(b)).sum::<f32>() / 2.
}

#[cfg(test)]
mod tests {
    use oc_root::physics::Meters;

    use super::*;

    /// 20x20 tiles world of 1 meter tiles (5 pixels), 10x10 tiles regions
    fn world() -> WorldConfig {
        WorldConfig::new(20, 20)
            .with_geo_pixels_per_meters(5.)
            .with_geo_pixels_per_tile(5)
            .with_geo_meters_per_z(Meters(0.1))
            .with_region_width(10)
            .with_region_height(10)
    }

    /// Interior covering tiles from `(x1, y1)` to `(x2, y2)` (included)
    fn interior(w: &WorldConfig, (x1, y1): (u64, u64), (x2, y2): (u64, u64)) -> Interior {
        let px = |v: u64| (v * w.geo_pixels_per_tile()) as f32;
        let points = vec![
            WorldVec2::new(px(x1), px(y1)),
            WorldVec2::new(px(x2 + 1), px(y1)),
            WorldVec2::new(px(x2 + 1), px(y2 + 1)),
            WorldVec2::new(px(x1), px(y2 + 1)),
        ];
        Interior::new(0, points[0], points, 0., 0., None)
    }

    /// Tiles of a building from (2, 2) to (5, 5): walls (2.5 meters) around, floor inside.
    /// Ground at 1 meter, except at (3, 3) (1.5 meters).
    fn building_tile(w: &WorldConfig, TileXy(Xy(x, y)): TileXy) -> Option<(f32, f32)> {
        let wall = [2, 5].contains(&x) || [2, 5].contains(&y);
        let ground = if (x, y) == (3, 3) { 1.5 } else { 1. };
        let nature = if wall { 2.5 } else { 0. };
        Some((Meters(ground).pixels(w), Meters(nature).pixels(w)))
    }

    #[test]
    fn test_single_floor_volume_is_walls_height() {
        // Given
        let w = world();
        let interior = interior(&w, (2, 2), (5, 5));

        // When
        let volume = InteriorVolume::new(&w, &interior, |xy| building_tile(&w, xy));

        // Then
        assert_eq!(
            volume,
            Some(InteriorVolume {
                ground_min: Meters(1.).pixels(&w),
                ground_max: Meters(1.5).pixels(&w),
                height: Meters(2.5).pixels(&w),
            })
        );
    }

    #[test]
    fn test_floors_volume_is_walls_height_above_last_floor() {
        // Given: 3 floors of 3 meters
        let w = world();
        let interior = interior(&w, (2, 2), (5, 5)).with_floors(3, Meters(3.));

        // When
        let volume = InteriorVolume::new(&w, &interior, |xy| building_tile(&w, xy)).unwrap();

        // Then
        assert_eq!(volume.height, Meters(6. + 2.5).pixels(&w));
    }

    #[test]
    fn test_volume_without_walls_uses_floor_height() {
        // Given
        let w = world();
        let interior = interior(&w, (3, 3), (4, 4)).with_floors(1, Meters(3.2));

        // When
        let volume = InteriorVolume::new(&w, &interior, |_| Some((0., 0.))).unwrap();

        // Then
        assert_eq!(volume.height, Meters(3.2).pixels(&w));
    }

    #[test]
    fn test_volume_without_known_tiles() {
        // Given
        let w = world();
        let interior = interior(&w, (2, 2), (5, 5));

        // When
        let volume = InteriorVolume::new(&w, &interior, |_| None);

        // Then
        assert_eq!(volume, None);
    }

    #[test]
    fn test_volume_transform_does_not_exaggerate_height() {
        // Given
        let volume = InteriorVolume {
            ground_min: 10.,
            ground_max: 12.,
            height: 15.,
        };

        // When
        let transform = volume.transform(3.);

        // Then: from exaggerated lowest ground to real height above exaggerated highest ground
        assert_eq!(transform.translation.z, 30.);
        assert_eq!(transform.translation.z + transform.scale.z, 36. + 15.);
    }

    fn triangles_area(mesh: &VolumeMesh) -> f32 {
        mesh.positions
            .chunks(3)
            .map(|t| {
                let [a, b, c] = [t[0], t[1], t[2]].map(|p| Vec2::new(p[0], p[1]));
                (b - a).perp_dot(c - a) / 2.
            })
            .sum()
    }

    #[test]
    fn test_walls_face_outside() {
        // Given
        let w = world();
        let interior = interior(&w, (2, 2), (5, 5));
        let center = screen_position(&w, WorldVec2::new(20., 20.));

        // When
        let mesh = walls_mesh(&w, &interior);

        // Then: 4 walls of 2 triangles, normals pointing away from the building center
        assert_eq!(mesh.positions.len(), 4 * 6);
        for (p, n) in mesh.positions.iter().zip(&mesh.normals) {
            let to_wall = Vec2::new(p[0], p[1]) - center;
            assert!(to_wall.dot(Vec2::new(n[0], n[1])) > 0.);
        }
        // Triangles winding is consistent with normals
        for (t, n) in mesh.positions.chunks(3).zip(mesh.normals.chunks(3)) {
            let [a, b, c] = [t[0], t[1], t[2]].map(Vec3::from);
            assert!((b - a).cross(c - a).dot(Vec3::from(n[0])) > 0.);
        }
    }

    #[test]
    fn test_roof_in_one_region() {
        // Given
        let w = world();
        let interior = interior(&w, (2, 2), (5, 5));

        // When
        let mesh = roof_mesh(&w, &interior, WorldRegionIndex(0));
        let other = roof_mesh(&w, &interior, WorldRegionIndex(1));

        // Then: whole roof facing up, textured with region 0 background
        assert_eq!(triangles_area(&mesh), 20. * 20.);
        assert!(other.is_empty());
        assert!(mesh.normals.iter().all(|n| *n == [0., 0., 1.]));
        let at_border = |v: f32| [10., 30.].iter().any(|b| (v * 50. - b).abs() < 1e-3);
        assert!(
            mesh.uvs
                .iter()
                .all(|uv| at_border(uv[0]) && at_border(uv[1]))
        );
    }

    #[test]
    fn test_roof_split_between_regions() {
        // Given: tiles 8 to 11 horizontally, so 2 tiles in region 0 and 2 in region 1
        let w = world();
        let interior = interior(&w, (8, 2), (11, 3));

        // When
        let regions = interior_regions(&w, &interior);
        let left = roof_mesh(&w, &interior, WorldRegionIndex(0));
        let right = roof_mesh(&w, &interior, WorldRegionIndex(1));

        // Then
        assert_eq!(regions, vec![WorldRegionIndex(0), WorldRegionIndex(1)]);
        assert!((triangles_area(&left) - 10. * 10.).abs() < 1e-3);
        assert!((triangles_area(&right) - 10. * 10.).abs() < 1e-3);
        // Right part texture starts at left border of region 1 background
        let min_u = right
            .uvs
            .iter()
            .map(|uv| uv[0])
            .fold(f32::INFINITY, f32::min);
        assert!(min_u.abs() < 1e-5);
    }
}
