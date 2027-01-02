use glam::Vec2;
use oc_individual::order::Order;
use oc_root::geo::WorldVec2;

/// Offset of each squad `positions` from their center (zero for a single squad)
pub fn offsets(positions: &[WorldVec2]) -> Vec<WorldVec2> {
    if positions.is_empty() {
        return vec![];
    }

    let sum = positions
        .iter()
        .fold(Vec2::ZERO, |sum, position| sum + Vec2::from(*position));
    let center = sum / positions.len() as f32;
    let center = WorldVec2::new(center.x, center.y);
    positions
        .iter()
        .map(|position| *position - center)
        .collect()
}

/// `order` with its position shifted by `offset` when it is a move (kept inside world of `size`
/// pixels). Other orders are unchanged.
pub fn shift(order: Order, offset: WorldVec2, size: Vec2) -> Order {
    match order {
        Order::MoveTo(point) => Order::MoveTo(shift_point(point, offset, size)),
        Order::MoveFastTo(point) => Order::MoveFastTo(shift_point(point, offset, size)),
        Order::SneakTo(point) => Order::SneakTo(shift_point(point, offset, size)),
        Order::Idle
        | Order::Defend(_)
        | Order::Hide(_)
        | Order::Engage(_)
        | Order::Suppress(_)
        | Order::Grenade(_)
        | Order::Smoke(_) => order,
    }
}

/// `point` shifted by `offset`, kept inside world of `size` pixels
pub fn shift_point(point: WorldVec2, offset: WorldVec2, size: Vec2) -> WorldVec2 {
    let point = Vec2::from(point) + Vec2::from(offset);
    let max = (size - Vec2::ONE).max(Vec2::ZERO);
    let point = point.clamp(Vec2::ZERO, max);
    WorldVec2::new(point.x, point.y)
}

#[cfg(test)]
mod tests {
    use super::*;

    const SIZE: Vec2 = Vec2::new(1000., 1000.);

    fn p(x: f32, y: f32) -> WorldVec2 {
        WorldVec2::new(x, y)
    }

    #[test]
    fn single_squad_has_no_offset() {
        assert_eq!(offsets(&[p(10., 20.)]), vec![p(0., 0.)]);
        assert!(offsets(&[]).is_empty());
    }

    #[test]
    fn offsets_are_relative_to_squads_center() {
        let offsets = offsets(&[p(100., 100.), p(200., 100.), p(150., 250.)]);
        assert_eq!(offsets, vec![p(-50., -50.), p(50., -50.), p(0., 100.)]);
    }

    #[test]
    fn moves_are_shifted() {
        let offset = p(10., -20.);
        let target = p(500., 500.);
        assert_eq!(
            shift(Order::MoveTo(target), offset, SIZE),
            Order::MoveTo(p(510., 480.))
        );
        assert_eq!(
            shift(Order::MoveFastTo(target), offset, SIZE),
            Order::MoveFastTo(p(510., 480.))
        );
        assert_eq!(
            shift(Order::SneakTo(target), offset, SIZE),
            Order::SneakTo(p(510., 480.))
        );
    }

    #[test]
    fn fires_are_not_shifted() {
        let offset = p(10., -20.);
        let target = p(500., 500.);
        for order in [
            Order::Suppress(target),
            Order::Grenade(target),
            Order::Smoke(target),
            Order::Idle,
        ] {
            assert_eq!(shift(order.clone(), offset, SIZE), order);
        }
    }

    #[test]
    fn shifted_moves_stay_inside_world() {
        assert_eq!(
            shift(Order::MoveTo(p(5., 995.)), p(-50., 50.), SIZE),
            Order::MoveTo(p(0., 999.))
        );
    }
}
