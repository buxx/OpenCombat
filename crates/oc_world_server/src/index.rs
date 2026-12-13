use oc_utils::index::{AtIndex, IndexType};
use std::ops::{Deref, DerefMut};
use std::time::Duration;

use crate::cache::KeyedCache;

use oc_geo::region::Region;
use oc_geo::tile::TileXy;
use oc_geo::{region::WorldRegionIndex, tile::WorldTileIndex};
use oc_individual::squad::SquadIndex;
use oc_individual::{INDIVIDUAL_INDEXATION_SHAPE, IndividualIndex};
use oc_projectile::Projectile;
use oc_projectile::ProjectileId;
use oc_root::geo::WorldVec2;
use oc_root::physics::Meters;
use oc_root::side::{BySide, Side};
use oc_root::{WcfgFrom, WcfgInto, WorldConfig};
use oc_utils::d2::{Direction, Xy, shape_cover_tiles};
use oc_vehicle::VehicleIndex;
use oc_world::World;
use oc_world::wreck::WreckIndex;

use crate::physics;
use crate::utils::d2::shape_from_tile;
use oc_world::utils::oriented_rectangle_covered_tiles;

/// Individual ticks during which an unreachable move target is not searched again (each search
/// tries to unstuck the individual from many points around it, which is slow)
const UNREACHABLE_TARGET_TICKS: u32 = 5;

pub struct SizedIndex<T>(Vec<Vec<T>>);

impl<T: std::clone::Clone> SizedIndex<T> {
    pub fn new(size: usize) -> Self {
        Self(vec![vec![]; size])
    }
}

impl<T> Deref for SizedIndex<T> {
    type Target = Vec<Vec<T>>;

    fn deref(&self) -> &Self::Target {
        &self.0
    }
}

impl<T> DerefMut for SizedIndex<T> {
    fn deref_mut(&mut self) -> &mut Self::Target {
        &mut self.0
    }
}

pub struct Indexes {
    /// Individual presence on tiles (considering volume)
    tiles_individuals: SizedIndex<IndividualIndex>,
    /// Same than tiles_individuals but considering individuals in larger area (for )
    proximity_individuals: SizedIndex<IndividualIndex>,
    regions_individuals: SizedIndex<IndividualIndex>,
    regions_projectiles: SizedIndex<ProjectileId>,
    /// Vehicle presence on tiles (considering chassis size and orientation)
    tiles_vehicles: SizedIndex<VehicleIndex>,
    regions_vehicles: SizedIndex<VehicleIndex>,
    regions_craters: SizedIndex<usize>,
    /// Wreck presence on tiles (positions in `World::wrecks`, considering chassis size and orientation)
    tiles_wrecks: SizedIndex<WreckIndex>,
    individuals_squad: Vec<SquadIndex>,
    side_individuals: BySide<Vec<IndividualIndex>>,
    /// Squads formation places permitting to fire (see [`FormationPlacesKey`])
    formation_places: KeyedCache<SquadIndex, FormationPlacesKey, Vec<WorldVec2>>,
    /// Individuals move target tiles recently found unreachable
    unreachable_targets: KeyedCache<IndividualIndex, WorldTileIndex, ()>,
}

/// Formation places permitting to fire depend on leader tile, fire direction and members count.
/// Leader moving inside its tile (or small direction changes) reuses them.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct FormationPlacesKey {
    pub leader_tile: WorldTileIndex,
    // FIXME BS NOW: use Degrees super type
    /// Fire direction angle (degrees, rounded)
    pub direction: i32,
    pub count: usize,
}

/// Formation places are recomputed at least this often, to take into account world changes not
/// part of [`FormationPlacesKey`] (like smoke or destroyed walls)
const FORMATION_PLACES_CACHE_TTL: Duration = Duration::from_secs(5);

