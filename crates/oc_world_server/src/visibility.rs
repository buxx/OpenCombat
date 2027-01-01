use derive_more::Constructor;
use oc_geo::tile::{TileXy, WorldTileIndex};
use oc_individual::{BodyGesture, Individual, IndividualIndex, behavior::Behavior};
use oc_lov::Modifier;
use oc_root::side::{BySide, Side};
use oc_root::{
    WcfgFrom, WorldConfig,
    opacity::{CumulatedOpacity, FireOpacity},
};
use oc_utils::{d2::Xy, polygon::Polygon};
use oc_vehicle::VehicleIndex;
use oc_world::{World, visibility::Visibility};
use rayon::iter::{IntoParallelRefIterator, ParallelIterator};

use crate::index::Indexes;

#[derive(Constructor)]
pub struct Processor<'a> {
    world: &'a World,
    index: &'a Indexes,
}

impl<'a> Processor<'a> {
    /// Visibilities of all opposite sides pairs
    #[cfg(any(test, feature = "bench"))]
    pub fn compute(&self) -> Vec<(IndividualIndex, IndividualIndex, Visibility)> {
        let cache = self.tick_cache();
        let a = self.index.side_individuals(Side::A);
        let b = self.index.side_individuals(Side::B);
        let mut visibilities = self.compute_individuals_for(a, b, &cache);
        visibilities.extend(self.compute_individuals_for(b, a, &cache));
        visibilities
    }

    /// Inputs shared by all pairs of a visibility tick, computed once
    pub fn tick_cache(&self) -> VisibilityTickCache {
        perf_section!(VisibilityTickCache);
        let occupied =
            BySide::from_fn(|side| self.occupied_interiors(self.index.side_individuals(side)));
        let hidden_by_interior =
            BySide::from_fn(|side| self.world.hidden_by_interiors(side, &occupied[side]));
        VisibilityTickCache {
            hidden_by_interior,
            vehicles_sights: self.vehicles_sights(),
        }
    }

    /// For each world interior, tells if one of given individuals is inside it
    fn occupied_interiors(&self, individuals: &[IndividualIndex]) -> Vec<bool> {
        self.world
            .interiors
            .iter()
            .map(|interior| {
                individuals.iter().any(|i| {
                    let individual = self.world.individual(*i);
                    individual.status.can_step() && interior.contains(individual.position.into())
                })
            })
            .collect()
    }

    /// Visibilities of given watchers on given targets. Computing by chunks of watchers, with
    /// world locks released between chunks, avoids to block writers during the whole computation.
    pub fn compute_individuals_for(
        &self,
        watchers: &[IndividualIndex],
        targets: &[IndividualIndex],
        cache: &VisibilityTickCache,
    ) -> Vec<(IndividualIndex, IndividualIndex, Visibility)> {
        let w = &self.world.w;

        let compute_pair = |i1: &IndividualIndex, i2: &IndividualIndex| {
            tracing::trace!(name = "visibility-processor-compute", i1=?i1, i2=?i2);

            let individual1 = self.world.individual(*i1);
            if !individual1.can_lov() {
                tracing::trace!(name="visibility-processor-compute-cant-lov", i1=?i1, i2=?i2);
                return None;
            }

            let individual2 = self.world.individual(*i2);
            if !individual2.is_lov_target() {
                tracing::trace!(name="visibility-processor-compute-cant-be-lov", i1=?i1, i2=?i2);
                return None;
            }

            if cache.hidden_by_interior(individual1.side, *i2) {
                tracing::trace!(name="visibility-processor-compute-in-interior", i1=?i1, i2=?i2);
                return Some((*i1, *i2, Visibility::default()));
            }

            let p1 = individual1.weapon_point(w);
            let p2 = individual2.aim_point(w);
            if beyond_max_distance(w, p1, p2) {
                tracing::trace!(name="visibility-processor-compute-too-far", i1=?i1, i2=?i2);
                return Some((*i1, *i2, Visibility::default()));
            }

            let modifier = target_modifier(individual2);

            // Watcher and target own vehicles (when embarked) don't block the view
            let ignore = embarked_vehicles([individual1, individual2]);
            let at = path_objects(self.world, self.index, &ignore);
            let bonus = match individual2.shot_recently(w) {
                true => w.shoot_visibility_bonus(),
                false => CumulatedOpacity(0.0),
            };
            let near = individual1.embarked.is_some();
            let visibility = visibility_with_bonus(w, at, p1, p2, modifier, bonus, near);

            Some((*i1, *i2, visibility))
        };

        // Pairs are independent: compute them in parallel (one task by watcher), keeping order
        watchers
            .par_iter()
            .flat_map_iter(|i1| {
                perf_section!(VisibilityIndividuals);
                targets
                    .iter()
                    .filter_map(|i2| compute_pair(i1, i2))
                    .collect::<Vec<_>>()
            })
            .collect::<Vec<_>>()
    }

