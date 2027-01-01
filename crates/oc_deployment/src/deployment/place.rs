use std::collections::HashMap;

use getset::WithSetters;
use glam::Vec2;
use oc_geo::tile::TileXy;
use oc_mod::vehicle::VehicleIndex;
use oc_root::uuids::SquadUuid;
use oc_root::{WcfgFrom, WorldConfig, material::MaterialKind, physics::Meters};
use oc_root::{geo::WorldVec2, side::BySide};
use oc_utils::index::AtIndex;
use oc_utils::{
    d2::{Direction, Xy, bounding_box},
    polygon::Polygon,
};
use oc_world::{
    interior::Interior, spawn::SpawnZone, tile::Tile, utils::oriented_rectangle_covered_tiles,
};

/// Minimum distance between squads placed out of map places
const SQUAD_SPACING: Meters = Meters(10.);

#[derive(Debug, WithSetters)]
pub struct Placer {
    places: Vec<WorldVec2>,
    assigned: HashMap<SquadUuid, WorldVec2>,
    #[getset(set_with = "pub")]
    orders: BySide<OrderPolicy>,
    /// Map interiors, where vehicles can't be placed
    #[getset(set_with = "pub")]
    interiors: Vec<Interior>,
}

/// Chassis corners, walking around it, as a polygon
struct Chassis([WorldVec2; 4]);

impl Placer {
    pub fn new(places: Vec<WorldVec2>) -> Self {
        Self {
            places,
            assigned: HashMap::default(),
            orders: BySide::default(),
            interiors: vec![],
        }
    }

    pub fn with_assigned(mut self, places: Vec<(SquadUuid, WorldVec2)>) -> Self {
        self.assigned = places.into_iter().collect();
        self
    }

    #[allow(clippy::too_many_arguments)]
    pub fn place(
        &self,
        w: &WorldConfig,
        mod_: &oc_mod::Mod,
        tiles: &[Tile],
        spawns: &[SpawnZone],
        uuid: SquadUuid,
        occupied: &[WorldVec2],
        policy: &PlacementPolicy,
    ) -> WorldVec2 {
        let fits = |p: WorldVec2| policy.fits(w, mod_, tiles, spawns, &self.interiors, p);

        // If placer already know a place for the squad, us it
        // (only if it is in an owned spawn zone)
        if let Some(place) = self.assigned.get(&uuid)
            && fits(*place)
        {
            return *place;
        }

        // Elsewhere, pick randomly a free place in available spawn zone
        let candidates: Vec<&WorldVec2> = self
            .places
            .iter()
            .filter(|p| policy.free(w, mod_, **p, occupied) && fits(**p))
            .collect();
        if let Some(place) = fastrand::choice(candidates) {
            return *place;
        }

        // No free place: search a tile of owned spawn zones, far enough from other squads, where
        // squad fits (checked last and lazily because it is costly for vehicles)
        let spacing = policy.spacing(w, mod_);
        let mut candidates: Vec<WorldVec2> = spawns
            .iter()
            .flat_map(|s| tiles_centers(w, s))
            .filter(|p| occupied.iter().all(|o| o.distance(*p) >= spacing))
            .collect();
        fastrand::shuffle(&mut candidates);
        if let Some(place) = candidates.into_iter().find(|p| fits(*p)) {
            return place;
        }

        // No room left: use the start of an owned spawn zone (zones can start on map border)
        let start = spawns
            .first()
            .map(|s| s.start)
            .expect("Side must own at least one spawn zone");
        in_map(w, start)
    }

