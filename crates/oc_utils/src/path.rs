//! Generic path finding algorithms on graphs with dense node indexes.
use std::cmp::Reverse;
use std::collections::BinaryHeap;

/// A* from `start` to `goal` on a graph of `nodes` nodes (indexes `0..nodes`).
///
/// - `neighbors(node, out)` pushes reachable neighbors of `node` with the step cost in `out`
/// - `heuristic(node)` must not overestimate the remaining cost to `goal`
///
/// Costs must be positive. Return nodes from `start` to `goal`, `None` if goal is unreachable.
pub fn astar(
    nodes: usize,
    start: usize,
    goal: usize,
    mut neighbors: impl FnMut(usize, &mut Vec<(usize, f32)>),
    heuristic: impl Fn(usize) -> f32,
) -> Option<Vec<usize>> {
    let mut costs = vec![f32::INFINITY; nodes];
    let mut came = vec![usize::MAX; nodes];
    let mut closed = vec![false; nodes];
    // Positive floats order is the same than their bits order
    let mut open = BinaryHeap::new();
    let mut buffer = Vec::with_capacity(8);
    costs[start] = 0.0;
    open.push(Reverse((heuristic(start).to_bits(), start)));

    while let Some(Reverse((_, current))) = open.pop() {
        if current == goal {
            return Some(backtrack(&came, start, goal));
        }
        if std::mem::replace(&mut closed[current], true) {
            continue;
        }

        buffer.clear();
        neighbors(current, &mut buffer);
        for &(neighbor, step) in &buffer {
            let cost = costs[current] + step;
            if !closed[neighbor] && cost < costs[neighbor] {
                costs[neighbor] = cost;
                came[neighbor] = current;
                open.push(Reverse(((cost + heuristic(neighbor)).to_bits(), neighbor)));
            }
        }
    }

    None
}

fn backtrack(came: &[usize], start: usize, goal: usize) -> Vec<usize> {
    let mut nodes = vec![goal];
    let mut cursor = goal;
    while cursor != start {
        cursor = came[cursor];
        nodes.push(cursor);
    }
    nodes.reverse();
    nodes
}

/// Simplify a path of `len` points by skipping points: from each kept point, the next kept point
/// is the farthest one reachable by `shortcut(from, to)` (tested first on the last point, then
/// point by point until the first refused). Return indexes of kept points (first and last
/// included).
pub fn string_pull(len: usize, mut shortcut: impl FnMut(usize, usize) -> bool) -> Vec<usize> {
    let Some(last) = len.checked_sub(1) else {
        return vec![];
    };

    let mut kept = vec![0];
    let mut anchor = 0;
    while anchor < last {
        let next = match anchor + 1 < last && shortcut(anchor, last) {
            true => last,
            false => ((anchor + 2)..last)
                .take_while(|candidate| shortcut(anchor, *candidate))
                .last()
                .unwrap_or(anchor + 1),
        };
        kept.push(next);
        anchor = next;
    }

    kept
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Line graph 0 - 1 - 2 - 3 - 4, with a costly 2 and a shortcut 1 -> 3
    fn neighbors(node: usize, out: &mut Vec<(usize, f32)>) {
        let cost = |n: usize| if n == 2 { 10.0 } else { 1.0 };
        if node > 0 {
            out.push((node - 1, cost(node - 1)));
        }
        if node < 4 {
            out.push((node + 1, cost(node + 1)));
        }
        if node == 1 {
            out.push((3, 3.0));
        }
    }

    #[test]
    fn test_astar_cheapest() {
        assert_eq!(astar(5, 0, 4, neighbors, |_| 0.0), Some(vec![0, 1, 3, 4]));
    }

    #[test]
    fn test_astar_unreachable() {
        let isolated = |_: usize, _: &mut Vec<(usize, f32)>| {};
        assert_eq!(astar(5, 0, 4, isolated, |_| 0.0), None);
        assert_eq!(astar(5, 2, 2, isolated, |_| 0.0), Some(vec![2]));
    }

    #[test]
    fn test_string_pull() {
        assert_eq!(string_pull(0, |_, _| true), Vec::<usize>::new());
        assert_eq!(string_pull(1, |_, _| true), vec![0]);
        assert_eq!(string_pull(5, |_, _| true), vec![0, 4]);
        assert_eq!(string_pull(5, |_, _| false), vec![0, 1, 2, 3, 4]);
        // Shortcuts only over 2 points
        assert_eq!(string_pull(5, |a, b| b - a <= 2), vec![0, 2, 4]);
    }
}