    /// Visibilities of given watchers on opposite side vehicles. A vehicle is visible when one of
    /// its chassis sight points is.
    pub fn compute_vehicles_for(
        &self,
        watchers: &[IndividualIndex],
        cache: &VisibilityTickCache,
    ) -> Vec<(IndividualIndex, VehicleIndex, Visibility)> {
        let vehicles = &cache.vehicles_sights;
        if vehicles.is_empty() {
            return vec![];
        }

        // Watchers are independent: compute them in parallel, keeping order
        watchers
            .par_iter()
            .flat_map_iter(|i1| {
                perf_measure!(
                    VisibilityVehicles,
                    self.watcher_vehicles_visibilities(*i1, vehicles)
                )
            })
            .collect::<Vec<_>>()
    }

    /// Chassis sight points of all world vehicles (computed once for all watchers)
    fn vehicles_sights(&self) -> Vec<VehicleSight> {
        let (w, mod_) = (&self.world.w, &self.world.mod_);
        self.world
            .vehicles()
            .iter()
            .enumerate()
            .map(|(i, vehicle)| VehicleSight {
                i: VehicleIndex(i as u64),
                side: vehicle.side,
                points: vehicle.chassis_sight_points(w, mod_),
            })
            .collect()
    }

    /// Visibilities of given watcher on opposite side vehicles
    fn watcher_vehicles_visibilities(
        &self,
        i1: IndividualIndex,
        vehicles: &[VehicleSight],
    ) -> Vec<(IndividualIndex, VehicleIndex, Visibility)> {
        let watcher = self.world.individual(i1);
        if !watcher.can_lov() {
            return vec![];
        }
        let from = watcher.weapon_point(&self.world.w);

        vehicles
            .iter()
            .filter(|vehicle| vehicle.side != watcher.side)
            .map(|vehicle| {
                // Watcher own vehicle (when embarked) and target vehicle don't block the view
                let ignore = [watcher.embarked.map(|(vehicle, _)| vehicle), Some(vehicle.i)];
                let visibility = self.chassis_visibility(from, &vehicle.points, &ignore);
                tracing::trace!(name = "visibility-processor-compute-vehicle", i1=?i1, i2=?vehicle.i, visible=visibility.visible);
                (i1, vehicle.i, visibility)
            })
            .collect()
    }

    /// Visibility of the most visible chassis point from given position
    fn chassis_visibility(
        &self,
        from: oc_root::geo::WorldVec3,
        points: &[oc_root::geo::WorldVec3],
        ignore: &[Option<VehicleIndex>],
    ) -> Visibility {
        let w = &self.world.w;
        let at = path_objects(self.world, self.index, ignore);
        points
            .iter()
            .filter(|to| !beyond_max_distance(w, from, **to))
            .map(|to| visibility(w, &at, from, *to, Modifier::LikeStanding))
            .min_by(|a, b| a.opacity.0.total_cmp(&b.opacity.0))
            .unwrap_or_default()
    }
}

/// Visibility tick inputs which depend only on the world state at tick start, not on pairs.
/// Built once by tick (see [`Processor::tick_cache`]) and shared by all chunks: at most one tick
/// stale, as chunked computation already is.
pub struct VisibilityTickCache {
    /// By watcher side, by individual index: hidden by an interior (see
    /// [`Processor::hidden_by_interior`])
    hidden_by_interior: BySide<Vec<bool>>,
    vehicles_sights: Vec<VehicleSight>,
}