    pub fn orders(
        &self,
        _w: &oc_root::WorldConfig,
        _mod_: &oc_mod::Mod,
        snapshot: &oc_world::snapshot::Snapshot,
        squad: &oc_individual::squad::Squad,
    ) -> Vec<oc_individual::order::Order> {
        let policy = &self.orders[squad.side];

        if matches!(policy, OrderPolicy::None) {
            return vec![];
        }

        let opposite_side = squad.side.opposite();
        let nearest_enemy = snapshot
            .individuals
            .iter()
            .filter(|individual| individual.side == opposite_side)
            .min_by(|a, b| {
                let da = WorldVec2::from(a.position) - squad.position;
                let db = WorldVec2::from(b.position) - squad.position;
                (da.x * da.x + da.y * da.y).total_cmp(&(db.x * db.x + db.y * db.y))
            });

        let direction = match nearest_enemy {
            Some(individual) => {
                Direction::from_points2d(squad.position.into(), individual.position.into())
            }
            None => oc_utils::d2::Direction::default(),
        };

        vec![match policy {
            OrderPolicy::None => unreachable!(),
            OrderPolicy::Hide => oc_individual::order::Order::Hide(direction),
            OrderPolicy::Defend => oc_individual::order::Order::Defend(direction),
        }]
    }
}

/// How a squad is placed on the map
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum PlacementPolicy {
    Squad,
    Vehicle {
        type_: VehicleIndex,
        direction: Direction,
    },
}

impl From<&oc_vehicle::Vehicle> for PlacementPolicy {
    fn from(vehicle: &oc_vehicle::Vehicle) -> Self {
        Self::Vehicle {
            type_: vehicle.type_,
            direction: vehicle.chassis_direction,
        }
    }
}

impl PlacementPolicy {
    /// True if squad can be placed at `position` regarding owned `spawns` and `tiles`. Vehicles can't be placed in `interiors`.
    #[allow(clippy::too_many_arguments)]
    pub fn fits(
        &self,
        w: &WorldConfig,
        mod_: &oc_mod::Mod,
        tiles: &[Tile],
        spawns: &[SpawnZone],
        interiors: &[Interior],
        position: WorldVec2,
    ) -> bool {
        let inside = |p: WorldVec2| spawns.iter().any(|s| s.contains(p));
        match self {
            PlacementPolicy::Squad => inside(position),
            PlacementPolicy::Vehicle { type_, direction } => {
                let (width, length) = mod_.vehicle(*type_).size;
                let (width, length) = (width.pixels(w), length.pixels(w));
                let corners = chassis_corners(position, width, length, *direction);
                corners.into_iter().all(inside)
                    && !interiors
                        .iter()
                        .any(|interior| Chassis(corners).overlaps(interior))
                    && oriented_rectangle_covered_tiles(
                        [position.x, position.y],
                        width,
                        length,
                        *direction,
                        w,
                    )
                    .into_iter()
                    .all(|i| !tiles.at(i).allow.deny(MaterialKind::Vehicle))
            }
        }
    }

    /// Minimum distance (pixels) from other squads when searching a place out of map places
    pub fn spacing(&self, w: &WorldConfig, mod_: &oc_mod::Mod) -> f32 {
        match self {
            PlacementPolicy::Squad => SQUAD_SPACING.pixels(w),
            PlacementPolicy::Vehicle { type_, .. } => {
                let size = mod_.vehicle(*type_).size;
                // Considering the chassis can be rotated, keep at least its length from others
                size.0.pixels(w).max(size.1.pixels(w))
            }
        }
    }

    /// True if `position` is not too close of `occupied` places
    pub fn free(
        &self,
        w: &WorldConfig,
        mod_: &oc_mod::Mod,
        position: WorldVec2,
        occupied: &[WorldVec2],
    ) -> bool {
        match self {
            PlacementPolicy::Squad => !occupied.contains(&position),
            PlacementPolicy::Vehicle { .. } => {
                let spacing = self.spacing(w, mod_);
                occupied.iter().all(|o| o.distance(position) >= spacing)
            }
        }
    }
}

/// `position` moved, if needed, on the nearest map tile center
fn in_map(w: &WorldConfig, position: WorldVec2) -> WorldVec2 {
    let tile = w.geo_pixels_per_tile() as f32;
    let (width, height) = (
        w.world_width() as f32 * tile,
        w.world_height() as f32 * tile,
    );
    WorldVec2::new(
        position.x.clamp(tile / 2., width - tile / 2.),
        position.y.clamp(tile / 2., height - tile / 2.),
    )
}

