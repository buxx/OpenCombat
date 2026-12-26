use oc_geo::{
    region::WorldRegionIndex,
    tile::{TileXy, WorldTileIndex},
};
use oc_mod::nature::Traversability;
use oc_mod::{Mod, nature::NatureIndex};
use oc_physics::{Force, IgnoreSide, Physic, collision::Material, volume::Volume};
use oc_root::{
    WcfgInto, WorldConfig,
    geo::{WorldVec2, WorldVec3},
    material::MaterialKind,
    physics::Meters,
};
use oc_utils::{
    d2::{Direction, Xy},
    polygon::Polygon,
};

use crate::{World, interior::Interior, navmesh::Walls};
use derive_more::Constructor;

const DEPTH: f32 = 10_000.;

#[oc_derive::archivable]
#[derive(Debug, Clone, PartialEq)]
pub struct Tile {
    pub i: WorldTileIndex, // Should not be necessary, but oc_physics::step must take a reference ...
    pub nature: NatureIndex,
    pub z: u8,
    // Copy it from nature for performance consideration.
    // If it use too much RAM, consider read it through Mod
    pub allow: Traversability,
    /// Height, above `z`, of the last floor of the interior containing this tile.
    pub floor_z: Meters,
}

impl Tile {
    /// Tile out of any interior floor
    pub fn new(i: WorldTileIndex, nature: NatureIndex, z: u8, allow: Traversability) -> Self {
        Self {
            i,
            nature,
            z,
            allow,
            floor_z: Meters::ZERO,
        }
    }

    pub fn with_floor_z(mut self, value: Meters) -> Self {
        self.floor_z = value;
        self
    }

    // Apply changes on this tile according to given AlteredTile
    pub fn alter(&mut self, altered: &AlteredTile, mod_: &Mod) {
        self.nature = altered.nature;
        self.allow = mod_.nature(altered.nature).traversability.clone();
        // FIXME BS NOW: I'm not sure about that; altered tile here is for roof
        // Destroyed floor collapses
        self.floor_z = Meters::ZERO;
    }

    /// Ground altitude (pixels)
    pub fn z_pixels(&self, w: &WorldConfig) -> f32 {
        w.z_to_pixels(self.z)
    }

    /// Altitude (pixels) where individuals stand: ground or interior last floor
    pub fn physic_z_pixels(&self, w: &WorldConfig) -> f32 {
        self.z_pixels(w) + self.floor_z.pixels(w)
    }
}

/// Set [`Tile::floor_z`] of tiles (whose center is) contained by an interior, from its last floor
pub fn apply_floors(w: &WorldConfig, tiles: &mut [Tile], interiors: &[Interior]) {
    for interior in interiors.iter().filter(|i| i.floors > 1) {
        let floor_z = interior.floor_z();
        let points = interior.points();

        let min = |f: fn(&WorldVec2) -> f32| points.iter().map(f).fold(f32::INFINITY, f32::min);
        let max = |f: fn(&WorldVec2) -> f32| points.iter().map(f).fold(0., f32::max);
        let tile = |pixels: f32| pixels.max(0.) as u64 / w.geo_pixels_per_tile();
        let start = TileXy(Xy(tile(min(|p| p.x)), tile(min(|p| p.y)))).clamped(w);
        let end = TileXy(Xy(tile(max(|p| p.x)), tile(max(|p| p.y)))).clamped(w);

        for y in start.0.1..=end.0.1 {
            for x in start.0.0..=end.0.0 {
                let xy = TileXy(Xy(x, y));
                if !interior.contains(xy.center(w)) {
                    continue;
                }
                let i: WorldTileIndex = xy.into_(w);
                if let Some(tile) = tiles.get_mut(i.0 as usize) {
                    tile.floor_z = floor_z;
                }
            }
        }
    }
}

pub trait AsTiles {
    fn as_tiles<'a>(&self, world: &'a World) -> Vec<(WorldTileIndex, &'a Tile)>;
}

impl AsTiles for WorldRegionIndex {
    fn as_tiles<'a>(&self, world: &'a World) -> Vec<(WorldTileIndex, &'a Tile)> {
        world.region_tiles(*self)
    }
}

pub trait IntoTiles {
    fn to_tiles(&self, world: &World) -> Vec<(WorldTileIndex, Tile)>;
}

impl IntoTiles for WorldRegionIndex {
    fn to_tiles(&self, world: &World) -> Vec<(WorldTileIndex, Tile)> {
        let tiles = self.as_tiles(world);
        tiles.into_iter().map(|(i, t)| (i, t.clone())).collect()
    }
}

impl Material for Tile {
    fn kind(&self) -> Option<oc_root::material::MaterialKind> {
        None
    }
}

