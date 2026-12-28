use oc_geo::tile::TileXy;
use oc_geo::{region::WorldRegionIndex, tile::WorldTileIndex};
use oc_individual::IndividualIndex;
use oc_physics::Force;
use oc_root::geo::WorldVec3;
use oc_root::physics::MetersSeconds;
use oc_root::side::Side;
use oc_root::{WcfgInto, WorldConfig};

#[oc_derive::archivable]
#[derive(Clone, Debug, PartialEq)]
pub struct Bullet {
    pub position: WorldVec3,
    pub origin: WorldVec3,
    pub side: Side,
    pub tile: WorldTileIndex,
    pub region: WorldRegionIndex,
    pub forces: Vec<Force>,
    pub speed: MetersSeconds,
    pub shooter: Option<IndividualIndex>,
}

impl Bullet {
    pub fn new(
        position: WorldVec3,
        side: Side,
        direction: WorldVec3,
        speed: MetersSeconds,
        shooter: Option<IndividualIndex>,
        w: &WorldConfig,
    ) -> Self {
        let tile: TileXy = position.into_(w);
        let tile: WorldTileIndex = tile.into_(w);
        let region: WorldRegionIndex = tile.into_(w);

        Self {
            position,
            origin: position,
            side,
            tile,
            region,
            forces: vec![Force::Translation(direction, speed)],
            speed,
            shooter,
        }
    }
}