impl Indexes {
    pub fn new(world: &World, w: &WorldConfig) -> Self {
        let individuals = world.individuals();

        let mut tiles_individuals = SizedIndex::new(world.w.tiles_count() as usize);
        let mut proximity_individuals = SizedIndex::new(world.w.tiles_count() as usize);
        let mut regions_individuals = SizedIndex::new(world.w.regions_count() as usize);
        let mut regions_projectiles = SizedIndex::new(world.w.regions_count() as usize);
        let mut tiles_vehicles = SizedIndex::new(world.w.tiles_count() as usize);
        let mut regions_vehicles = SizedIndex::new(world.w.regions_count() as usize);
        let mut regions_craters = SizedIndex::new(world.w.regions_count() as usize);
        let mut tiles_wrecks = SizedIndex::new(world.w.tiles_count() as usize);
        let mut individuals_squad = Vec::with_capacity(world.individuals.len());
        let mut side_individuals = BySide::from_fn(|side| {
            Vec::with_capacity(individuals.iter().filter(|i| i.side == side).count())
        });

        // First squad owning each member (looked up once, not by individual)
        let mut squad_of_member: Vec<Option<SquadIndex>> = vec![None; individuals.len()];
        for (squad_i, squad) in world.squads.iter().enumerate().rev() {
            for member in &squad.members {
                if let Some(slot) = squad_of_member.get_at_mut(*member) {
                    *slot = Some(SquadIndex::from(squad_i));
                }
            }
        }

        for (i, individual) in individuals.iter().enumerate() {
            let position = individual.position;
            let tile: WorldTileIndex = individual.tile;
            let region: WorldRegionIndex = tile.into_(&world.w);

            // List tiles covered by individual shape
            for tile_ in individual_covered_tiles([position.x, position.y], w) {
                tiles_individuals.at_mut(tile_).push(i.into());
            }

            // List tiles covered by "proximity" rule
            for tile_ in shape_from_tile(tile, w.proximity_individual_rayon(), w) {
                proximity_individuals.at_mut(tile_).push(i.into());
            }

            side_individuals[individual.side].push(IndividualIndex::from(i));

            regions_individuals.at_mut(region).push(i.into());

            match squad_of_member.get(i).copied().flatten() {
                Some(squad_i) => individuals_squad.push(squad_i),
                None => panic!("There is not squad owning member {i:?}"),
            }
        }

        for (id, projectile) in world.projectiles() {
            let tile: WorldTileIndex = projectile.tile();
            let region: WorldRegionIndex = tile.into_(&world.w);

            regions_projectiles.at_mut(region).push(*id);
        }

        for (i, vehicle) in world.vehicles().iter().enumerate() {
            let size = world.mod_.vehicle(vehicle.type_).size;
            let position = WorldVec2::from(vehicle.position);
            for tile in chassis_tiles(size, position, vehicle.chassis_direction, w) {
                tiles_vehicles.at_mut(tile).push(i.into());
            }
            regions_vehicles
                .at_mut(vehicle_region(position, w))
                .push(i.into());
        }

        for (i, crater) in world.craters.iter().enumerate() {
            let tile = WorldTileIndex::from_(crater.position, w);
            let region: WorldRegionIndex = tile.into_(&world.w);
            regions_craters.at_mut(region).push(i);
        }

        for (i, wreck) in world.wrecks.iter().enumerate() {
            for tile in wreck.covered_tiles(w, &world.mod_) {
                tiles_wrecks.at_mut(tile).push(i.into());
            }
        }

        Self {
            regions_craters,
            tiles_wrecks,
            tiles_individuals,
            proximity_individuals,
            regions_individuals,
            regions_projectiles,
            tiles_vehicles,
            regions_vehicles,
            individuals_squad,
            side_individuals,
            formation_places: KeyedCache::new(FORMATION_PLACES_CACHE_TTL),
            unreachable_targets: KeyedCache::new(
                w.individual_tick().period().duration() * UNREACHABLE_TARGET_TICKS,
            ),
        }
    }

    pub fn unreachable_targets(&self) -> &KeyedCache<IndividualIndex, WorldTileIndex, ()> {
        &self.unreachable_targets
    }

    #[cfg(test)]
    pub fn with_unreachable_targets_ttl(mut self, ttl: Duration) -> Self {
        self.unreachable_targets = KeyedCache::new(ttl);
        self
    }

    pub fn formation_places(&self) -> &KeyedCache<SquadIndex, FormationPlacesKey, Vec<WorldVec2>> {
        &self.formation_places
    }

    /// `i` is the position of the crater in `World::craters`
    pub fn insert_crater(&mut self, i: usize, region: WorldRegionIndex) {
        self.regions_craters.at_mut(region).push(i);
    }

    pub fn insert_projectile(&mut self, id: ProjectileId, projectile: &Projectile) {
        self.regions_projectiles
            .at_mut(projectile.region())
            .push(id);
    }

    pub fn remove_projectile(&mut self, id: &ProjectileId, projectile: &Projectile) {
        let region = projectile.region();
        self.regions_projectiles.at_mut(region).retain(|p| p != id);
    }