impl VisibilityTickCache {
    pub fn hidden_by_interior(&self, watcher_side: Side, target: IndividualIndex) -> bool {
        self.hidden_by_interior[watcher_side]
            .get(target.0 as usize)
            .copied()
            .unwrap_or(false)
    }
}

/// Vehicles of given individuals when embarked (they don't block the view between them)
fn embarked_vehicles(individuals: [&Individual; 2]) -> [Option<VehicleIndex>; 2] {
    individuals.map(|i| i.embarked.map(|(vehicle, _)| vehicle))
}

/// Vehicle points to test for its visibility
struct VehicleSight {
    i: VehicleIndex,
    side: Side,
    points: Vec<oc_root::geo::WorldVec3>,
}

pub fn visibility(
    w: &WorldConfig,
    at: impl Fn(Xy, f32, &mut Vec<oc_lov::Step>),
    p1: oc_root::geo::WorldVec3,
    p2: oc_root::geo::WorldVec3,
    modifier: Modifier,
) -> Visibility {
    visibility_with_bonus(w, at, p1, p2, modifier, CumulatedOpacity(0.0), false)
}

/// Like [`visibility`], but `bonus` opacity is removed when deciding if target is visible
/// (like a firing target, easier to see). Returned opacity stays the real one. When
/// `bonus_near_watcher`, target hiding or crawling bonus applies whatever the watcher distance (see
/// [`oc_lov::PathBuilder::with_bonus_near_watcher`]).
pub fn visibility_with_bonus(
    w: &WorldConfig,
    at: impl Fn(Xy, f32, &mut Vec<oc_lov::Step>),
    p1: oc_root::geo::WorldVec3,
    p2: oc_root::geo::WorldVec3,
    modifier: Modifier,
    bonus: CumulatedOpacity,
    bonus_near_watcher: bool,
) -> Visibility {
    let lov = oc_lov::PathBuilder::sight(w, at)
        .with_bonus_near_watcher(bonus_near_watcher)
        .build(p1, p2, modifier);

    let opacity = lov
        .sections
        .last()
        .map(|s| s.opacity)
        .unwrap_or(CumulatedOpacity(1.0));

    // Bonus (like a firing target) makes target easier to see, without changing its opacity
    let opacity_ = CumulatedOpacity((opacity.0 - bonus.0).max(0.0));
    let visible = opacity_ <= w.individual_visibility_until();

    tracing::trace!(
        name="visibility-processor-compute-result",
        visible=visible,
        opacity=?opacity
    );

    #[cfg(not(feature = "debug"))]
    return Visibility::new(visible, opacity);

    #[cfg(feature = "debug")]
    return Visibility::new(
        visible,
        opacity,
        lov.sections
            .clone()
            .into_iter()
            .map(|s| (s.start, s.stop, s.opacity))
            .collect::<Vec<_>>(),
    );
}

/// True if `target` (individual or vehicle sight point) is farther than
/// `visibility_max_distance` from `watcher` (height ignored)
pub fn beyond_max_distance(
    w: &WorldConfig,
    watcher: oc_root::geo::WorldVec3,
    target: oc_root::geo::WorldVec3,
) -> bool {
    let max = w.visibility_max_distance().pixels(w);
    let (dx, dy) = (target.x - watcher.x, target.y - watcher.y);
    dx * dx + dy * dy > max * max
}

/// Lov modifier to look at `target` individual (hiding or crawling individuals are harder to see)
pub fn target_modifier(target: &Individual) -> Modifier {
    let is_crawling = matches!(
        target.gesture.body,
        BodyGesture::Crawling(_) | BodyGesture::Prone(_)
    );
    let is_hiding = matches!(target.behavior, Behavior::Hide(_));

    match (is_hiding, is_crawling) {
        (true, _) => Modifier::Hiding,
        (_, true) => Modifier::Crawling,
        _ => Modifier::LikeStanding,
    }
}

