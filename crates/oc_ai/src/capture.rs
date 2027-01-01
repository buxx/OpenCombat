//! Choose flags to capture: squads are spread over flags not controlled by the side (neutral,
//! enemy or contested ones) instead of all going to the nearest one. For a contested flag, squads
//! go to the nearest enemy inside it (AI cheats: these enemies may not be seen). Squads sent to the
//! same flag are spread aside (see [`spread`]).
use oc_individual::order::Order;
use oc_root::{geo::WorldVec2, physics::Meters};

use crate::{
    combat::SQUAD_SPACING,
    perception::{FlagView, Perception, SquadView},
};

/// Extra cost (meters) of a flag for each squad already sent to it
pub const SPREAD_PENALTY: Meters = Meters(150.0);
/// Cost reduction (meters) of the flag a squad is already going to (avoid target changes)
pub const KEEP_BONUS: Meters = Meters(50.0);

/// Destination to capture a flag for each given squad (same order), None if all flags are
/// controlled. Each squad takes the cheapest flag (see [`cost`]), given squads sent before it.
pub fn targets(perception: &Perception, squads: &[&SquadView]) -> Vec<Option<WorldVec2>> {
    let flags = flags_to_capture(perception);
    let mut sent = vec![0usize; flags.len()];

    squads
        .iter()
        .map(|squad| {
            // Computed once by squad: cost is evaluated for each flag
            let going = going_to(perception, &flags, squad);
            let best = (0..flags.len())
                .map(|i| (i, cost(perception, &flags, squad, going, i, sent[i])))
                .min_by(|(_, a), (_, b)| a.total_cmp(b))
                .map(|(i, _)| i)?;
            let rank = sent[best];
            sent[best] += 1;
            let destination = destination(perception, squad, flags[best]);
            Some(spread(perception, squad, destination, rank))
        })
        .collect()
}

/// Destination of the `rank`-th squad sent to the same `destination`: shifted aside (alternately
/// left and right of the approach) by [`SQUAD_SPACING`] for each previous squad, so squads don't
/// converge on the same point
fn spread(
    perception: &Perception,
    squad: &SquadView,
    destination: WorldVec2,
    rank: usize,
) -> WorldVec2 {
    if rank == 0 {
        return destination;
    }
    let to = glam::Vec2::from(destination);
    let approach = (to - glam::Vec2::from(squad.position)).normalize_or_zero();
    let side = if rank % 2 == 1 { 1.0 } else { -1.0 };
    let shift = perception.pixels(rank.div_ceil(2) as f32 * SQUAD_SPACING) * side;
    let p = to + approach.perp() * shift;
    WorldVec2::new(p.x, p.y)
}

/// Flags not controlled by the side
fn flags_to_capture<'p>(perception: &'p Perception) -> Vec<&'p FlagView> {
    perception
        .flags
        .iter()
        .filter(|f| !f.controlled_by(perception.side))
        .collect()
}

/// Where squad must go to capture flag: nearest enemy inside it when contested, else its center
fn destination(perception: &Perception, squad: &SquadView, flag: &FlagView) -> WorldVec2 {
    if !flag.contested() {
        return flag.center;
    }

    perception
        .nearest(squad.position, flag.enemies.iter().copied(), |p| *p)
        .unwrap_or(flag.center)
}

/// Cost for squad to capture `flags[i]`, already targeted by `sent` squads: distance,
/// plus [`SPREAD_PENALTY`] by sent squad, minus [`KEEP_BONUS`] if squad already goes there
/// (`going`, see [`going_to`])
fn cost(
    perception: &Perception,
    flags: &[&FlagView],
    squad: &SquadView,
    going: Option<usize>,
    i: usize,
    sent: usize,
) -> Meters {
    let mut cost =
        perception.meters(squad.position, flags[i].center) + SPREAD_PENALTY * sent as f32;
    if going == Some(i) {
        cost -= KEEP_BONUS;
    }
    cost
}

/// Index of the flag (in `flags`) squad currently moves to: the nearest one of its move
/// destination
fn going_to(perception: &Perception, flags: &[&FlagView], squad: &SquadView) -> Option<usize> {
    let Some(Order::MoveTo(destination)) = squad.orders.first() else {
        return None;
    };

    perception.nearest(*destination, 0..flags.len(), |i| flags[*i].center)
}