    fn update_individual_position(
        &mut self,
        i: IndividualIndex,
        now: [f32; 2],
        // TODO: maintain individual positions index to compute it internally ?
        before: [f32; 2],
        w: &WorldConfig,
    ) {
        move_in(
            &mut self.tiles_individuals,
            individual_covered_tiles(before, w),
            individual_covered_tiles(now, w),
            i,
        );

        // Proximity tiles only depend on individual tile
        let before = WorldTileIndex::from_(TileXy::from_(before, w), w);
        let now = WorldTileIndex::from_(TileXy::from_(now, w), w);
        if before != now {
            let rayon = w.proximity_individual_rayon();
            move_in(
                &mut self.proximity_individuals,
                shape_from_tile(before, rayon, w),
                shape_from_tile(now, rayon, w),
                i,
            );
        }
    }

    /// Update vehicle tiles (considering chassis `size` and orientation) and region indexes
    pub fn update_vehicle_position(
        &mut self,
        i: VehicleIndex,
        size: (Meters, Meters),
        now: (WorldVec2, Direction),
        before: (WorldVec2, Direction),
        w: &WorldConfig,
    ) {
        move_in(
            &mut self.tiles_vehicles,
            chassis_tiles(size, before.0, before.1, w),
            chassis_tiles(size, now.0, now.1, w),
            i,
        );
        move_in(
            &mut self.regions_vehicles,
            [vehicle_region(before.0, w)],
            [vehicle_region(now.0, w)],
            i,
        );
    }

    fn update_individual_region(
        &mut self,
        i: IndividualIndex,
        now: WorldRegionIndex,
        before: WorldRegionIndex,
    ) {
        move_in(&mut self.regions_individuals, [before], [now], i);
    }

    fn update_projectile_region(
        &mut self,
        id: ProjectileId,
        now: WorldRegionIndex,
        before: WorldRegionIndex,
    ) {
        move_in(&mut self.regions_projectiles, [before], [now], id);
    }

    pub fn tile_individuals(&self, tile: WorldTileIndex) -> &Vec<IndividualIndex> {
        self.tiles_individuals.at(tile)
    }

    pub fn proximity_individuals(&self, tile: WorldTileIndex) -> &Vec<IndividualIndex> {
        self.proximity_individuals.at(tile)
    }

    /// Positions in `World::vehicle` of wrecks covering given tile
    pub fn tile_vehicles(&self, tile: WorldTileIndex) -> &Vec<VehicleIndex> {
        self.tiles_vehicles.at(tile)
    }

    pub fn region_vehicles(&self, region: WorldRegionIndex) -> &Vec<VehicleIndex> {
        self.regions_vehicles.at(region)
    }

    pub fn region_individuals(&self, region: WorldRegionIndex) -> &Vec<IndividualIndex> {
        self.regions_individuals.at(region)
    }

    pub fn region_projectiles(&self, region: WorldRegionIndex) -> &Vec<ProjectileId> {
        self.regions_projectiles.at(region)
    }

    pub fn region_craters(&self, region: WorldRegionIndex) -> &Vec<usize> {
        self.regions_craters.at(region)
    }

    /// Positions in `World::wrecks` of wrecks covering given tile
    pub fn tile_wrecks(&self, tile: WorldTileIndex) -> &Vec<WreckIndex> {
        self.tiles_wrecks.at(tile)
    }

    pub fn individual_squad(&self, individual: IndividualIndex) -> SquadIndex {
        *self.individuals_squad.at(individual)
    }

    pub fn react(&mut self, effect: Effect, w: &WorldConfig) {
        match effect {
            Effect::Individual(i, effect) => match effect {
                physics::Effect::Position { before, after } => {
                    let now = [after.x, after.y];
                    let before = [before.x, before.y];
                    self.update_individual_position(i, now, before, w)
                }
                physics::Effect::Region { before, after } => {
                    self.update_individual_region(i, after, before)
                }
            },
            Effect::Projectile(i, effect) => match effect {
                physics::Effect::Position { .. } => {}
                physics::Effect::Region { before, after } => {
                    self.update_projectile_region(i, after, before)
                }
            },
            Effect::Vehicle(i, effect) => match effect {
                VehicleEffect::Placement { size, now, before } => {
                    self.update_vehicle_position(i, size, now, before, w)
                }
            },
        }
    }