/// Opacity between a fire origin (`from`) and its `target` (see [`FireOpacity`]). Like
/// [`visibility`], but tiles nature in the first [`oc_root::WorldConfig::ignore_firsts_physics_pixels`]
/// are ignored, as projectile physics are, and obstacles near an embarked target (see
/// [`oc_lov::Exclusion::fire`]).
pub fn fire_opacity(
    w: &WorldConfig,
    at: impl Fn(Xy, f32, &mut Vec<oc_lov::Step>),
    from: oc_root::geo::WorldVec3,
    target: oc_root::geo::WorldVec3,
    modifier: Modifier,
    target_embarked: bool,
) -> FireOpacity {
    let lov = oc_lov::PathBuilder::fire(w, at, target_embarked).build(from, target, modifier);
    let opacity = lov.fire_opacity(w);
    tracing::trace!(name="visibility-fire-opacity", from=?from, target=?target, opacity=?opacity);
    opacity
}

/// [`path_objects_at`] closure (as expected by [`oc_lov::PathBuilder`]) on given world
pub fn path_objects<'a>(
    world: &'a World,
    indexes: &'a Indexes,
    ignore: &'a [Option<VehicleIndex>],
) -> impl Fn(Xy, f32, &mut Vec<oc_lov::Step>) + 'a {
    move |xy, z, out| path_objects_at(&world.w, &world.mod_, world, indexes, ignore, xy, z, out)
}

/// Lov steps at given position. Vehicles chassis block the view, except `ignore` ones (like
/// vehicle of the watcher crew, or the target vehicle itself).
#[allow(clippy::too_many_arguments)]
pub fn path_objects_at(
    w: &WorldConfig,
    mod_: &oc_mod::Mod,
    world: &World,
    indexes: &Indexes,
    ignore: &[Option<VehicleIndex>],
    at: Xy,
    z: f32,
    out: &mut Vec<oc_lov::Step>,
) {
    let i = WorldTileIndex::from_(TileXy(at), w);
    let Some(t) = world.tile(i) else {
        return;
    };
    // Interior is opaque until its last floor (where occupants are)
    let tile_z = t.physic_z_pixels(w);
    oc_lov::tile_steps(w, mod_.nature(t.nature), tile_z, z, world.smoke_at(i), out);

    // Wreck chassis blocks the view
    if indexes
        .tile_wrecks(i)
        .iter()
        .any(|wreck| world.wreck(*wreck).occupies_z(z, w, mod_))
    {
        out.push(oc_lov::Step::opaque());
    }

    // Vehicle chassis blocks the view
    if indexes.tile_vehicles(i).iter().any(|vehicle| {
        !ignore.contains(&Some(*vehicle)) && world.vehicle(*vehicle).occupies_z(z, w, mod_)
    }) {
        out.push(oc_lov::Step::opaque());
    }

    tracing::trace!(name="visibility-path-objects-at", at=?at, z=z, t=?t, tile_z=?tile_z, steps=?out);
}

#[cfg(test)]
mod tests {
    use ::tests::{individual::TestIndividual, world::TestWorld};
    use oc_root::{
        geo::{WorldVec2, WorldVec3},
        side::Side,
    };
    use oc_world::interior::Interior;
    use rstest::rstest;

    use super::*;
    use oc_utils::index::AtIndex;

    const WATCHER: IndividualIndex = IndividualIndex(0);
    const TARGET: IndividualIndex = IndividualIndex(1);
    const SHOOT_TEST_SMOKE: u8 = 15;

    /// World config with a fixed `ignore_firsts_lov`, so obstacles near the watcher in these
    /// tests are not ignored whatever the default value is
    fn world_config() -> WorldConfig {
        WorldConfig::new(100, 100).with_ignore_firsts_lov(oc_root::physics::Meters(2.))
    }

    fn interior_around(center: WorldVec2) -> Interior {
        let points = vec![
            WorldVec2::new(center.x - 10., center.y - 10.),
            WorldVec2::new(center.x + 10., center.y - 10.),
            WorldVec2::new(center.x + 10., center.y + 10.),
            WorldVec2::new(center.x - 10., center.y + 10.),
        ];
        Interior::new(0, points[0], points, 0., 0., None)
    }

    fn watcher_on_target(
        world: &World,
        indexes: &Indexes,
    ) -> Vec<(IndividualIndex, IndividualIndex, Visibility)> {
        let processor = Processor::new(world, indexes);
        processor.compute_individuals_for(&[WATCHER], &[TARGET], &processor.tick_cache())
    }

