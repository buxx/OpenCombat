/// Point (x, y) uniformly chosen in disc of `radius` with `u` and `v` in `[0, 1)` (`u` distance
/// from center, `v` orientation)
pub fn in_disc(radius: f32, u: f32, v: f32) -> (f32, f32) {
    let r = radius * u.clamp(0.0, 1.0).sqrt();
    let phi = v.clamp(0.0, 1.0) * std::f32::consts::TAU;
    (r * phi.cos(), r * phi.sin())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn in_disc_center_and_edge() {
        assert_eq!(in_disc(2., 0., 0.3), (0., 0.));
        for v in [0.0, 0.2, 0.5, 0.9] {
            let (x, y) = in_disc(2., 1., v);
            assert!((x.hypot(y) - 2.).abs() < 1e-5);
        }
    }
}