    pub fn side_individuals(&self, side: Side) -> &[IndividualIndex] {
        &self.side_individuals[side]
    }
}

/// In-world tiles covered by individual indexation shape at given `position`
fn individual_covered_tiles(
    position: [f32; 2],
    w: &WorldConfig,
) -> impl Iterator<Item = WorldTileIndex> {
    let size = INDIVIDUAL_INDEXATION_SHAPE.pixels(w);
    let tile_size = w.geo_pixels_per_tile() as f32;
    shape_cover_tiles(position, size, size, tile_size, tile_size)
        .into_iter()
        // Negative coordinates wrap to huge ones, out of world
        .map(|[x, y]| TileXy(Xy(x as u64, y as u64)))
        .filter(|tile| tile.in_world(w))
        .map(|tile| WorldTileIndex::from_(tile, w))
}

/// Move `v` from `before` keys to `now` keys of `index`, touching only keys present in one of
/// them (keys in both keep `v` at its place)
fn move_in<K: IndexType + PartialEq, T: PartialEq + Copy>(
    index: &mut SizedIndex<T>,
    before: impl IntoIterator<Item = K>,
    now: impl IntoIterator<Item = K>,
    v: T,
) {
    let before: Vec<K> = before.into_iter().collect();
    let now: Vec<K> = now.into_iter().collect();
    for k in before.iter().filter(|k| !now.contains(k)) {
        index.at_mut(*k).retain(|v_| *v_ != v);
    }
    for k in now.iter().filter(|k| !before.contains(k)) {
        index.at_mut(*k).push(v);
    }
}

/// Tiles covered by a vehicle chassis (considering chassis orientation)
fn chassis_tiles(
    size: (Meters, Meters),
    position: WorldVec2,
    orientation: Direction,
    w: &WorldConfig,
) -> Vec<WorldTileIndex> {
    let (width, length) = size;
    oriented_rectangle_covered_tiles(
        [position.x, position.y],
        width.pixels(w),
        length.pixels(w),
        orientation,
        w,
    )
}

pub fn vehicle_region(position: WorldVec2, w: &WorldConfig) -> WorldRegionIndex {
    let tile = WorldTileIndex::from_(position, w);
    tile.into_(w)
}

pub enum Effect {
    Individual(IndividualIndex, physics::Effect),
    Projectile(ProjectileId, physics::Effect),
    Vehicle(VehicleIndex, VehicleEffect),
}

pub enum VehicleEffect {
    /// Chassis moved or rotated: chassis size, (position, orientation) now and before
    Placement {
        size: (Meters, Meters),
        now: (WorldVec2, Direction),
        before: (WorldVec2, Direction),
    },
}

pub trait IntoIndexEffect<T> {
    fn to_index_effect(&self, value: T) -> Effect;
}

#[cfg(test)]
mod tests {
    use ::tests::{individual::TestIndividual, world::TestWorld};
    use oc_root::{WorldConfig, geo::WorldVec3};

    use super::*;

    #[test]
    fn test_indexes_tile_individuals() {
        // Given
        let w = WorldConfig::new(2, 2);
        let individual = TestIndividual::builder()
            .position(WorldVec3::new(4., 4., 0.))
            .build()
            .make(&w);
        let world = TestWorld::builder()
            .individuals(vec![individual])
            .build()
            .make(&w);

        // When
        let indexes = Indexes::new(&world, &w);

        // Then
        let x0y0 = indexes.tile_individuals(WorldTileIndex(0));
        let x1y0 = indexes.tile_individuals(WorldTileIndex(1));
        let x0y1 = indexes.tile_individuals(WorldTileIndex(2));
        let x1y1 = indexes.tile_individuals(WorldTileIndex(3));

        assert_eq!(x0y0, &vec![IndividualIndex(0)]);
        assert_eq!(x1y0, &vec![IndividualIndex(0)]);
        assert_eq!(x0y1, &vec![IndividualIndex(0)]);
        assert_eq!(x1y1, &vec![IndividualIndex(0)]);
    }

    fn tests1_mod() -> oc_mod::Mod {
        oc_mod::Mod::load(&::tests::utils::workspace_path("mods/tests1"), None).unwrap()
    }