    /// Side A watcher at (10, 10) and side B target at (50, 50), plus given extra individuals.
    /// Returns visibility of the target by the watcher.
    fn target_visible(
        interiors: Vec<Interior>,
        extra: Vec<(Side, WorldVec3)>,
        watcher_position: WorldVec3,
    ) -> bool {
        target_visible_(interiors, extra, watcher_position, false)
    }

    fn target_visible_(
        interiors: Vec<Interior>,
        extra: Vec<(Side, WorldVec3)>,
        watcher_position: WorldVec3,
        target_on_altered_tile: bool,
    ) -> bool {
        let w = world_config();
        let mut individuals = vec![
            TestIndividual::builder()
                .side(Side::A)
                .position(watcher_position)
                .build()
                .make(&w),
            TestIndividual::builder()
                .side(Side::B)
                .position(WorldVec3::new(50., 50., 0.))
                .build()
                .make(&w),
        ];
        for (side, position) in extra {
            individuals.push(
                TestIndividual::builder()
                    .side(side)
                    .position(position)
                    .build()
                    .make(&w),
            );
        }
        let mut world = TestWorld::builder()
            .individuals(individuals)
            .interiors(interiors)
            .build()
            .make(&w);
        if target_on_altered_tile {
            let tile = world.individual(TARGET).tile;
            let nature = world.tile(tile).expect("Tile must exist").nature;
            *world.altered_tiles.at_mut(tile) =
                Some(oc_world::tile::AlteredTile::new(tile, nature));
        }
        let indexes = Indexes::new(&world, &w);

        let visibilities = watcher_on_target(&world, &indexes);

        let (_, _, visibility) = visibilities
            .into_iter()
            .find(|(i1, i2, _)| *i1 == WATCHER && *i2 == TARGET)
            .expect("Pair must be computed");
        visibility.visible
    }

    #[test]
    fn test_smoke_between_watcher_and_target_hides_target() {
        let w = world_config();
        let individuals = vec![
            TestIndividual::builder()
                .side(Side::A)
                .position(WorldVec3::new(10., 10., 0.))
                .build()
                .make(&w),
            TestIndividual::builder()
                .side(Side::B)
                .position(WorldVec3::new(50., 50., 0.))
                .build()
                .make(&w),
        ];
        let mut world = TestWorld::builder()
            .individuals(individuals)
            .build()
            .make(&w);
        // Dense smoke on every tile
        world
            .smoke
            .iter_mut()
            .for_each(|s| *s = oc_utils::percent::Percent::FULL);
        let indexes = Indexes::new(&world, &w);

        let visibilities = watcher_on_target(&world, &indexes);

        let (_, _, visibility) = visibilities.into_iter().next().expect("Pair computed");
        assert!(!visibility.visible);
    }

    /// Side A watcher at (10, 10) and side B target at (50, 50), with given smoke on every tile.
    /// Target just fired if `shoot`.
    fn smoked_target_visibility(smoke: u8, shoot: bool) -> Visibility {
        let w = world_config();
        let individuals = vec![
            TestIndividual::builder()
                .side(Side::A)
                .position(WorldVec3::new(10., 10., 0.))
                .build()
                .make(&w),
            TestIndividual::builder()
                .side(Side::B)
                .position(WorldVec3::new(50., 50., 0.))
                .build()
                .make(&w)
                .with_shoot(shoot.then(std::time::Instant::now)),
        ];
        let mut world = TestWorld::builder()
            .individuals(individuals)
            .build()
            .make(&w);
        world
            .smoke
            .iter_mut()
            .for_each(|s| *s = oc_utils::percent::Percent::new(smoke as f32));
        let indexes = Indexes::new(&world, &w);

        let visibilities = watcher_on_target(&world, &indexes);

        let (_, _, visibility) = visibilities.into_iter().next().expect("Pair computed");
        visibility
    }

