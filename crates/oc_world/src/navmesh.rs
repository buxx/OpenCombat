use oc_geo::tile::{TileXy, WorldTileIndex};
use oc_mod::Mod;
use oc_root::{WcfgFrom, WorldConfig};
use oc_utils::d2::Xy;
use oc_utils::index::AtIndex;
use polyanya::*;

// function built by AI (claude), then modified by myself
pub fn navmesh(w: &WorldConfig, grid: &[bool]) -> Mesh {
    // 1. Define the outer boundary (the full walkable world)
    //    Points go counter-clockwise around the perimeter.
    let width = w.world_width_pixels() as f32;
    let cols = w.world_width();
    let height = w.world_height_pixels() as f32;
    let rows = w.world_height();
    let tile_size = w.geo_pixels_per_tile() as f32;

    let mut triangulation = Triangulation::from_outer_edges(&[
        [0.0, 0.0].into(),
        [width, 0.0].into(),
        [width, height].into(),
        [0.0, height].into(),
    ]);

    // FIXME: values in config (copied from crates/oc_world/src/navmesh.rs)
    // Keeps the path center at least 2.5px away from any wall edge
    triangulation.set_agent_radius(2.5);
    // For tile walls, rounded corners aren't needed — fewer segments = faster
    triangulation.set_agent_radius_segments(1);
    // merge nearly-collinear points, epsilon in pixels²
    triangulation.simplify(0.1);

    // 2. Add blocked tiles as rectangular obstacles. Adjacent blocked tiles are merged in
    //    rectangles first: far fewer obstacles to triangulate than one by tile.
    //    Points must be in clockwise order for obstacles.
    for (col, row, cols_count, rows_count) in blocked_rectangles(w, grid, cols, rows) {
        let x = col as f32 * tile_size;
        let y = row as f32 * tile_size;
        let (width, height) = (cols_count as f32 * tile_size, rows_count as f32 * tile_size);

        triangulation.add_obstacle([
            [x, y].into(),
            [x, y + height].into(),
            [x + width, y + height].into(),
            [x + width, y].into(),
        ]);
    }

    // 3. Convert triangulation → Mesh, merge + bake for efficiency
    let mut mesh = triangulation.as_navmesh();
    mesh.merge_polygons(); // collapses triangles into bigger convex polygons
    mesh.bake(); // builds internal spatial index for fast queries

    mesh
}

pub trait Walls {
    fn as_walls(&self, mod_: &Mod) -> Vec<bool>;
}

/// Cover blocked tiles of `grid` with rectangles `(col, row, cols_count, rows_count)`:
/// horizontal runs of blocked tiles, merged with identical runs of following rows.
fn blocked_rectangles(
    w: &WorldConfig,
    grid: &[bool],
    cols: u64,
    rows: u64,
) -> Vec<(u64, u64, u64, u64)> {
    let blocked = |col, row| *grid.at(WorldTileIndex::from_(TileXy(Xy(col, row)), w));

    let mut rectangles: Vec<(u64, u64, u64, u64)> = vec![];
    // Rectangles (index in `rectangles`) still extensible downward, by their first col
    let mut open: Vec<usize> = vec![];
    for row in 0..rows {
        let mut still_open = vec![];
        let mut col = 0;
        while col < cols {
            if !blocked(col, row) {
                col += 1;
                continue;
            }
            let start = col;
            while col < cols && blocked(col, row) {
                col += 1;
            }
            let count = col - start;

            let above = open.iter().copied().find(|k| {
                let (c, r, n, h) = rectangles[*k];
                c == start && n == count && r + h == row
            });
            match above {
                Some(k) => {
                    rectangles[k].3 += 1;
                    still_open.push(k);
                }
                None => {
                    rectangles.push((start, row, count, 1));
                    still_open.push(rectangles.len() - 1);
                }
            }
        }
        open = still_open;
    }

    rectangles
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Grid of `w` with walls at given tiles
    fn grid(w: &WorldConfig, walls: &[(u64, u64)]) -> Vec<bool> {
        let mut grid = vec![false; w.tiles_count() as usize];
        for &(x, y) in walls {
            let i = WorldTileIndex::from_(TileXy(Xy(x, y)), w);
            grid[i.0 as usize] = true;
        }
        grid
    }

    #[test]
    fn blocked_rectangles_taller_than_wide_includes_bottom_rows() {
        // Given
        let w = WorldConfig::new(4, 10);
        let grid = grid(&w, &[(1, 8), (3, 9)]);

        // When
        let rectangles = blocked_rectangles(&w, &grid, w.world_width(), w.world_height());

        // Then
        assert_eq!(rectangles, vec![(1, 8, 1, 1), (3, 9, 1, 1)]);
    }

    #[test]
    fn blocked_rectangles_wider_than_tall_stays_in_grid() {
        // Given
        let w = WorldConfig::new(10, 4);
        let grid = grid(&w, &[(9, 2), (9, 3)]);

        // When
        let rectangles = blocked_rectangles(&w, &grid, w.world_width(), w.world_height());

        // Then
        assert_eq!(rectangles, vec![(9, 2, 1, 2)]);
    }

    #[test]
    fn navmesh_taller_than_wide_excludes_bottom_walls() {
        // Given: 3x3 walls block far below world width
        let w = WorldConfig::new(10, 30).with_geo_pixels_per_tile(5);
        let walls: Vec<(u64, u64)> = (20..23).flat_map(|y| (4..7).map(move |x| (x, y))).collect();
        let grid = grid(&w, &walls);

        // When
        let mesh = navmesh(&w, &grid);

        // Then: wall center (tile 5,21) out of mesh, free tile (5,5) in mesh
        assert!(!mesh.point_in_mesh((27.5_f32, 107.5_f32)));
        assert!(mesh.point_in_mesh((27.5_f32, 27.5_f32)));
    }

    #[test]
    fn navmesh_wider_than_tall_excludes_walls() {
        // Given
        let w = WorldConfig::new(30, 10).with_geo_pixels_per_tile(5);
        let walls: Vec<(u64, u64)> = (4..7).flat_map(|y| (24..27).map(move |x| (x, y))).collect();
        let grid = grid(&w, &walls);

        // When
        let mesh = navmesh(&w, &grid);

        // Then: wall center (tile 25,5) out of mesh, free tile (5,5) in mesh
        assert!(!mesh.point_in_mesh((127.5_f32, 27.5_f32)));
        assert!(mesh.point_in_mesh((27.5_f32, 27.5_f32)));
    }
}
