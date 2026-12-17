//! Anti-tank squads hunt known enemy tanks (shared by AIs). Such a squad is precious, and must be
//! near the tank to fire on it: it never approaches it exposed.
//!
//! - A gunner can fire on a tank: engage it
//! - Else the nearest anti-tank squad of each known tank (within [`HUNT_DISTANCE`]) goes to a
//!   position from which it can fire, by a way out of enemies view (see [`Stalk`])
//! - Without such a way: take cover nearby and hide, waiting for the tank to come or to move
//! - When the tank is not known anymore: a squad on its way goes on to its firing position
//!
//! A squad under fire or near enemy infantry fights like other squads (see [`crate::combat`]).
use oc_individual::{IndividualIndex, order::Order};
use oc_root::{geo::WorldVec2, physics::Meters};
use oc_utils::d2::Direction;
use oc_vehicle::VehicleIndex;

use crate::{
    combat,
    perception::{AntiTank, EnemyView, Perception, SquadView, Stalk, StalkStep},
};

/// Distance (meters) under which a squad is sent to a known tank
pub const HUNT_DISTANCE: Meters = Meters(300.0);
/// Distance (meters) of enemy infantry under which a squad fights it instead of hunting
pub const INFANTRY_DISTANCE: Meters = Meters(40.0);
/// Distance (meters) from a step of its way under which a squad has reached it
const REACHED_DISTANCE: Meters = Meters(10.0);
/// Cost reduction (meters) of the squad already hunting a tank (avoid to change of hunter)
const KEEP_BONUS: Meters = Meters(50.0);

/// Known enemy vehicle
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Tank {
    pub vehicle: VehicleIndex,
    /// Known crew member
    pub crew: IndividualIndex,
    pub position: WorldVec2,
}

/// Enemy vehicles known by the side (seen, or remembered at their last seen position)
pub fn tanks(perception: &Perception) -> Vec<Tank> {
    let mut tanks: Vec<Tank> = vec![];
    for enemy in &perception.enemies {
        if let Some(vehicle) = enemy.vehicle
            && tanks.iter().all(|t| t.vehicle != vehicle)
        {
            tanks.push(Tank {
                vehicle,
                crew: enemy.index,
                position: enemy.position,
            });
        }
    }
    tanks
}

/// Squads, among given ones, concerned by a tank with their orders
pub fn orders<'a>(
    perception: &Perception,
    squads: &[&'a SquadView],
) -> Vec<(&'a SquadView, Vec<Order>)> {
    let (firing, free): (Vec<_>, Vec<_>) = squads
        .iter()
        .filter_map(|squad| Some((*squad, squad.anti_tank.as_ref()?)))
        .partition(|(_, anti_tank)| !anti_tank.targets.is_empty());

    let engage = firing.into_iter().filter_map(|(squad, anti_tank)| {
        crate::instrument(perception, squad, "tank_engage");
        Some((squad, vec![engage_order(squad, anti_tank)?]))
    });
    let hunters = hunters(perception, &free);
    let hunting = |squad: &SquadView| hunters.iter().any(|(s, _)| s.index == squad.index);
    // Tank not known anymore: go see where it was
    let searching = free
        .iter()
        .map(|(squad, _)| *squad)
        .filter(|squad| !hunting(squad) && available(perception, squad))
        .filter(|squad| stalking(squad).is_some_and(|moves| !moves.is_empty()))
        .map(|squad| (squad, squad.orders.clone()));
    let hunt = hunters
        .iter()
        .map(|(squad, tank)| (*squad, hunt_orders(perception, squad, tank)));
    engage.chain(hunt).chain(searching).collect()
}

/// Engage a target of the squad gunners (the current one while possible)
fn engage_order(squad: &SquadView, anti_tank: &AntiTank) -> Option<Order> {
    let current = match squad.orders.first() {
        Some(Order::Engage(target)) => anti_tank.targets.iter().find(|t| *t == target),
        _ => None,
    };
    current
        .or(anti_tank.targets.first())
        .map(|target| Order::Engage(*target))
}