    #[test]
    fn test_shooting_target_is_easier_to_see() {
        let w = world_config();
        let until = w.individual_visibility_until().0;
        let bonus = w.shoot_visibility_bonus().0;
        // Smoke making target opacity just above visibility limit, but below limit + bonus
        let not_shooting = smoked_target_visibility(SHOOT_TEST_SMOKE, false);
        assert!(
            not_shooting.opacity.0 > until && not_shooting.opacity.0 < until + bonus,
            "test smoke must give an opacity between limit and limit + bonus, got {:?}",
            not_shooting.opacity
        );

        let shooting = smoked_target_visibility(SHOOT_TEST_SMOKE, true);

        assert!(!not_shooting.visible);
        assert!(shooting.visible);
        // Bonus changes visibility decision only, not the real opacity
        assert_eq!(shooting.opacity, not_shooting.opacity);
    }

    #[test]
    fn test_shooting_target_behind_dense_smoke_stays_hidden() {
        assert!(!smoked_target_visibility(100, true).visible);
    }

    #[test]
    fn test_wreck_between_watcher_and_target_hides_target() {
        let w = world_config();
        let individuals = vec![
            TestIndividual::builder()
                .side(Side::A)
                .position(WorldVec3::new(10., 10., 0.))
                .build()
                .make(&w),
            TestIndividual::builder()
                .side(Side::B)
                .position(WorldVec3::new(50., 50., 0.))
                .build()
                .make(&w),
        ];
        // Wreck chassis across the line of view
        let wreck = oc_world::wreck::Wreck::Vehicle {
            type_: oc_mod::vehicle::VehicleIndex(0),
            position: WorldVec3::new(30., 30., 0.),
            chassis_direction: oc_utils::d2::Direction::new(1., -1.),
        };
        let world = TestWorld::builder()
            .individuals(individuals)
            .wrecks(vec![wreck])
            .build()
            .make(&w);
        let indexes = Indexes::new(&world, &w);

        let visibilities = watcher_on_target(&world, &indexes);

        let (_, _, visibility) = visibilities.into_iter().next().expect("Pair computed");
        assert!(!visibility.visible);
    }

    /// Side A watcher at `watcher` (embarked in the vehicle if `embarked`), side B target at
    /// (50, 50) and a side A vehicle chassis at `vehicle`. Returns visibility of the target.
    fn target_visible_with_vehicle(watcher: WorldVec3, embarked: bool, vehicle: WorldVec3) -> bool {
        let w = world_config();
        let embarked = embarked.then_some((VehicleIndex(0), oc_mod::vehicle::CrewRole::Commander));
        let individuals = vec![
            TestIndividual::builder()
                .side(Side::A)
                .position(watcher)
                .build()
                .make(&w)
                .with_embarked(embarked),
            TestIndividual::builder()
                .side(Side::B)
                .position(WorldVec3::new(50., 50., 0.))
                .build()
                .make(&w),
        ];
        let vehicle = oc_vehicle::Vehicle::new(
            &::tests::world::mod_(),
            Side::A,
            oc_mod::vehicle::VehicleIndex(0),
            oc_mod::illustration::IllustrationIndex(0),
            vehicle,
            vec![],
            oc_utils::d2::Direction::new(1., -1.),
            None,
        );
        let world = TestWorld::builder()
            .individuals(individuals)
            .vehicles(vec![vehicle])
            .build()
            .make(&w);
        let indexes = Indexes::new(&world, &w);

        let visibilities = watcher_on_target(&world, &indexes);

        let (_, _, visibility) = visibilities.into_iter().next().expect("Pair computed");
        visibility.visible
    }

    #[test]
    fn test_vehicle_between_watcher_and_target_hides_target() {
        let watcher = WorldVec3::new(10., 10., 0.);
        assert!(!target_visible_with_vehicle(
            watcher,
            false,
            WorldVec3::new(30., 30., 0.)
        ));
    }

    #[test]
    fn test_vehicle_aside_watcher_and_target_does_not_hide_target() {
        let watcher = WorldVec3::new(10., 10., 0.);
        assert!(target_visible_with_vehicle(
            watcher,
            false,
            WorldVec3::new(80., 10., 0.)
        ));
    }

    #[test]
    fn test_embarked_watcher_own_vehicle_does_not_hide_target() {
        let watcher = WorldVec3::new(30., 30., 0.);
        assert!(target_visible_with_vehicle(watcher, true, watcher));
    }