    /// "Tank1" of mods/tests1 (chassis 2.7m x 6.5m)
    fn vehicle(
        mod_: &oc_mod::Mod,
        position: WorldVec3,
        orientation: Direction,
    ) -> oc_vehicle::Vehicle {
        oc_vehicle::Vehicle::new(
            mod_,
            Side::A,
            mod_.vehicle_from_name("Tank1").unwrap().index(),
            oc_mod::illustration::IllustrationIndex(0),
            position,
            vec![],
            orientation,
            None,
        )
    }

    /// 1 pixel per meter and per tile: mods/tests1 "Tank1" chassis (2.7m x 6.5m) covers 4x8 tiles when
    /// facing north, 8x4 when facing est
    fn vehicle_world_config() -> WorldConfig {
        WorldConfig::new(10, 10)
            .with_geo_pixels_per_tile(1)
            .with_geo_pixels_per_meters(1.)
    }

    fn tiles_with_vehicle(indexes: &Indexes, w: &WorldConfig) -> Vec<WorldTileIndex> {
        (0..w.tiles_count())
            .map(WorldTileIndex)
            .filter(|i| !indexes.tile_vehicles(*i).is_empty())
            .collect()
    }

    fn tiles_rect(
        w: &WorldConfig,
        xs: std::ops::RangeInclusive<u64>,
        ys: std::ops::RangeInclusive<u64>,
    ) -> Vec<WorldTileIndex> {
        ys.flat_map(|y| xs.clone().map(move |x| (x, y)))
            .map(|(x, y)| WorldTileIndex::from_(TileXy(Xy(x, y)), w))
            .collect()
    }

    #[test]
    fn test_indexes_tile_vehicles() {
        // Given
        let w = vehicle_world_config();
        let mod_ = tests1_mod();
        let vehicle = vehicle(&mod_, WorldVec3::new(5., 5., 0.), Direction::NORTH);
        let world = TestWorld::builder()
            .mod_(mod_)
            .vehicles(vec![vehicle])
            .build()
            .make(&w);

        // When
        let indexes = Indexes::new(&world, &w);

        // Then
        assert_eq!(
            tiles_with_vehicle(&indexes, &w),
            tiles_rect(&w, 3..=6, 1..=8)
        );
        assert_eq!(
            indexes.region_vehicles(WorldRegionIndex(0)),
            &vec![VehicleIndex(0)]
        );
    }

    #[test]
    fn test_indexes_tile_wrecks() {
        // Given: a wreck at same place than chassis of `test_indexes_tile_vehicles`
        let w = vehicle_world_config();
        let mod_ = tests1_mod();
        let vehicle = vehicle(&mod_, WorldVec3::new(5., 5., 0.), Direction::NORTH);
        let wreck = oc_world::wreck::Wreck::from_vehicle(&vehicle);
        let world = TestWorld::builder()
            .mod_(mod_)
            .wrecks(vec![wreck])
            .build()
            .make(&w);

        // When
        let indexes = Indexes::new(&world, &w);

        // Then
        let tiles: Vec<_> = (0..w.tiles_count())
            .map(WorldTileIndex)
            .filter(|i| !indexes.tile_wrecks(*i).is_empty())
            .collect();
        assert_eq!(tiles, tiles_rect(&w, 3..=6, 1..=8));
        for tile in tiles {
            assert_eq!(indexes.tile_wrecks(tile), &vec![WreckIndex(0)]);
        }
    }

    #[test]
    fn test_indexes_update_vehicle_position() {
        // Given
        let w = vehicle_world_config();
        let mod_ = tests1_mod();
        let before = vehicle(&mod_, WorldVec3::new(5., 5., 0.), Direction::NORTH);
        let world = TestWorld::builder()
            .mod_(mod_)
            .vehicles(vec![before.clone()])
            .build()
            .make(&w);
        let mut indexes = Indexes::new(&world, &w);
        let size = world.mod_.vehicle(before.type_).size;

        // When: rotate to est
        indexes.update_vehicle_position(
            VehicleIndex(0),
            size,
            (WorldVec2::new(5., 5.), Direction::EST),
            (WorldVec2::new(5., 5.), Direction::NORTH),
            &w,
        );

        // Then
        assert_eq!(
            tiles_with_vehicle(&indexes, &w),
            tiles_rect(&w, 1..=8, 3..=6)
        );
        assert!(
            tiles_rect(&w, 0..=9, 0..=9)
                .into_iter()
                .all(|i| indexes.tile_vehicles(i).len() <= 1)
        );
    }