/// Corners (walking around it) of a `width` x `length` rectangle centered on `center` and oriented
/// along `direction`
fn chassis_corners(
    center: WorldVec2,
    width: f32,
    length: f32,
    direction: Direction,
) -> [WorldVec2; 4] {
    let center = Vec2::from(center);
    let forward = Vec2::new(direction.x, direction.y)
        .try_normalize()
        .unwrap_or(Vec2::new(Direction::NORTH.x, Direction::NORTH.y));
    let lateral = forward.perp();
    let (forward, lateral) = (forward * length / 2., lateral * width / 2.);
    [
        center + forward + lateral,
        center + forward - lateral,
        center - forward - lateral,
        center - forward + lateral,
    ]
    .map(|p| WorldVec2::new(p.x, p.y))
}

impl Polygon for Chassis {
    fn points(&self) -> &[WorldVec2] {
        &self.0
    }
}

/// Center of tiles inside the bounding box of `zone`
fn tiles_centers(w: &WorldConfig, zone: &SpawnZone) -> Vec<WorldVec2> {
    if zone.points.is_empty() {
        return vec![];
    }
    let (min, max) = bounding_box(zone.points.iter().map(|p| Vec2::from(*p).max(Vec2::ZERO)));
    let TileXy(Xy(min_x, min_y)) = TileXy::from_(WorldVec2::new(min.x, min.y), w);
    let TileXy(Xy(max_x, max_y)) = TileXy::from_(WorldVec2::new(max.x, max.y), w);
    let max_x = max_x.min(w.world_width().saturating_sub(1));
    let max_y = max_y.min(w.world_height().saturating_sub(1));

    (min_y..=max_y)
        .flat_map(|y| (min_x..=max_x).map(move |x| TileXy(Xy(x, y))))
        .map(|xy| xy.center(w))
        .collect()
}

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, serde_derive::Deserialize)]
pub enum OrderPolicy {
    None,
    #[default]
    Hide,
    Defend,
}