    /// Visibility of a side B target at (50, 50) by a side A watcher at (10, 10)
    fn target_visible_with(w: &WorldConfig) -> bool {
        let individuals = [(Side::A, (10., 10.)), (Side::B, (50., 50.))]
            .map(|(side, (x, y))| {
                TestIndividual::builder()
                    .side(side)
                    .position(WorldVec3::new(x, y, 0.))
                    .build()
                    .make(w)
            })
            .to_vec();
        let world = TestWorld::builder()
            .individuals(individuals)
            .build()
            .make(w);
        let indexes = Indexes::new(&world, w);

        let visibilities = watcher_on_target(&world, &indexes);

        visibilities
            .into_iter()
            .find(|(i1, i2, _)| *i1 == WATCHER && *i2 == TARGET)
            .map(|(_, _, visibility)| visibility.visible)
            .expect("Pair must be computed")
    }

    #[test]
    fn test_target_beyond_visibility_max_distance_is_not_visible() {
        // Given: watcher and target are about 57 pixels away
        let w = world_config();
        let distance = WorldVec2::new(10., 10.).distance(WorldVec2::new(50., 50.));
        let pixels_per_meter = w.geo_pixels_per_meters();
        let meters = |pixels: f32| oc_root::physics::Meters(pixels / pixels_per_meter);
        let near = w
            .clone()
            .with_visibility_max_distance(meters(distance + 5.));
        let far = w.with_visibility_max_distance(meters(distance - 5.));

        // Then
        assert!(target_visible_with(&near));
        assert!(!target_visible_with(&far));
    }

    /// Visibility of a side B vehicle at (50, 50) by a side A watcher at (10, 10)
    fn vehicle_visible_with(w: &WorldConfig) -> bool {
        let watcher = TestIndividual::builder()
            .side(Side::A)
            .position(WorldVec3::new(10., 10., 0.))
            .build()
            .make(w);
        let vehicle = oc_vehicle::Vehicle::new(
            &::tests::world::mod_(),
            Side::B,
            oc_mod::vehicle::VehicleIndex(0),
            oc_mod::illustration::IllustrationIndex(0),
            WorldVec3::new(50., 50., 0.),
            vec![],
            oc_utils::d2::Direction::new(1., -1.),
            None,
        );
        let world = TestWorld::builder()
            .individuals(vec![watcher])
            .vehicles(vec![vehicle])
            .build()
            .make(w);
        let indexes = Indexes::new(&world, w);
        let processor = Processor::new(&world, &indexes);

        let visibilities = processor.compute_vehicles_for(&[WATCHER], &processor.tick_cache());

        let (_, _, visibility) = visibilities.into_iter().next().expect("Pair computed");
        visibility.visible
    }

    #[test]
    fn test_vehicle_beyond_visibility_max_distance_is_not_visible() {
        // Given: watcher is about 57 pixels from vehicle center, chassis is a few meters long
        let w = world_config();
        let pixels_per_meter = w.geo_pixels_per_meters();
        let meters = |pixels: f32| oc_root::physics::Meters(pixels / pixels_per_meter);
        let near = w.clone().with_visibility_max_distance(meters(200.));
        let far = w.with_visibility_max_distance(meters(20.));

        // Then
        assert!(vehicle_visible_with(&near));
        assert!(!vehicle_visible_with(&far));
    }

    #[test]
    fn test_target_visible_without_interior() {
        assert!(target_visible(vec![], vec![], WorldVec3::new(10., 10., 0.)));
    }

    #[test]
    fn test_target_in_interior_without_watcher_side_inside_is_not_visible() {
        let interior = interior_around(WorldVec2::new(50., 50.));

        assert!(!target_visible(
            vec![interior],
            vec![],
            WorldVec3::new(10., 10., 0.)
        ));
    }

    #[test]
    fn test_target_in_interior_on_altered_tile_is_visible() {
        let interior = interior_around(WorldVec2::new(50., 50.));

        assert!(target_visible_(
            vec![interior],
            vec![],
            WorldVec3::new(10., 10., 0.),
            true
        ));
    }