impl Physic for Tile {
    fn position(&self, w: &WorldConfig) -> WorldVec3 {
        let xy: TileXy = self.i.into_(w);
        let point = xy.point(w);
        tracing::trace!(name="DEBUG", i=?self.i, xy=?xy, point=?point);
        WorldVec3::new(point[0], point[1], self.physic_z_pixels(w))
    }

    fn forces(&self, _: &WorldConfig) -> &Vec<Force> {
        static EMPTY: Vec<Force> = vec![];
        &EMPTY
    }

    fn volumes(
        &self,
        ref_: WorldVec3,
        include_underground: bool,
        w: &WorldConfig,
        mod_: &Mod,
    ) -> Vec<(Volume, Traversability, Direction)> {
        tracing::trace!(name = "tile-volume", ref_ = ?ref_);
        let nature = mod_.nature(self.nature);
        let exceedance = nature.z.0 * w.geo_pixels_per_meters();
        // `ref_` is at the interior last floor (see `position`), if any
        let floor = self.floor_z.pixels(w);

        // Tile "ground" (until interior last floor). Always not traversable.
        let ground = (
            Volume::Cube {
                x: ref_.x,
                y: ref_.y,
                z: -DEPTH,
                width: w.geo_pixels_per_tile() as f32,
                height: w.geo_pixels_per_tile() as f32,
                depth: DEPTH + ref_.z,
            },
            Traversability::none(),
            Direction::IDENTITY,
        );
        // Tile nature (hedge part for example). With an interior floor, it starts from the real
        // ground: objects ignoring underground (like vehicles) still collide with walls.
        let nature = (
            Volume::Cube {
                x: ref_.x,
                y: ref_.y,
                z: ref_.z - floor,
                width: w.geo_pixels_per_tile() as f32,
                height: w.geo_pixels_per_tile() as f32,
                depth: floor + exceedance,
            },
            // TODO: perf test with reference ?
            nature.traversability.clone(),
            Direction::IDENTITY,
        );

        match include_underground {
            true => vec![ground, nature],
            false => vec![nature],
        }
    }

    fn intercept(&self, kind: MaterialKind, mod_: &Mod) -> f32 {
        let nature = mod_.nature(self.nature);
        match kind {
            MaterialKind::Projectile => nature.intercept.projectile.probability(),
            MaterialKind::Individual => 0.0,
            MaterialKind::Vehicle => 0.0,
        }
    }

    fn ignore_side(&self) -> IgnoreSide {
        IgnoreSide::None
    }

    fn collision_ignorable(&self) -> bool {
        true
    }

    fn side(&self) -> Option<oc_root::side::Side> {
        None
    }

    /// Only individuals stand on interiors floor: vehicles stay on the ground
    fn apply_z(&self, w: &WorldConfig, kind: Option<MaterialKind>) -> Option<f32> {
        match kind {
            Some(MaterialKind::Individual) => Some(self.physic_z_pixels(w)),
            _ => Some(self.z_pixels(w)),
        }
    }
}

impl Walls for Vec<Tile> {
    fn as_walls(&self, mod_: &Mod) -> Vec<bool> {
        self.iter()
            .map(|tile| {
                // FIXME: When vehicle, will need same but for vehicle
                mod_.nature(tile.nature)
                    .traversability
                    .deny(MaterialKind::Individual)
            })
            .collect::<Vec<bool>>()
    }
}

#[oc_derive::archivable]
#[derive(Debug, Clone, PartialEq, Constructor)]
pub struct AlteredTile {
    pub i: WorldTileIndex, // Should not be necessary, but oc_physics::step must take a reference ...
    pub nature: NatureIndex,
}

#[cfg(test)]
mod test {
    use std::path::PathBuf;

    use super::*;
    use oc_root::{WcfgFrom, physics::MetersSeconds, side::Side, utils::Frequency};
    use oc_utils::index::AtIndex;

    struct MyObject(WorldVec3, Vec<Force>);
    #[derive(Debug, Clone, Copy, serde::Serialize, PartialEq)]
    struct MyObjectId(usize);

    impl Physic for MyObject {
        fn position(&self, _: &WorldConfig) -> WorldVec3 {
            self.0
        }
        fn forces(&self, _: &WorldConfig) -> &Vec<Force> {
            &self.1
        }

        fn volumes(
            &self,
            ref_: WorldVec3,
            _: bool,
            _: &WorldConfig,
            _: &Mod,
        ) -> Vec<(Volume, Traversability, Direction)> {
            vec![(
                Volume::Point {
                    x: ref_.x,
                    y: ref_.y,
                    z: ref_.z,
                },
                Traversability::all(),
                Direction::IDENTITY,
            )]
        }

        fn ignore_side(&self) -> IgnoreSide {
            IgnoreSide::None
        }

        fn side(&self) -> Option<Side> {
            None
        }
    }

