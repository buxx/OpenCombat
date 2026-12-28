use oc_geo::tile::TileXy;
use oc_geo::{region::WorldRegionIndex, tile::WorldTileIndex};
use oc_individual::IndividualIndex;
use oc_mod::shell::ShellIndex;
use oc_physics::Force;
use oc_root::geo::WorldVec3;
use oc_root::physics::Meters;
use oc_root::physics::MetersSeconds;
use oc_root::side::Side;
use oc_root::{WcfgInto, WorldConfig};

/// Shell fired by a gun (vehicle main weapon) or by an anti-tank weapon (warhead). Explodes where
/// it collides, or on the ground when it flew its `range`.
#[oc_derive::archivable]
#[derive(Clone, Debug, PartialEq)]
pub struct Shell {
    pub shell: ShellIndex,
    pub position: WorldVec3,
    pub origin: WorldVec3,
    pub side: Side,
    pub tile: WorldTileIndex,
    pub region: WorldRegionIndex,
    pub forces: Vec<Force>,
    pub speed: MetersSeconds,
    pub shooter: Option<IndividualIndex>,
    /// Maximum flight distance
    pub range: Option<Meters>,
}

impl Shell {
    /// True when the shell flew more than its range
    pub fn out_of_range(&self, w: &WorldConfig) -> bool {
        self.range
            .is_some_and(|range| self.origin.distance(self.position) > range.pixels(w))
    }

    #[allow(clippy::too_many_arguments)]
    pub fn new(
        shell: ShellIndex,
        position: WorldVec3,
        side: Side,
        direction: WorldVec3,
        speed: MetersSeconds,
        shooter: Option<IndividualIndex>,
        range: Option<Meters>,
        w: &WorldConfig,
    ) -> Self {
        let tile: TileXy = position.into_(w);
        let tile: WorldTileIndex = tile.into_(w);
        let region: WorldRegionIndex = tile.into_(w);

        Self {
            shell,
            position,
            origin: position,
            side,
            tile,
            region,
            forces: vec![Force::Translation(direction, speed)],
            speed,
            shooter,
            range,
        }
    }
}