    #[test]
    fn test_target_in_interior_with_watcher_inside_is_visible() {
        let interior = interior_around(WorldVec2::new(50., 50.));

        assert!(target_visible(
            vec![interior],
            vec![],
            WorldVec3::new(45., 45., 0.)
        ));
    }

    #[test]
    fn test_target_in_interior_with_watcher_side_ally_inside_is_visible() {
        let interior = interior_around(WorldVec2::new(50., 50.));

        assert!(target_visible(
            vec![interior],
            vec![(Side::A, WorldVec3::new(55., 55., 0.))],
            WorldVec3::new(10., 10., 0.)
        ));
    }

    #[test]
    fn test_target_in_interior_with_only_enemy_side_inside_is_not_visible() {
        let interior = interior_around(WorldVec2::new(50., 50.));

        // Target side B is itself inside, but another B individual changes nothing for side A
        assert!(!target_visible(
            vec![interior],
            vec![(Side::B, WorldVec3::new(55., 55., 0.))],
            WorldVec3::new(10., 10., 0.)
        ));
    }

    /// Previous per (watcher, target) pair interior test, kept to pin the cached one
    fn hidden_by_interior_uncached(world: &World, watcher_side: Side, target: &Individual) -> bool {
        let occupied: Vec<bool> = world
            .interiors
            .iter()
            .map(|interior| {
                world.individuals().iter().any(|i| {
                    i.side == watcher_side
                        && i.status.can_step()
                        && interior.contains(i.position.into())
                })
            })
            .collect();
        world.altered_tiles.at(target.tile).is_none()
            && world
                .interiors
                .iter()
                .zip(&occupied)
                .any(|(interior, occupied)| !occupied && interior.contains(target.position.into()))
    }

    #[test]
    fn test_visibility_same_with_cache() {
        let w = world_config();
        let positions = [
            (Side::A, WorldVec3::new(10., 10., 0.)),
            (Side::A, WorldVec3::new(55., 55., 0.)),
            (Side::A, WorldVec3::new(85., 15., 0.)),
            (Side::B, WorldVec3::new(50., 50., 0.)),
            (Side::B, WorldVec3::new(12., 88., 0.)),
            (Side::B, WorldVec3::new(80., 80., 0.)),
            (Side::B, WorldVec3::new(30., 70., 0.)),
        ];
        let individuals = positions
            .iter()
            .map(|(side, position)| {
                TestIndividual::builder()
                    .side(*side)
                    .position(*position)
                    .build()
                    .make(&w)
            })
            .collect();
        let interiors = vec![
            interior_around(WorldVec2::new(50., 50.)),
            interior_around(WorldVec2::new(15., 85.)),
            interior_around(WorldVec2::new(85., 15.)),
        ];
        let world = TestWorld::builder()
            .individuals(individuals)
            .interiors(interiors)
            .build()
            .make(&w);
        let indexes = Indexes::new(&world, &w);
        let processor = Processor::new(&world, &indexes);
        let cache = processor.tick_cache();

        for watcher_side in [Side::A, Side::B] {
            for (i, target) in world.individuals().iter().enumerate() {
                if target.side == watcher_side {
                    continue;
                }
                assert_eq!(
                    cache.hidden_by_interior(watcher_side, IndividualIndex(i as u64)),
                    hidden_by_interior_uncached(&world, watcher_side, target),
                    "watcher side {watcher_side:?}, target {i}"
                );
            }
        }

        // Whole computation stays the same with one cache for both sides
        let a = indexes.side_individuals(Side::A);
        let b = indexes.side_individuals(Side::B);
        let mut expected = processor.compute_individuals_for(a, b, &cache);
        expected.extend(processor.compute_individuals_for(b, a, &cache));
        assert_eq!(processor.compute(), expected);
    }

    #[rstest]
    #[case(WorldVec2::new(10., 50.))]
    #[case(WorldVec2::new(90., 90.))]
    fn test_target_outside_interior_is_visible(#[case] center: WorldVec2) {
        let interior = interior_around(center);

        assert!(target_visible(
            vec![interior],
            vec![],
            WorldVec3::new(10., 10., 0.)
        ));
    }
}