    impl Material for MyObject {
        fn kind(&self) -> Option<MaterialKind> {
            Some(MaterialKind::Projectile)
        }
    }
    fn workspace_root() -> PathBuf {
        std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .parent()
            .unwrap()
            .parent()
            .unwrap()
            .to_path_buf()
    }

    #[test]
    fn test_collision_on_tile_zero_z() {
        tracing_subscriber::fmt()
            .with_target(false)
            .with_env_filter(
                tracing_subscriber::EnvFilter::builder()
                    .with_default_directive(tracing::level_filters::LevelFilter::TRACE.into())
                    .from_env()
                    .unwrap(),
            )
            .init();

        // Given
        let mod_ = Mod::load(&workspace_root().join("mods/tests1"), None).unwrap();
        let w = WorldConfig::new(10, 10)
            .with_physics_tick(Frequency::new(1.0))
            .with_geo_pixels_per_meters(10.)
            .with_geo_pixels_per_tile(5);
        let from = glam::Vec3::new(0., 0., 10.);
        let to = glam::Vec3::new(10., 10., 0.);
        let direction = (to - from).normalize_or_zero();
        let direction = WorldVec3::new(direction.x, direction.y, direction.z);

        let speed = MetersSeconds(1000.0);
        let force = Force::Translation(direction, speed);
        // Use `Tile` because we want test volumes
        let tiles: Vec<Tile> = (0..(10 * 10))
            .map(|i| Tile::new(WorldTileIndex(i), NatureIndex(0), 0, Traversability::all()))
            .collect();
        let object = MyObject([0.0, 0.0, 10.0].into(), vec![force]);
        let objects = |xy| -> Vec<(MyObjectId, &dyn Physic)> {
            let tile = WorldTileIndex::from_(TileXy(xy), &w);
            vec![(MyObjectId(1), tiles.at(tile) as &dyn Physic)]
        };

        // When
        let (position, forces, events): (
            WorldVec3,
            Vec<Force>,
            Vec<oc_physics::Event<MyObjectId>>,
        ) = oc_physics::step(
            &w,
            w.physics_tick().period().0,
            &mod_,
            (MyObjectId(0), &object),
            objects,
            |_| vec![],
        );

        // Then
        let expected_position: WorldVec3 = [10.0, 10.0, 0.0].into();
        assert_eq!(position, expected_position); // x axis hit first, at MySubject (x) 2.0 (position) + 2.0 (width)
        assert_eq!(forces, Vec::<Force>::new());
        assert_eq!(
            events,
            vec![oc_physics::Event::Collision(
                MyObjectId(0),
                MyObjectId(1),
                Default::default()
            )]
        );
    }

    /// 10x10 tiles world of 1 meter tiles, ground z 2 (0.2 meters)
    fn floors_world() -> (WorldConfig, Vec<Tile>) {
        let w = WorldConfig::new(10, 10)
            .with_geo_pixels_per_meters(5.)
            .with_geo_pixels_per_tile(5)
            .with_geo_meters_per_z(Meters(0.1));
        let tiles = (0..100)
            .map(|i| Tile::new(WorldTileIndex(i), NatureIndex(0), 2, Traversability::all()))
            .collect();
        (w, tiles)
    }

    /// Interior covering tiles from `(x1, y1)` to `(x2, y2)` (included)
    fn floors_interior(
        w: &WorldConfig,
        (x1, y1): (u64, u64),
        (x2, y2): (u64, u64),
        floors: u8,
    ) -> Interior {
        let px = |v: u64| (v * w.geo_pixels_per_tile()) as f32;
        let points = vec![
            WorldVec2::new(px(x1), px(y1)),
            WorldVec2::new(px(x2 + 1), px(y1)),
            WorldVec2::new(px(x2 + 1), px(y2 + 1)),
            WorldVec2::new(px(x1), px(y2 + 1)),
        ];
        Interior::new(0, points[0], points, 0., 0., None).with_floors(floors, Meters(3.))
    }

    fn floor_z_at(w: &WorldConfig, tiles: &[Tile], x: u64, y: u64) -> Meters {
        let i: WorldTileIndex = TileXy(Xy(x, y)).into_(w);
        tiles.at(i).floor_z
    }