impl OrderPolicy {
    /// Name of the policy as command line argument value (like `--order-a hide`)
    pub fn arg_name(&self) -> &'static str {
        match self {
            OrderPolicy::None => "none",
            OrderPolicy::Hide => "hide",
            OrderPolicy::Defend => "defend",
        }
    }
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use oc_geo::tile::WorldTileIndex;
    use oc_mod::{Mod, nature::NatureIndex};
    use oc_world::spawn::SpawnZoneName;

    use super::*;

    /// 30x30 tiles world (1 tile per meter), all tiles allowing vehicles except tile (15, 15)
    fn world() -> (WorldConfig, Vec<Tile>, Mod) {
        let path = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../mods/tests1");
        let mod_ = Mod::load(&path, None).unwrap();
        let w = WorldConfig::new(30, 30);
        let denied = WorldTileIndex::from_(TileXy(Xy(15, 15)), &w);
        let tiles = (0..w.tiles_count())
            .map(|i| {
                let mut traversability = mod_.nature(NatureIndex(0)).traversability.clone();
                traversability.vehicle = WorldTileIndex(i) != denied;
                Tile::new(WorldTileIndex(i), NatureIndex(0), 0, traversability)
            })
            .collect();
        (w, tiles, mod_)
    }

    fn spawns(w: &WorldConfig) -> Vec<SpawnZone> {
        let size = (w.world_width() * w.geo_pixels_per_tile()) as f32;
        vec![SpawnZone {
            name: SpawnZoneName::new("all"),
            start: WorldVec2::new(0., 0.),
            points: vec![
                WorldVec2::new(0., 0.),
                WorldVec2::new(size, 0.),
                WorldVec2::new(size, size),
                WorldVec2::new(0., size),
            ],
        }]
    }

    fn tile_center(w: &WorldConfig, x: u64, y: u64) -> WorldVec2 {
        let [px, py] = TileXy(Xy(x, y)).point(w);
        let half = w.geo_pixels_per_tile() as f32 / 2.;
        WorldVec2::new(px + half, py + half)
    }

    fn tank(mod_: &Mod) -> PlacementPolicy {
        let type_ = mod_.vehicle_from_name("Tank1").unwrap().index();
        let vehicle = oc_vehicle::Vehicle::new(
            mod_,
            oc_root::side::Side::A,
            type_,
            oc_mod::illustration::IllustrationIndex(0),
            WorldVec2::new(0., 0.).extend(0.),
            vec![],
            Direction::NORTH,
            None,
        );
        PlacementPolicy::from(&vehicle)
    }

    #[test]
    fn vehicle_fits_on_tiles_allowing_vehicles_only() {
        // Given
        let (w, tiles, mod_) = world();
        let spawns = spawns(&w);
        let policy = tank(&mod_);

        // Then: chassis (2.7m x 6.5m) covers the denied tile
        assert!(!policy.fits(&w, &mod_, &tiles, &spawns, &[], tile_center(&w, 15, 15)));
        assert!(!policy.fits(&w, &mod_, &tiles, &spawns, &[], tile_center(&w, 15, 18)));
        // Chassis beside the denied tile
        assert!(policy.fits(&w, &mod_, &tiles, &spawns, &[], tile_center(&w, 15, 20)));
        assert!(policy.fits(&w, &mod_, &tiles, &spawns, &[], tile_center(&w, 5, 15)));
        // Chassis out of spawn zone
        assert!(!policy.fits(&w, &mod_, &tiles, &spawns, &[], tile_center(&w, 5, 1)));
        // Squad ignores chassis
        let squad = PlacementPolicy::Squad;
        assert!(squad.fits(&w, &mod_, &tiles, &spawns, &[], tile_center(&w, 15, 15)));
        assert!(squad.fits(&w, &mod_, &tiles, &spawns, &[], tile_center(&w, 5, 1)));
    }

    /// Interior covering tiles from (x1, y1) to (x2, y2) centers
    fn interior(w: &WorldConfig, (x1, y1): (u64, u64), (x2, y2): (u64, u64)) -> Interior {
        let (a, b) = (tile_center(w, x1, y1), tile_center(w, x2, y2));
        Interior::new(
            0,
            a,
            vec![a, WorldVec2::new(b.x, a.y), b, WorldVec2::new(a.x, b.y)],
            1.,
            1.,
            None,
        )
    }

    #[test]
    fn vehicle_does_not_fit_in_interiors() {
        // Given
        let (w, tiles, mod_) = world();
        let spawns = spawns(&w);
        let policy = tank(&mod_);
        // Big interior around (5, 5), small one (inside chassis) at (20, 20)
        let interiors = [
            interior(&w, (2, 2), (8, 8)),
            interior(&w, (20, 20), (20, 21)),
        ];

        // Then
        assert!(!policy.fits(
            &w,
            &mod_,
            &tiles,
            &spawns,
            &interiors,
            tile_center(&w, 5, 5)
        ));
        // Chassis partially in the interior
        assert!(!policy.fits(
            &w,
            &mod_,
            &tiles,
            &spawns,
            &interiors,
            tile_center(&w, 9, 5)
        ));
        // Interior smaller than the chassis
        assert!(!policy.fits(
            &w,
            &mod_,
            &tiles,
            &spawns,
            &interiors,
            tile_center(&w, 20, 20)
        ));
        assert!(policy.fits(
            &w,
            &mod_,
            &tiles,
            &spawns,
            &interiors,
            tile_center(&w, 25, 10)
        ));
        // Squads can be placed in interiors
        let squad = PlacementPolicy::Squad;
        assert!(squad.fits(
            &w,
            &mod_,
            &tiles,
            &spawns,
            &interiors,
            tile_center(&w, 5, 5)
        ));
    }

    #[test]
    fn placer_does_not_place_vehicle_in_interior() {
        // Given
        let (w, tiles, mod_) = world();
        let spawns = spawns(&w);
        let inside = tile_center(&w, 5, 5);
        let outside = tile_center(&w, 25, 10);
        let placer =
            Placer::new(vec![inside, outside]).with_interiors(vec![interior(&w, (2, 2), (8, 8))]);

        // When
        let squad = SquadUuid::new_v4();
        let position = placer.place(&w, &mod_, &tiles, &spawns, squad, &[], &tank(&mod_));

        // Then
        assert_eq!(position, outside);
    }

    #[test]
    fn placer_place_vehicle_where_chassis_fits() {
        // Given
        let (w, tiles, mod_) = world();
        let spawns = spawns(&w);
        let denied = tile_center(&w, 15, 15);
        let allowed = tile_center(&w, 5, 15);
        let placer = Placer::new(vec![denied, allowed]);

        // When
        let squad = SquadUuid::new_v4();
        let position = placer.place(&w, &mod_, &tiles, &spawns, squad, &[], &tank(&mod_));

        // Then
        assert_eq!(position, allowed);
    }

    #[test]
    fn placer_search_vehicle_place_when_no_place_fits() {
        // Given
        let (w, tiles, mod_) = world();
        let spawns = spawns(&w);
        let policy = tank(&mod_);
        let placer = Placer::new(vec![tile_center(&w, 15, 15)]);

        // When
        let squad = SquadUuid::new_v4();
        let position = placer.place(&w, &mod_, &tiles, &spawns, squad, &[], &policy);

        // Then
        assert!(policy.fits(&w, &mod_, &tiles, &spawns, &[], position));
    }

    #[test]
    fn placer_spreads_squads_when_no_place_is_free() {
        // Given: no map place at all
        let (w, tiles, mod_) = world();
        let spawns = spawns(&w);
        let placer = Placer::new(vec![]);
        let policy = PlacementPolicy::Squad;

        // When
        let mut occupied = vec![];
        for _ in 0..5 {
            let squad = SquadUuid::new_v4();
            let position = placer.place(&w, &mod_, &tiles, &spawns, squad, &occupied, &policy);
            occupied.push(position);
        }

        // Then: squads are in the spawn zone and spaced
        let spacing = policy.spacing(&w, &mod_);
        for (i, a) in occupied.iter().enumerate() {
            assert!(policy.fits(&w, &mod_, &tiles, &spawns, &[], *a));
            for b in &occupied[i + 1..] {
                assert!(a.distance(*b) >= spacing, "{a:?} too close of {b:?}");
            }
        }
    }

    #[test]
    fn placer_last_resort_position_is_in_map() {
        // Given: one tile zone starting at the map bottom right corner, its only tile occupied
        let (w, tiles, mod_) = world();
        let size = (w.world_width() * w.geo_pixels_per_tile()) as f32;
        let tile = w.geo_pixels_per_tile() as f32;
        let spawns = vec![SpawnZone {
            name: SpawnZoneName::new("corner"),
            start: WorldVec2::new(size, size),
            points: vec![
                WorldVec2::new(size, size),
                WorldVec2::new(size - tile, size),
                WorldVec2::new(size - tile, size - tile),
                WorldVec2::new(size, size - tile),
            ],
        }];
        let occupied = vec![tile_center(&w, 29, 29)];
        let placer = Placer::new(vec![]);

        // When
        let squad = SquadUuid::new_v4();
        let policy = PlacementPolicy::Squad;
        let position = placer.place(&w, &mod_, &tiles, &spawns, squad, &occupied, &policy);

        // Then
        assert!(
            position.x < size && position.y < size,
            "{position:?} out of map"
        );
        assert!(WorldTileIndex::from_(position, &w).0 < w.tiles_count());
    }
}