/// Squad sent to each known tank: the nearest available one, nearest pairs first (a squad hunts
/// one tank, and a tank is hunted by one squad)
fn hunters<'a>(
    perception: &Perception,
    squads: &[(&'a SquadView, &AntiTank)],
) -> Vec<(&'a SquadView, Tank)> {
    let mut pairs: Vec<(Meters, &SquadView, Tank)> = tanks(perception)
        .into_iter()
        .flat_map(|tank| squads.iter().map(move |(squad, at)| (*squad, *at, tank)))
        .filter(|(squad, _, _)| available(perception, squad))
        .filter_map(|(squad, anti_tank, tank)| {
            let distance = perception.meters(squad.position, tank.position);
            let bonus = match hunting(perception, squad, anti_tank, &tank) {
                true => KEEP_BONUS,
                false => Meters::ZERO,
            };
            (distance <= HUNT_DISTANCE).then_some((distance - bonus, squad, tank))
        })
        .collect();
    pairs.sort_by(|(a, _, _), (b, _, _)| a.total_cmp(b));

    let mut hunters: Vec<(&SquadView, Tank)> = vec![];
    for (_, squad, tank) in pairs {
        let taken =
            |(s, t): &(&SquadView, Tank)| s.index == squad.index || t.vehicle == tank.vehicle;
        if !hunters.iter().any(taken) {
            hunters.push((squad, tank));
        }
    }
    hunters
}

/// True if squad can hunt: on foot, not under fire and no enemy infantry near it
fn available(perception: &Perception, squad: &SquadView) -> bool {
    let near = |e: &EnemyView| {
        e.vehicle.is_none() && perception.meters(squad.position, e.position) <= INFANTRY_DISTANCE
    };
    !squad.vehicle && !squad.under_fire && !perception.enemies.iter().any(near)
}

/// True if squad is going to a position in range of `tank`
fn hunting(perception: &Perception, squad: &SquadView, anti_tank: &AntiTank, tank: &Tank) -> bool {
    stalking(squad)
        .and_then(|moves| moves.last().and_then(Order::position))
        .is_some_and(|p| perception.meters(p, tank.position) <= anti_tank.range)
}

/// Orders of squad sent to `tank`: go to a firing position out of enemies view, else wait hidden
fn hunt_orders(perception: &Perception, squad: &SquadView, tank: &Tank) -> Vec<Order> {
    let stalk = perception.stalks.get((squad.index, tank.vehicle));
    match stalk.and_then(Option::as_ref) {
        // Ways are rarely searched: tank can have left the range of the firing position
        Some(stalk) if reaches(perception, squad, stalk, tank) => {
            crate::instrument(perception, squad, "tank_stalk");
            stalk_orders(perception, squad, tank, stalk)
        }
        _ => {
            crate::instrument(perception, squad, "tank_wait");
            wait_orders(perception, squad, tank)
        }
    }
}

/// True if `tank` is in weapon range from the end of `stalk`
fn reaches(perception: &Perception, squad: &SquadView, stalk: &Stalk, tank: &Tank) -> bool {
    let (Some(anti_tank), Some(end)) = (&squad.anti_tank, stalk.0.last()) else {
        return false;
    };
    perception.meters(end.position, tank.position) <= anti_tank.range
}

/// Follow `stalk` then hide facing the tank. Squad already following it keeps its orders, an
/// interrupted one resumes from the step it is near.
fn stalk_orders(
    perception: &Perception,
    squad: &SquadView,
    tank: &Tank,
    stalk: &Stalk,
) -> Vec<Order> {
    let moves: Vec<Order> = stalk
        .0
        .iter()
        .map(|step| match step.sneak {
            true => Order::SneakTo(step.position),
            false => Order::MoveTo(step.position),
        })
        .collect();
    let end = stalk.0.last().map_or(squad.position, |s| s.position);

    let following = stalking(squad).is_some_and(|current| match current.is_empty() {
        true => perception.meters(squad.position, end) <= REACHED_DISTANCE,
        false => moves.ends_with(current),
    });
    match following {
        true => squad.orders.clone(),
        false => {
            let near =
                |s: &StalkStep| perception.meters(squad.position, s.position) <= REACHED_DISTANCE;
            let resume = stalk.0.iter().rposition(near).unwrap_or(0);
            [&moves[resume..], &[hide(end, tank)]].concat()
        }
    }
}

/// Remaining moves of a squad going to hide somewhere (empty when hidden), None if it is not
fn stalking(squad: &SquadView) -> Option<&[Order]> {
    match squad.orders.split_last() {
        Some((Order::Hide(_), moves)) => Some(moves),
        _ => None,
    }
}

/// Hide facing the tank, in the best cover nearby. Squad already hiding (or going to) keeps its
/// orders.
fn wait_orders(perception: &Perception, squad: &SquadView, tank: &Tank) -> Vec<Order> {
    if stalking(squad).is_some_and(|moves| moves.len() <= 1) {
        return squad.orders.clone();
    }
    combat::cover_orders(perception, squad, tank.position)
        .into_iter()
        .map(|order| match order {
            Order::Defend(direction) => Order::Hide(direction),
            order => order,
        })
        .collect()
}

fn hide(from: WorldVec2, tank: &Tank) -> Order {
    Order::Hide(Direction::from_points2d(from.into(), tank.position.into()))
}

#[cfg(test)]
mod tests {
    use oc_individual::squad::SquadIndex;
    use oc_root::{battle::BattlePhase, side::Side};
    use rstest::rstest;

    use super::*;
    use crate::{
        Command, Commander, Lazy, Offensive,
        perception::FlagView,
        ratio::{BattleProgress, Morale},
    };
    use oc_world::flag::Ownership;

    const CREW: IndividualIndex = IndividualIndex(7);
    const VEHICLE: VehicleIndex = VehicleIndex(0);

    fn p(x: f32, y: f32) -> WorldVec2 {
        WorldVec2::new(x, y)
    }

    fn squad(index: u64, x: f32, range: Option<f32>) -> SquadView {
        SquadView {
            index: SquadIndex(index),
            position: p(x, 0.),
            actives: 2,
            orders: vec![],
            placed: false,
            under_fire: false,
            smokes: 0,
            vehicle: false,
            members: 2,
            in_trench: false,
            anti_tank: range.map(|range| AntiTank {
                range: Meters(range),
                targets: vec![],
            }),
        }
    }

    fn enemy(index: IndividualIndex, x: f32, vehicle: Option<VehicleIndex>) -> EnemyView {
        EnemyView {
            index,
            position: p(x, 0.),
            seen_by: vec![],
            vehicle,
        }
    }

    /// Tank at x=200, a flag to capture beyond it
    fn perception(squads: Vec<SquadView>) -> Perception<'static> {
        Perception {
            side: Side::A,
            pixels_per_meter: 1.0,
            phase: BattlePhase::Fight,
            squads,
            enemies: vec![enemy(CREW, 200., Some(VEHICLE))],
            flags: vec![FlagView {
                center: p(1000., 0.),
                ownership: Ownership::B,
                enemies: vec![],
            }],
            supports: vec![],
            progress: BattleProgress::ZERO,
            morale: Morale::FULL,
            enemy_spawns: vec![],
            candidates: vec![],
            covers: vec![],
            lazy_covers: Default::default(),
            stalks: Default::default(),
        }
    }

    fn step(x: f32, y: f32, sneak: bool) -> StalkStep {
        StalkStep {
            position: p(x, y),
            sneak,
        }
    }

    /// Way by the side for squads 0 and 1
    fn with_stalk(perception: Perception<'static>) -> Perception<'static> {
        let keys = [0, 1].map(|i| (SquadIndex(i), VEHICLE));
        perception.with_stalks(Lazy::new(keys, |_| {
            Some(Stalk(vec![step(50., 80., false), step(120., 40., true)]))
        }))
    }

    fn orders_of(perception: &Perception, index: u64) -> Option<Vec<Order>> {
        Offensive::default()
            .tick(perception)
            .into_iter()
            .find_map(|command| match command {
                Command::SetOrders(squad, orders) if squad.0 == index => Some(orders),
                _ => None,
            })
    }

    #[test]
    fn anti_tank_squad_stalks_the_tank_then_hides() {
        let perception = with_stalk(perception(vec![squad(0, 0., Some(100.))]));

        let orders = orders_of(&perception, 0).expect("Squad must have orders");

        assert_eq!(
            orders[..2],
            [Order::MoveTo(p(50., 80.)), Order::SneakTo(p(120., 40.))]
        );
        assert!(matches!(orders[2..], [Order::Hide(_)]));
    }

    #[test]
    fn stalking_squad_keeps_its_orders() {
        let mut perception = with_stalk(perception(vec![squad(0, 0., Some(100.))]));
        let mut orders = orders_of(&perception, 0).expect("Squad must have orders");

        while !orders.is_empty() {
            perception.squads[0].orders = orders.clone();
            if orders.len() == 1 {
                perception.squads[0].position = p(120., 40.);
            }
            assert_eq!(orders_of(&perception, 0), None, "orders: {orders:?}");
            orders.remove(0);
        }
    }

    #[test]
    fn stalking_squad_goes_on_when_tank_is_lost() {
        let mut perception = with_stalk(perception(vec![squad(0, 0., Some(100.))]));
        perception.squads[0].orders = orders_of(&perception, 0).expect("Squad must have orders");
        perception.enemies.clear();

        assert_eq!(orders_of(&perception, 0), None);

        // Firing position reached, no tank: back to capture
        perception.squads[0].orders.drain(..2);
        assert_eq!(
            orders_of(&perception, 0),
            Some(vec![Order::MoveTo(p(1000., 0.))])
        );
    }

    #[test]
    fn interrupted_squad_resumes_from_the_near_step() {
        let mut perception = with_stalk(perception(vec![squad(0, 0., Some(100.))]));
        perception.squads[0].position = p(52., 82.);
        assert_eq!(
            orders_of(&perception, 0).expect("Squad must move")[0],
            Order::MoveTo(p(50., 80.))
        );

        perception.squads[0].position = p(118., 42.);
        assert_eq!(
            orders_of(&perception, 0).expect("Squad must move")[0],
            Order::SneakTo(p(120., 40.))
        );
    }

    #[test]
    fn no_approach_when_tank_left_the_firing_position_range() {
        let mut perception = with_stalk(perception(vec![squad(0, 0., Some(100.))]));
        perception.enemies[0].position = p(240., 0.);

        let orders = orders_of(&perception, 0).expect("Squad must have orders");

        assert!(matches!(orders[..], [Order::Hide(_)]), "{orders:?}");
    }

    #[test]
    fn no_hidden_way_means_no_approach() {
        let perception = perception(vec![squad(0, 0., Some(100.))]);

        let orders = orders_of(&perception, 0).expect("Squad must have orders");

        assert!(matches!(orders[..], [Order::Hide(_)]), "{orders:?}");
    }

    #[test]
    fn hidden_squad_leaves_when_a_way_appears() {
        let mut perception = perception(vec![squad(0, 0., Some(100.))]);
        perception.squads[0].orders = orders_of(&perception, 0).expect("Squad must have orders");
        assert_eq!(orders_of(&perception, 0), None);

        let orders = orders_of(&with_stalk(perception), 0);

        assert_eq!(
            orders.expect("Squad must move")[0],
            Order::MoveTo(p(50., 80.))
        );
    }

    #[test]
    fn engage_tank_when_a_gunner_can_fire() {
        let mut perception = with_stalk(perception(vec![squad(0, 120., Some(100.))]));
        perception.squads[0].under_fire = true;
        perception.squads[0].anti_tank.as_mut().unwrap().targets = vec![CREW];

        assert_eq!(orders_of(&perception, 0), Some(vec![Order::Engage(CREW)]));
    }

    #[test]
    fn one_hunter_by_tank() {
        let squads = vec![
            squad(0, 0., Some(100.)),
            squad(1, 20., Some(100.)),
            squad(2, 30., None),
        ];
        let perception = with_stalk(perception(squads));
        let squads: Vec<&SquadView> = perception.squads.iter().collect();

        let hunters: Vec<u64> = orders(&perception, &squads)
            .iter()
            .map(|(squad, _)| squad.index.0)
            .collect();

        // Nearest anti-tank squad
        assert_eq!(hunters, vec![1]);
    }

    #[rstest]
    #[case::nothing(|_: &mut Perception| {}, true)]
    #[case::under_fire(|p: &mut Perception| p.squads[0].under_fire = true, false)]
    #[case::in_vehicle(|p: &mut Perception| p.squads[0].vehicle = true, false)]
    #[case::near_infantry(
        |p: &mut Perception| p.enemies.push(enemy(IndividualIndex(8), 20., None)),
        false
    )]
    #[case::far_infantry(
        |p: &mut Perception| p.enemies.push(enemy(IndividualIndex(8), 90., None)),
        true
    )]
    #[case::far_tank(|p: &mut Perception| p.enemies[0].position.x = 400., false)]
    fn squad_available(#[case] change: fn(&mut Perception), #[case] hunts: bool) {
        let mut perception = with_stalk(perception(vec![squad(0, 0., Some(100.))]));
        change(&mut perception);
        let squads: Vec<&SquadView> = perception.squads.iter().collect();

        assert_eq!(!orders(&perception, &squads).is_empty(), hunts);
    }
}
