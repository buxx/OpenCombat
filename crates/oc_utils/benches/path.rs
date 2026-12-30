use gungraun::prelude::*;
use oc_utils::path::{astar, string_pull};
use std::hint::black_box;

const SIZE: usize = 64;

/// Blocked cells of a `SIZE`x`SIZE` grid
struct Grid(Vec<bool>);

impl Grid {
    fn index(x: usize, y: usize) -> usize {
        y * SIZE + x
    }

    /// 8-connectivity neighbors (diagonal cost sqrt(2)), no corner cutting
    fn neighbors(&self, node: usize, out: &mut Vec<(usize, f32)>) {
        let (x, y) = ((node % SIZE) as i64, (node / SIZE) as i64);
        let free = |x: i64, y: i64| {
            x >= 0
                && y >= 0
                && x < SIZE as i64
                && y < SIZE as i64
                && !self.0[Self::index(x as usize, y as usize)]
        };
        for (dx, dy) in [
            (-1, -1),
            (0, -1),
            (1, -1),
            (-1, 0),
            (1, 0),
            (-1, 1),
            (0, 1),
            (1, 1),
        ] {
            let (nx, ny) = (x + dx, y + dy);
            let diagonal = dx != 0 && dy != 0;
            if free(nx, ny) && (!diagonal || (free(x + dx, y) && free(x, y + dy))) {
                let cost = if diagonal {
                    std::f32::consts::SQRT_2
                } else {
                    1.
                };
                out.push((Self::index(nx as usize, ny as usize), cost));
            }
        }
    }

    /// Octile distance to `goal`
    fn heuristic(node: usize, goal: usize) -> f32 {
        let dx = (node % SIZE).abs_diff(goal % SIZE) as f32;
        let dy = (node / SIZE).abs_diff(goal / SIZE) as f32;
        dx.max(dy) + (std::f32::consts::SQRT_2 - 1.) * dx.min(dy)
    }
}

fn open() -> Grid {
    Grid(vec![false; SIZE * SIZE])
}

/// Vertical walls every 8 columns, with a gap alternately at top and bottom: the path snakes
/// across the whole grid
fn snake() -> Grid {
    Grid(
        (0..SIZE * SIZE)
            .map(|i| {
                let (x, y) = (i % SIZE, i / SIZE);
                let gap = if (x / 8) % 2 == 0 {
                    y < 2
                } else {
                    y >= SIZE - 2
                };
                x % 8 == 7 && !gap
            })
            .collect(),
    )
}

/// A closed wall on the middle column: the whole left half is explored before giving up
fn closed() -> Grid {
    Grid((0..SIZE * SIZE).map(|i| i % SIZE == SIZE / 2).collect())
}

#[library_benchmark]
#[bench::open(setup = open)]
#[bench::snake(setup = snake)]
#[bench::unreachable(setup = closed)]
fn bench_astar(grid: Grid) -> Option<Vec<usize>> {
    let (start, goal) = (0, Grid::index(SIZE - 1, SIZE - 1));
    black_box(astar(
        SIZE * SIZE,
        black_box(start),
        black_box(goal),
        |node, out| grid.neighbors(node, out),
        |node| Grid::heuristic(node, goal),
    ))
}

// Pull a path of 1000 points where shortcuts are allowed over at most `reach` points
#[library_benchmark]
#[bench::straight(1000)]
#[bench::reach_16(16)]
#[bench::reach_1(1)]
fn bench_string_pull(reach: usize) -> Vec<usize> {
    black_box(string_pull(black_box(1000), |a, b| b - a <= reach))
}

library_benchmark_group!(
    name = bench_path_group,
    benchmarks = [bench_astar, bench_string_pull]
);

main!(library_benchmark_groups = bench_path_group);