    #[test]
    fn test_indexes_tile_individuals_removed() {
        // Given
        let w = WorldConfig::new(2, 2);
        let individual = TestIndividual::builder()
            .position(WorldVec3::new(4., 4., 0.))
            .build()
            .make(&w);
        let world = TestWorld::builder()
            .individuals(vec![individual])
            .build()
            .make(&w);
        let mut indexes = Indexes::new(&world, &w);

        // When
        indexes.update_individual_position(IndividualIndex(0), [9., 9.], [4., 4.], &w);

        // Then
        let x0y0 = indexes.tile_individuals(WorldTileIndex(0));
        let x1y0 = indexes.tile_individuals(WorldTileIndex(1));
        let x0y1 = indexes.tile_individuals(WorldTileIndex(2));
        let x1y1 = indexes.tile_individuals(WorldTileIndex(3));

        assert_eq!(x0y0, &Vec::<IndividualIndex>::new());
        assert_eq!(x1y0, &Vec::<IndividualIndex>::new());
        assert_eq!(x0y1, &Vec::<IndividualIndex>::new());
        assert_eq!(x1y1, &vec![IndividualIndex(0)]);
    }

    /// Two individuals on the same tile, first one moves 1 pixel inside it: indexes are not
    /// written (a retain then push would reorder same tile individuals)
    #[test]
    fn test_move_within_tile_no_index_change() {
        // Given
        let w = WorldConfig::new(5, 5)
            .with_geo_pixels_per_tile(10)
            .with_proximity_individual_rayon(1);
        let individuals = (0..2)
            .map(|_| {
                TestIndividual::builder()
                    .position(WorldVec3::new(25., 25., 0.))
                    .build()
                    .make(&w)
            })
            .collect();
        let world = TestWorld::builder()
            .individuals(individuals)
            .build()
            .make(&w);
        let mut indexes = Indexes::new(&world, &w);
        let proximity = indexes.proximity_individuals.clone();
        let tiles = indexes.tiles_individuals.clone();

        // When
        indexes.update_individual_position(IndividualIndex(0), [26., 25.], [25., 25.], &w);

        // Then
        assert_eq!(indexes.proximity_individuals.0, proximity);
        assert_eq!(indexes.tiles_individuals.0, tiles);
    }

    #[test]
    fn test_proximity_individuals() {
        // Given
        let w = WorldConfig::new(5, 5)
            .with_geo_pixels_per_tile(1)
            .with_proximity_individual_rayon(1);
        let individual = TestIndividual::builder()
            .position(WorldVec3::new(2., 2., 0.))
            .build()
            .make(&w);
        let world = TestWorld::builder()
            .individuals(vec![individual])
            .build()
            .make(&w);
        let mut indexes = Indexes::new(&world, &w);
        let before = indexes.proximity_individuals.clone();

        // When
        indexes.update_individual_position(IndividualIndex(0), [3., 3.], [2., 2.], &w);
        let after = indexes.proximity_individuals.clone();

        // Then
        assert_eq!(
            before,
            vec![
                // line 0
                vec![],
                vec![],
                vec![],
                vec![],
                vec![],
                // line 1
                vec![],
                vec![IndividualIndex(0)],
                vec![IndividualIndex(0)],
                vec![IndividualIndex(0)],
                vec![],
                // line 2
                vec![],
                vec![IndividualIndex(0)],
                vec![IndividualIndex(0)],
                vec![IndividualIndex(0)],
                vec![],
                // line 3
                vec![],
                vec![IndividualIndex(0)],
                vec![IndividualIndex(0)],
                vec![IndividualIndex(0)],
                vec![],
                // line 4
                vec![],
                vec![],
                vec![],
                vec![],
                vec![]
            ]
        );
        assert_eq!(
            after,
            vec![
                // line 0
                vec![],
                vec![],
                vec![],
                vec![],
                vec![],
                // line 1
                vec![],
                vec![],
                vec![],
                vec![],
                vec![],
                // line 2
                vec![],
                vec![],
                vec![IndividualIndex(0)],
                vec![IndividualIndex(0)],
                vec![IndividualIndex(0)],
                // line 3
                vec![],
                vec![],
                vec![IndividualIndex(0)],
                vec![IndividualIndex(0)],
                vec![IndividualIndex(0)],
                // line 4
                vec![],
                vec![],
                vec![IndividualIndex(0)],
                vec![IndividualIndex(0)],
                vec![IndividualIndex(0)],
            ]
        );
    }
}