    #[test]
    fn test_apply_floors() {
        // Given: interiors of 1 floor, 2 floors and 3 floors
        let (w, mut tiles) = floors_world();
        let interiors = vec![
            floors_interior(&w, (0, 0), (1, 1), 1),
            floors_interior(&w, (3, 0), (4, 1), 2),
            floors_interior(&w, (6, 6), (8, 8), 3),
        ];

        // When
        apply_floors(&w, &mut tiles, &interiors);

        // Then
        assert_eq!(floor_z_at(&w, &tiles, 0, 0), Meters(0.));
        assert_eq!(floor_z_at(&w, &tiles, 1, 1), Meters(0.));
        assert_eq!(floor_z_at(&w, &tiles, 3, 0), Meters(3.));
        assert_eq!(floor_z_at(&w, &tiles, 4, 1), Meters(3.));
        assert_eq!(floor_z_at(&w, &tiles, 6, 6), Meters(6.));
        assert_eq!(floor_z_at(&w, &tiles, 8, 8), Meters(6.));
        // Out of interiors
        assert_eq!(floor_z_at(&w, &tiles, 5, 0), Meters(0.));
        assert_eq!(floor_z_at(&w, &tiles, 9, 9), Meters(0.));
        assert_eq!(floor_z_at(&w, &tiles, 5, 5), Meters(0.));
        let raised = tiles.iter().filter(|t| t.floor_z != Meters::ZERO).count();
        assert_eq!(raised, 4 + 9);
    }

    #[test]
    fn test_altered_tile_floor_collapses() {
        // Given
        let mod_ = Mod::load(&workspace_root().join("mods/tests1"), None).unwrap();
        let (w, mut tiles) = floors_world();
        apply_floors(&w, &mut tiles, &[floors_interior(&w, (6, 6), (8, 8), 3)]);
        let i: WorldTileIndex = TileXy(Xy(7, 7)).into_(&w);
        let debris = mod_.nature_index("BrickWallDebris").unwrap();

        // When
        tiles[i.0 as usize].alter(&AlteredTile::new(i, debris), &mod_);

        // Then
        assert_eq!(floor_z_at(&w, &tiles, 7, 7), Meters::ZERO);
        assert_eq!(floor_z_at(&w, &tiles, 6, 6), Meters(6.));
    }

    #[test]
    fn test_floor_position_and_apply_z() {
        // Given: ground at 0.2 meters, last floor 6 meters above
        let (w, _) = floors_world();
        let tile = |floor_z| {
            Tile::new(WorldTileIndex(11), NatureIndex(0), 2, Traversability::all())
                .with_floor_z(Meters(floor_z))
        };
        let ground = 0.2 * 5.;
        let floor = ground + 6. * 5.;

        // Then
        assert_eq!(tile(0.).physic_z_pixels(&w), ground);
        assert_eq!(tile(6.).physic_z_pixels(&w), floor);
        assert_eq!(tile(6.).z_pixels(&w), ground);
        assert_eq!(tile(6.).position(&w), WorldVec3::new(5., 5., floor));
        assert_eq!(tile(0.).position(&w), WorldVec3::new(5., 5., ground));
        // Individuals stand on the floor, vehicles stay on the ground
        let individual = Some(MaterialKind::Individual);
        let vehicle = Some(MaterialKind::Vehicle);
        assert_eq!(tile(6.).apply_z(&w, individual), Some(floor));
        assert_eq!(tile(6.).apply_z(&w, vehicle), Some(ground));
        assert_eq!(tile(0.).apply_z(&w, individual), Some(ground));
    }

    #[test]
    fn test_floor_volumes() {
        // Given: a wall (2.5 meters) tile with last floor 6 meters above ground
        let mod_ = Mod::load(&workspace_root().join("mods/tests1"), None).unwrap();
        let (w, _) = floors_world();
        let wall = mod_.nature_index("BrickWall").unwrap();
        let allow = mod_.nature(wall).traversability.clone();
        let tile = Tile::new(WorldTileIndex(11), wall, 2, allow).with_floor_z(Meters(6.));
        let (ground, floor) = (0.2 * 5., (0.2 + 6.) * 5.);

        // When
        let volumes = tile.volumes(tile.position(&w), true, &w, &mod_);

        // Then: ground block until the floor, wall from the ground to its height above the floor
        let cube = |volume: &Volume| match volume {
            Volume::Cube { z, depth, .. } => (*z, *z + *depth),
            Volume::Point { .. } => unreachable!(),
        };
        assert_eq!(volumes.len(), 2);
        assert_eq!(cube(&volumes[0].0).1, floor);
        assert!(!volumes[0].1.allow(MaterialKind::Projectile));
        assert_eq!(cube(&volumes[1].0), (ground, floor + 2.5 * 5.));
        assert!(!volumes[1].1.allow(MaterialKind::Projectile));
    }

    #[test]
    fn test_z_pixels() {
        let w = WorldConfig::new(10, 10).with_geo_pixels_per_meters(10.);
        let tile = |z| Tile::new(WorldTileIndex(0), NatureIndex(0), z, Traversability::all());

        assert_eq!(tile(0).z_pixels(&w), 0.);
        assert_eq!(
            tile(255).z_pixels(&w),
            255. * w.geo_meters_per_z().0 * w.geo_pixels_per_meters()
        );
    }
}
