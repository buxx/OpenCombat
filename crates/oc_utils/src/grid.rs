//! Rectangular windows over 2D grids.
use glam::Vec2;

/// Offsets of the 8 neighbors of a cell (orthogonal first)
pub const NEIGHBORS_8: [(i64, i64); 8] = [
    (1, 0),
    (-1, 0),
    (0, 1),
    (0, -1),
    (1, 1),
    (-1, 1),
    (1, -1),
    (-1, -1),
];

/// Rectangular part of a grid, with local (dense) indexes for its cells.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct GridWindow {
    /// Coordinates of the first (top left) cell
    pub origin: (i64, i64),
    /// Width and height (cells)
    pub size: (i64, i64),
}

impl GridWindow {
    /// Window covering cells from `min` to `max` (cells coordinates, as floats) extended by
    /// `margin` cells and bounded to a grid of `bounds` (width, height) cells. `None` if empty.
    pub fn around(min: Vec2, max: Vec2, margin: f32, bounds: (i64, i64)) -> Option<Self> {
        let x0 = ((min.x - margin).floor() as i64).max(0);
        let y0 = ((min.y - margin).floor() as i64).max(0);
        let x1 = ((max.x + margin).ceil() as i64).min(bounds.0 - 1);
        let y1 = ((max.y + margin).ceil() as i64).min(bounds.1 - 1);
        (x0 <= x1 && y0 <= y1).then_some(Self {
            origin: (x0, y0),
            size: (x1 - x0 + 1, y1 - y0 + 1),
        })
    }

    /// Cells count
    pub fn len(&self) -> usize {
        (self.size.0 * self.size.1) as usize
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// Local index of cell at given (grid) coordinates, `None` if outside of window
    pub fn local(&self, x: i64, y: i64) -> Option<usize> {
        let (lx, ly) = (x - self.origin.0, y - self.origin.1);
        (lx >= 0 && ly >= 0 && lx < self.size.0 && ly < self.size.1)
            .then(|| (ly * self.size.0 + lx) as usize)
    }

    /// Grid coordinates of cell with given local index
    pub fn coordinates(&self, local: usize) -> (i64, i64) {
        let local = local as i64;
        (
            self.origin.0 + local % self.size.0,
            self.origin.1 + local / self.size.0,
        )
    }

    /// Part of this window shared with `other`
    pub fn intersection(&self, other: &Self) -> Option<Self> {
        let x0 = self.origin.0.max(other.origin.0);
        let y0 = self.origin.1.max(other.origin.1);
        let x1 = (self.origin.0 + self.size.0).min(other.origin.0 + other.size.0);
        let y1 = (self.origin.1 + self.size.1).min(other.origin.1 + other.size.1);
        (x0 < x1 && y0 < y1).then_some(Self {
            origin: (x0, y0),
            size: (x1 - x0, y1 - y0),
        })
    }

    /// Grid coordinates of all cells of the window
    pub fn cells(&self) -> impl Iterator<Item = (i64, i64)> + use<> {
        let (origin, size) = (self.origin, self.size);
        (0..size.1).flat_map(move |y| (0..size.0).map(move |x| (origin.0 + x, origin.1 + y)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_around_is_bounded() {
        let window = GridWindow::around(Vec2::new(1.5, 8.5), Vec2::new(3.5, 9.5), 2.0, (10, 10));
        assert_eq!(
            window,
            Some(GridWindow {
                origin: (0, 6),
                size: (7, 4)
            })
        );
    }

    #[test]
    fn test_local_and_coordinates() {
        let window = GridWindow {
            origin: (2, 3),
            size: (4, 2),
        };
        assert_eq!(window.len(), 8);
        assert_eq!(window.local(1, 3), None);
        assert_eq!(window.local(6, 3), None);
        assert_eq!(window.local(3, 4), Some(5));
        assert_eq!(window.coordinates(5), (3, 4));
        assert_eq!(window.cells().count(), 8);
        assert!(window.cells().all(|(x, y)| window.local(x, y).is_some()));
    }

    #[test]
    fn test_intersection() {
        let a = GridWindow {
            origin: (0, 0),
            size: (4, 4),
        };
        let b = GridWindow {
            origin: (2, 3),
            size: (4, 4),
        };
        let c = GridWindow {
            origin: (4, 0),
            size: (1, 1),
        };
        assert_eq!(
            a.intersection(&b),
            Some(GridWindow {
                origin: (2, 3),
                size: (2, 1)
            })
        );
        assert_eq!(a.intersection(&c), None);
    }
}
