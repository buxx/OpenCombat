use bevy::prelude::*;
use oc_geo::{
    region::{RegionXy, WorldRegionIndex},
    tile::{TileXy, WorldHeightIndex, WorldTileIndex},
};
use oc_individual::{
    Individual, IndividualIndex,
    squad::{Squad, SquadIndex},
};
use oc_mod::Mod;
use oc_physics::Physic;
#[cfg(feature = "debug")]
use oc_root::physics::Meters;
use oc_root::{
    WcfgFrom, WcfgInto, WorldConfig,
    geo::{WorldVec2, WorldVec3},
};
use oc_utils::percent::Percent;
use oc_utils::{let_some, true_};
use oc_vehicle::{Vehicle, VehicleIndex};
use oc_world::{
    crater::Crater,
    decor::Decor,
    interior::{self, Interior},
    support::SupportType,
    tile::{AlteredTile, Tile},
    trace::{IndividualTraces, TargetIndividual},
    utils::oriented_rectangle_covered_tiles,
    wreck::Wreck,
};
use rustc_hash::FxHashMap;

use crate::{
    ingame::{
        BattlePhase, WorldResumeEvent, behavior::SpawnSquadOrders, camera::GoToPoint,
        physics::ObjectId, spawn::ShowSpawnZones,
    },
    states::GameConfig,
    world::visibilities::Visibilities,
};

pub mod individual;
pub mod path;
pub mod tile;
pub mod vehicle;
pub mod visibilities;
pub mod wreck;

#[derive(Debug, Event)]
pub struct InsertTiles(pub WorldRegionIndex, pub Vec<(WorldTileIndex, Tile)>);

#[derive(Debug, Event)]
pub struct UpdateSmoke(pub WorldRegionIndex, pub Vec<(WorldTileIndex, Percent)>);

#[derive(Debug, Event)]
pub struct InsertAlteredTiles(pub WorldRegionIndex, pub Vec<AlteredTile>);

#[derive(Debug, Event)]
pub struct InsertDecor(pub WorldRegionIndex, pub Vec<Decor>);

#[derive(Debug, Event)]
pub struct RemoveDecor(pub WorldRegionIndex, pub Vec<WorldTileIndex>);

#[derive(Debug, Event)]
pub struct InsertCraters(pub WorldRegionIndex, pub Vec<Crater>);

#[derive(Debug, Event)]
pub struct InsertWrecks(pub WorldRegionIndex, pub Vec<Wreck>);

#[derive(Debug, Event)]
pub struct UpdateVisibilities(
    pub  Vec<(
        IndividualIndex,
        IndividualIndex,
        oc_world::visibility::Visibility,
    )>,
    pub  Vec<(
        IndividualIndex,
        oc_vehicle::VehicleIndex,
        oc_world::visibility::Visibility,
    )>,
);

#[derive(Debug, Event)]
pub struct VisibilitiesUpdated;

#[allow(unused)]
#[derive(Debug, Event)]
pub struct InsertedTiles(pub WorldRegionIndex);

#[derive(Debug, Event)]
pub struct UpdateSquadsPositions(pub Vec<oc_world::resume::SquadResume>);

pub struct WorldPlugin;

impl Plugin for WorldPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<World>()
            .add_systems(Update, path::rebuild_navmesh)
            .add_observer(on_world_resume)
            .add_observer(on_update_squads_positions)
            .add_observer(tile::on_insert_tiles)
            .add_observer(tile::on_insert_altered_tiles)
            .add_observer(tile::on_insert_decor)
            .add_observer(tile::on_remove_decor)
            .add_observer(tile::on_update_smoke)
            .add_observer(tile::on_forgotten_region)
            .add_observer(individual::on_insert_individual)
            .add_observer(individual::on_update_individual_physics)
            .add_observer(individual::on_forgotten_region)
            .add_observer(vehicle::on_insert_vehicle)
            .add_observer(vehicle::on_update_vehicle)
            .add_observer(vehicle::on_forgot_vehicle)
            .add_observer(vehicle::on_forgotten_region)
            .add_observer(wreck::on_insert_wrecks)
            .add_observer(wreck::on_forgotten_region)
            .add_observer(visibilities::on_update_visibilities)
            .add_observer(visibilities::on_visibilities_updated);
    }
}

#[derive(Debug, Deref, DerefMut)]
pub struct Index<K: std::fmt::Debug, V: std::fmt::Debug>(
    FxHashMap<WorldRegionIndex, FxHashMap<K, V>>,
);

impl<K: std::fmt::Debug, V: std::fmt::Debug> Default for Index<K, V> {
    fn default() -> Self {
        Self(FxHashMap::default())
    }
}

// FIXME: improve perfs by using Partial and list index (like in previous projects)
#[derive(Resource, Default)]
pub struct World {
    pub individuals: Index<WorldTileIndex, Vec<(IndividualIndex, Individual)>>,
    pub individuals_refs: FxHashMap<IndividualIndex, (WorldRegionIndex, WorldTileIndex)>, // TODO: remove pub and ensure x_ref
    pub vehicles: Index<VehicleIndex, Vehicle>,
    pub vehicles_refs: FxHashMap<VehicleIndex, WorldRegionIndex>,
    pub vehicles_tiles: FxHashMap<WorldTileIndex, Vec<VehicleIndex>>,
    pub vehicles_covered: FxHashMap<VehicleIndex, Vec<WorldTileIndex>>,
    pub wrecks: FxHashMap<WorldRegionIndex, Vec<Wreck>>,
    pub wrecks_tiles: FxHashMap<WorldTileIndex, Vec<(WorldRegionIndex, usize)>>,
    pub tiles: Index<WorldTileIndex, Tile>,
    pub altered_tiles: Index<WorldTileIndex, AlteredTile>,
    pub interiors: Vec<Interior>,
    pub decor: Index<WorldTileIndex, Decor>,
    /// Smoke opacity (255 is 1.0) of tiles with smoke
    pub smoke: Index<WorldTileIndex, Percent>,
    pub heights: Index<WorldHeightIndex, u8>,
    pub terrain: Option<oc_world::terrain::Terrain>,
    pub squads: Index<SquadIndex, Squad>,
    pub squads_refs: FxHashMap<SquadIndex, WorldRegionIndex>, // TODO: remove pub and ensure x_ref
    pub all_squads: FxHashMap<SquadIndex, oc_world::resume::SquadResume>,
    pub individual_squad: FxHashMap<IndividualIndex, SquadIndex>,
    pub supports: Vec<(SupportType, u8)>,
    /// Rebuilt in background when tiles change (see [`path::rebuild_navmesh`])
    navmesh: polyanya::Mesh,
    navmesh_outdated: bool,
    // FIXME: something with index ? See usage
    pub visibilities: Visibilities,
    /// Traces of opposite individuals seen then lost
    pub traces: IndividualTraces,
}

impl World {
    pub fn insert_tiles(&mut self, region: WorldRegionIndex, tiles: Vec<(WorldTileIndex, Tile)>) {
        let heights: Vec<(WorldHeightIndex, u8)> =
            tiles.iter().map(|(i, t)| ((*i).into(), t.z)).collect();
        self.tiles
            .entry(region)
            .and_modify(|tiles_| {
                // TODO: Damn, .clone() is pain here !
                for (i, tile) in tiles.clone().into_iter() {
                    tiles_.insert(i, tile);
                }
            })
            .or_insert(tiles.into_iter().collect());
        self.heights
            .entry(region)
            .and_modify(|heights_| {
                // TODO: Damn, .clone() is pain here !
                for (i, tile) in heights.clone().into_iter() {
                    heights_.insert(i, tile);
                }
            })
            .or_insert(heights.into_iter().collect());
    }

    pub fn insert_altered_tiles(
        &mut self,
        region: WorldRegionIndex,
        tiles: Vec<AlteredTile>,
        mod_: &Mod,
    ) {
        self.altered_tiles
            .entry(region)
            .or_default()
            .extend(tiles.into_iter().map(|tile| (tile.i, tile)));
        self.apply_altered_tiles(region, mod_);
    }

    pub fn apply_altered_tiles(&mut self, region: WorldRegionIndex, mod_: &Mod) {
        let_some!(tiles = self.tiles.get_mut(&region), return);
        let_some!(altered = self.altered_tiles.get(&region), return);

        for (i, altered) in altered {
            if let Some(tile) = tiles.get_mut(i) {
                tile.alter(altered, mod_);
            }
        }
    }

    pub fn insert_decor(&mut self, region: WorldRegionIndex, decor: Vec<Decor>) {
        self.decor
            .entry(region)
            .or_default()
            .extend(decor.into_iter().map(|decor| (decor.i, decor)));
    }

    pub fn remove_decor(&mut self, region: WorldRegionIndex, tiles: &[WorldTileIndex]) {
        let_some!(decor = self.decor.get_mut(&region), return);
        for i in tiles {
            decor.remove(i);
        }
    }

    pub fn update_smoke(&mut self, region: WorldRegionIndex, smoke: &[(WorldTileIndex, Percent)]) {
        let region_smoke = self.smoke.entry(region).or_default();
        for (i, opacity) in smoke {
            match opacity.is_zero() {
                true => region_smoke.remove(i),
                false => region_smoke.insert(*i, *opacity),
            };
        }
    }

    pub fn smoke_at(&self, xy: TileXy, w: &WorldConfig) -> Percent {
        true_!(xy.in_world(w), return Percent::default());
        let i = WorldTileIndex::from_(xy, w);
        let region: WorldRegionIndex = i.into_(w);
        self.smoke
            .get(&region)
            .and_then(|smoke| smoke.get(&i))
            .copied()
            .unwrap_or_default()
    }

    /// Navmesh must be rebuilt from tiles (it is done in background)
    pub fn invalidate_navmesh(&mut self) {
        self.navmesh_outdated = true;
    }

    pub fn remove_tiles(&mut self, region: WorldRegionIndex) {
        self.tiles.remove(&region);
        self.altered_tiles.remove(&region);
        self.decor.remove(&region);
        self.smoke.remove(&region);
    }

    pub fn insert_individual(
        &mut self,
        w: &WorldConfig,
        i: IndividualIndex,
        individual: Individual,
    ) {
        let position = individual.position(w);
        let tile_xy: TileXy = position.into_(w);
        let tile: WorldTileIndex = tile_xy.into_(w);
        let region: WorldRegionIndex = tile.into_(w);

        tracing::trace!(name = "world-individual-insert", i=?i, region=?region, tile=?tile);

        let value = (i, individual);
        self.individuals
            .entry(region)
            .and_modify(|tiles| {
                tiles
                    .entry(tile)
                    .and_modify(|individuals| individuals.push(value.clone()))
                    .or_insert(vec![value.clone()]);
            })
            .or_insert(FxHashMap::from_iter(vec![(tile, vec![value])]));
        self.individuals_refs.insert(i, (region, tile));
    }

    pub fn remove_individual(&mut self, w: &WorldConfig, i: IndividualIndex, position: WorldVec3) {
        let position = TileXy::from_(position, w);
        let tile: WorldTileIndex = position.into_(w);
        let region: WorldRegionIndex = tile.into_(w);

        if let Some(tiles) = self.individuals.get_mut(&region)
            && let Some(individuals) = tiles.get_mut(&tile)
        {
            individuals.retain(|(i_, _)| *i_ != i);
        }
        self.individuals_refs.remove(&i);
    }

    pub fn insert_vehicle(
        &mut self,
        w: &WorldConfig,
        mod_: &Mod,
        i: VehicleIndex,
        vehicle: Vehicle,
    ) {
        let tile_xy: TileXy = vehicle.position.into_(w);
        let tile: WorldTileIndex = tile_xy.into_(w);
        let region: WorldRegionIndex = tile.into_(w);

        // Vehicle may have changed of region
        self.remove_vehicle(i);
        let (width, length) = mod_.vehicle(vehicle.type_).size;
        let covered = oriented_rectangle_covered_tiles(
            [vehicle.position.x, vehicle.position.y],
            width.pixels(w),
            length.pixels(w),
            vehicle.chassis_direction,
            w,
        );
        for tile in &covered {
            self.vehicles_tiles.entry(*tile).or_default().push(i);
        }
        self.vehicles_covered.insert(i, covered);
        self.vehicles.entry(region).or_default().insert(i, vehicle);
        self.vehicles_refs.insert(i, region);
    }

    pub fn remove_vehicle(&mut self, i: VehicleIndex) {
        self.unindex_vehicle_tiles(i);
        let_some!(region = self.vehicles_refs.remove(&i), return);
        if let Some(vehicles) = self.vehicles.get_mut(&region) {
            vehicles.remove(&i);
        }
    }

    pub fn remove_vehicles(&mut self, region: WorldRegionIndex) {
        if let Some(vehicles) = self.vehicles.remove(&region) {
            for i in vehicles.keys() {
                self.vehicles_refs.remove(i);
                self.unindex_vehicle_tiles(*i);
            }
        }
    }

    fn unindex_vehicle_tiles(&mut self, i: VehicleIndex) {
        let_some!(covered = self.vehicles_covered.remove(&i), return);
        for tile in covered {
            if let Some(vehicles) = self.vehicles_tiles.get_mut(&tile) {
                vehicles.retain(|i_| *i_ != i);
                if vehicles.is_empty() {
                    self.vehicles_tiles.remove(&tile);
                }
            }
        }
    }

    pub fn insert_wrecks(
        &mut self,
        w: &WorldConfig,
        mod_: &Mod,
        region: WorldRegionIndex,
        wrecks: Vec<Wreck>,
    ) {
        self.remove_wrecks(region);
        for (i, wreck) in wrecks.iter().enumerate() {
            for tile in wreck.covered_tiles(w, mod_) {
                self.wrecks_tiles.entry(tile).or_default().push((region, i));
            }
        }
        self.wrecks.insert(region, wrecks);
    }

    pub fn remove_wrecks(&mut self, region: WorldRegionIndex) {
        true_!(self.wrecks.remove(&region).is_some(), return);
        self.wrecks_tiles.retain(|_, wrecks| {
            wrecks.retain(|(region_, _)| *region_ != region);
            !wrecks.is_empty()
        });
    }

    fn wreck(&self, region: WorldRegionIndex, i: usize) -> Option<&Wreck> {
        self.wrecks.get(&region).and_then(|wrecks| wrecks.get(i))
    }

    pub fn vehicle(&self, i: VehicleIndex) -> Option<&Vehicle> {
        let region = self.vehicles_refs.get(&i)?;
        self.vehicles
            .get(region)
            .and_then(|vehicles| vehicles.get(&i))
    }

    pub fn vehicle_mut(&mut self, i: VehicleIndex) -> Option<&mut Vehicle> {
        let region = self.vehicles_refs.get(&i)?;
        self.vehicles
            .get_mut(region)
            .and_then(|vehicles| vehicles.get_mut(&i))
    }

    // TODO: if consume too much CPU: create an index
    /// Known individuals embarked in vehicle `i`
    pub fn vehicle_crew(&self, i: VehicleIndex) -> Vec<IndividualIndex> {
        self.individuals
            .values()
            .flat_map(|tiles| tiles.values())
            .flatten()
            .filter(|(_, individual)| individual.embarked.is_some_and(|(i_, _)| i_ == i))
            .map(|(i, _)| *i)
            .collect()
    }

    pub fn remove_individuals(&mut self, region: WorldRegionIndex) {
        self.individuals.remove(&region);
    }

    pub fn is_indoor(&self, individual: &Individual) -> bool {
        let altered = self
            .altered_tiles
            .get(&individual.region)
            .is_some_and(|tiles| tiles.contains_key(&individual.tile));
        !altered && interior::in_interior(&self.interiors, individual.position.into())
    }

    pub fn individual(&self, i: IndividualIndex) -> Option<&Individual> {
        let (region, tile) = self.individuals_refs.get(&i)?;

        self.individuals
            .get(region)
            .and_then(|region| region.get(tile))
            .and_then(|individuals| {
                individuals
                    .iter()
                    .find_map(|(i_, individual)| (*i_ == i).then_some(individual))
            })
    }

    pub fn get_individual_mut(&mut self, i: IndividualIndex) -> Option<&mut Individual> {
        let (region, tile) = self.individuals_refs.get(&i)?;

        self.individuals
            .get_mut(region)
            .and_then(|region| region.get_mut(tile))
            .and_then(|individuals| {
                individuals
                    .iter_mut()
                    .find_map(|(i_, individual)| (*i_ == i).then_some(individual))
            })
    }

    // TODO: This is not optimal way ... Goal is remove individual from old index (region index) and insert in new one
    pub fn refresh_individual_position(
        &mut self,
        w: &WorldConfig,
        i: IndividualIndex,
        position: WorldVec3,
    ) {
        let_some!(individual = self.individual(i).cloned(), return);
        self.remove_individual(w, i, position);
        self.insert_individual(w, i, individual.clone());
    }

    /// An individual can be engaged if it is of the given `side`, matching status and visible
    /// (or traced, see [`IndividualTraces`])
    pub fn engageable(&self, i: IndividualIndex, side: oc_root::side::Side) -> bool {
        self.target(i, side).is_some()
    }

    /// Given individual as target if it is of the given `side`, matching status and visible or
    /// traced (lost but recently seen)
    pub fn target(
        &self,
        i: IndividualIndex,
        side: oc_root::side::Side,
    ) -> Option<TargetIndividual> {
        let individual = self.individual(i);
        let targetable = |indiv: &Individual| indiv.side == side && indiv.status.is_target();

        if self.individual_visible(i) && individual.is_some_and(targetable) {
            return Some(TargetIndividual::Visible(i));
        }

        // Traced individual may be unknown (in a not listened region)
        let trace = self.traces.get(i)?;
        individual
            .is_none_or(targetable)
            .then_some(TargetIndividual::Trace(i, *trace))
    }

    /// Position of given individual as a target: its position if visible, its last seen
    /// position if traced
    pub fn target_position(
        &self,
        i: IndividualIndex,
        side: oc_root::side::Side,
    ) -> Option<WorldVec2> {
        match self.target(i, side)? {
            TargetIndividual::Visible(i) => self.individual(i).map(|i| i.position.into()),
            TargetIndividual::Trace(_, trace) => Some(trace.position),
        }
    }

    /// Nearest trace of `side` engageable individual within `radius` of `point`
    pub fn trace_nearest(
        &self,
        point: WorldVec2,
        radius: f32,
        side: oc_root::side::Side,
    ) -> Option<IndividualIndex> {
        self.traces
            .nearest(point, radius, |i| self.engageable(i, side))
            .map(|(i, _)| i)
    }

    /// Crew member of vehicle `i` to engage when targeting this vehicle (its chassis act as its
    /// crew squad): vehicle must be of the given `side` and visible.
    pub fn vehicle_engageable(
        &self,
        i: VehicleIndex,
        side: oc_root::side::Side,
    ) -> Option<IndividualIndex> {
        let vehicle = self.vehicle(i)?;
        if vehicle.side != side || !self.vehicle_visible(i) {
            return None;
        }

        let crew: Vec<IndividualIndex> = self
            .vehicle_crew(i)
            .into_iter()
            .filter(|c| self.individual(*c).is_some_and(|c| c.status.is_target()))
            .collect();
        // Prefer a crew member already known as visible
        crew.iter()
            .find(|c| self.individual_visible(**c))
            .or(crew.first())
            .copied()
    }

    /// Closest engageable individual of `side` within `radius` of `point`. Traced individuals
    /// are considered at their last seen position.
    pub fn individual_nearest(
        &self,
        point: WorldVec2,
        radius: f32,
        side: oc_root::side::Side,
    ) -> Option<IndividualIndex> {
        let distance = |position: WorldVec2| position.distance_squared(point);

        let visibles = self
            .individuals
            .values()
            .flat_map(|tiles| tiles.values().flatten())
            .filter(|(i, _)| self.individual_visible(*i))
            .map(|(i, individual)| (*i, distance(individual.position.into())));
        let traces = self
            .traces
            .iter()
            .map(|(i, trace)| (i, distance(trace.position)));

        visibles
            .chain(traces)
            // In the allowed radius to be considered as near
            .filter(|&(_, d)| d <= radius * radius)
            .filter(|&(i, _)| self.engageable(i, side))
            // Take the nearest
            .min_by(|a, b| a.1.total_cmp(&b.1))
            .map(|(i, _)| i)
    }

    /// Objects which can collide at `tile` (like server does): individuals (shape can overlap
    /// neighbor tiles) not dead nor embarked, vehicles and wrecks covering it, and the tile.
    pub fn at(&self, w: &WorldConfig, tile: TileXy) -> Vec<(ObjectId, &dyn Physic)> {
        let i: WorldTileIndex = tile.into_(w);
        let mut objects: Vec<(ObjectId, &dyn Physic)> = vec![];

        for tile_ in neighbors(tile, w) {
            let region: WorldRegionIndex = tile_.into_(w);
            let tile_: WorldTileIndex = tile_.into_(w);
            let_some!(tiles = self.individuals.get(&region), continue);
            let_some!(individuals = tiles.get(&tile_), continue);
            for (i, individual) in individuals {
                // Dead are traversed (server ignore them) and embarked are protected by vehicle
                if individual.status.is_dead() || individual.is_embarked() {
                    continue;
                }
                objects.push((ObjectId::Individual(*i), individual));
            }
        }

        for vehicle_i in self.vehicles_tiles.get(&i).into_iter().flatten() {
            if let Some(vehicle) = self.vehicle(*vehicle_i) {
                objects.push((ObjectId::Vehicle(*vehicle_i), vehicle));
            }
        }

        for (region, wreck_i) in self.wrecks_tiles.get(&i).into_iter().flatten() {
            if let Some(wreck) = self.wreck(*region, *wreck_i) {
                objects.push((ObjectId::Wreck(*region, *wreck_i), wreck));
            }
        }

        let region: WorldRegionIndex = i.into_(w);
        if let Some(tile_) = self.tiles.get(&region).and_then(|tiles| tiles.get(&i)) {
            objects.push((ObjectId::Tile(i), tile_));
        }

        objects
    }

    pub fn tile(&self, w: &WorldConfig, xy: TileXy) -> Option<&Tile> {
        true_!(xy.in_world(w), return None);
        let i: WorldTileIndex = xy.into_(w);
        let region: WorldRegionIndex = i.into_(w);
        self.tiles.get(&region).and_then(|tiles| tiles.get(&i))
    }

    pub fn tile_at(&self, w: &WorldConfig, point: WorldVec2) -> Option<&Tile> {
        let xy = TileXy::try_from_pixels(point, w)?;
        self.tile(w, xy)
    }

    #[cfg(feature = "debug")]
    pub fn tiles(&self) -> &Index<WorldTileIndex, Tile> {
        &self.tiles
    }

    #[cfg(feature = "debug")]
    pub fn heights(&self) -> &Index<WorldHeightIndex, u8> {
        &self.heights
    }

    #[cfg(feature = "debug")]
    pub fn d2_to_d3(&self, w: &WorldConfig, p: WorldVec2, plus_z: Meters) -> Option<WorldVec3> {
        let tile = TileXy::try_from_pixels(p, w)?;
        let tile = self.tile(w, tile)?;
        let z = w.z_to_pixels(tile.z) + plus_z.pixels(w);
        let p = [p.x, p.y, z];
        Some(p.into())
    }

    pub fn squads(&self) -> impl Iterator<Item = SquadIndex> + '_ {
        self.squads
            .values()
            .flat_map(|squads| squads.keys().copied())
    }

    pub fn squad(&self, i: SquadIndex) -> Option<&Squad> {
        let region = self.squads_refs.get(&i)?;
        let squads = self.squads.get(region)?;
        squads.get(&i)
    }

    pub fn individual_squad(&self, i: IndividualIndex) -> Option<(SquadIndex, &Squad)> {
        let i = self.individual_squad.get(&i)?;
        let region = self.squads_refs.get(i)?;
        let squads = self.squads.get(region)?;
        let squad = squads.get(i)?;
        Some((*i, squad))
    }

    pub fn path(&self, from: WorldVec2, to: WorldVec2) -> Option<polyanya::Path> {
        self.navmesh.path([from.x, from.y], [to.x, to.y])
    }

    pub fn side_squads(
        &self,
        side: oc_root::side::Side,
    ) -> impl Iterator<Item = (SquadIndex, &Squad)> + '_ {
        self.squads
            .values()
            .flat_map(|squads| squads.iter())
            .filter(move |(_, squad)| squad.side == side)
            .map(|(i, squad)| (*i, squad))
    }

    pub fn operational(&self, i: IndividualIndex) -> bool {
        self.individual(i)
            .is_some_and(|individual| individual.status == oc_individual::Status::Operational)
    }

    pub fn squad_position(&self, i: SquadIndex, squad: &Squad) -> Option<WorldVec2> {
        match self.individual(squad.leader()) {
            Some(leader) => Some(leader.position.into()),
            // When squad outside listened regions, pick from all squad infos (like for minimap)
            None => self.all_squads.get(&i).map(|p| p.position),
        }
    }

    // FIXME BS NOW: for minimap, do not consider strictly "Operational" but appropriate state (to know if display squad)
    pub fn member_operational(&self, squad: SquadIndex, i: IndividualIndex) -> bool {
        match self.individual(i) {
            Some(individual) => individual.status == oc_individual::Status::Operational,
            // When squad outside listened regions, pick from all squad infos (like for minimap)
            None => self
                .all_squads
                .get(&squad)
                .is_some_and(|p| p.operational.contains(&i)),
        }
    }

    pub fn individual_visible(&self, i: IndividualIndex) -> bool {
        self.visibilities.individual_visible(i)
    }

    pub fn vehicle_visible(&self, i: oc_vehicle::VehicleIndex) -> bool {
        self.visibilities.vehicles.contains(&i)
    }
}

fn on_update_squads_positions(event: On<UpdateSquadsPositions>, mut world: ResMut<World>) {
    world.all_squads = event.0.iter().map(|p| (p.squad, p.clone())).collect();
}

fn on_world_resume(
    event: On<WorldResumeEvent>,
    g_res: Res<GameConfig>,
    mut world: ResMut<World>,
    mut commands: Commands,
    mut phase: ResMut<NextState<BattlePhase>>,
    network: Res<crate::network::state::State>,
) {
    let_some!(g = &g_res.0, return);
    let_some!(identity = &network.identity, return);

    world.supports = event.0.support.clone();

    for (i, squad) in &event.0.squads {
        let position = squad.position;
        let tile_xy = TileXy::from_(position, &g.w);
        let region = RegionXy::from_(tile_xy, &g.w);
        let region = WorldRegionIndex::from_(region, &g.w);

        world
            .squads
            .entry(region)
            .or_default()
            .insert(*i, squad.clone());
        world.squads_refs.insert(*i, region);
        let own = squad.side == identity.side;

        // Opposite squads are only known to display them on minimap. In debug, also index their
        // members to permit selecting them.
        if squad.side == identity.side || cfg!(feature = "debug") {
            for member in &squad.members {
                world.individual_squad.insert(*member, *i);
            }
        }
        if !own {
            continue;
        }

        tracing::trace!(name="world-on-world-resume-trigger-spawn-squad-orders", i=?i, orders=?squad.orders);
        commands.trigger(SpawnSquadOrders(*i, squad.orders.clone()));

        // Move screen to first found squad
        let_some!((_, squad) = world.side_squads(identity.side).next(), return);
        commands.trigger(GoToPoint(squad.position));
    }

    if matches!(event.0.phase, oc_root::battle::BattlePhase::Deployment) {
        commands.trigger(ShowSpawnZones(
            event.0.spawns.a.clone(),
            event.0.spawns.b.clone(),
        ));
    }

    let phase_ = match event.0.phase {
        oc_root::battle::BattlePhase::Deployment => BattlePhase::Deployment,
        oc_root::battle::BattlePhase::Fight => BattlePhase::Fight,
        oc_root::battle::BattlePhase::End(_) => BattlePhase::End,
    };
    *phase = NextState::Pending(phase_);
    crate::fx::play_phase_start(&mut commands, &g_res, phase_);
}

/// In-world tiles of the 3x3 square centered on `tile`
fn neighbors(tile: TileXy, w: &WorldConfig) -> impl Iterator<Item = TileXy> + '_ {
    tile.square_around(1).filter(move |tile| tile.in_world(w))
}

#[cfg(test)]
mod tests {
    use oc_root::side::Side;
    use oc_utils::d2::{Direction, Xy};

    use super::*;

    fn mod_() -> Mod {
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../mods/tests1");
        Mod::load(&root, None).unwrap()
    }

    fn vehicle(mod_: &Mod, w: &WorldConfig, x: f32, y: f32) -> Vehicle {
        let ppt = w.geo_pixels_per_tile() as f32;
        Vehicle::new(
            mod_,
            Side::A,
            oc_mod::vehicle::VehicleIndex(0),
            oc_mod::illustration::IllustrationIndex(0),
            WorldVec3::new(x * ppt, y * ppt, 0.),
            vec![],
            Direction::NORTH,
            None,
        )
    }

    fn ids(world: &World, w: &WorldConfig, x: u64, y: u64) -> Vec<ObjectId> {
        world
            .at(w, TileXy(Xy(x, y)))
            .into_iter()
            .map(|(id, _)| id)
            .collect()
    }

    #[test]
    fn test_neighbors_clipped_to_world() {
        let w = WorldConfig::new(10, 10);
        assert_eq!(neighbors(TileXy(Xy(0, 0)), &w).count(), 4);
        assert_eq!(neighbors(TileXy(Xy(5, 5)), &w).count(), 9);
        assert_eq!(neighbors(TileXy(Xy(9, 9)), &w).count(), 4);
    }

    #[test]
    fn test_at_vehicle_follows_moves_and_removal() {
        // Given
        let (mod_, w) = (mod_(), WorldConfig::new(50, 50));
        let mut world = World::default();
        let i = VehicleIndex(0);

        // When
        world.insert_vehicle(&w, &mod_, i, vehicle(&mod_, &w, 10.5, 10.5));

        // Then
        assert!(ids(&world, &w, 10, 10).contains(&ObjectId::Vehicle(i)));
        assert!(!ids(&world, &w, 30, 30).contains(&ObjectId::Vehicle(i)));

        // When: vehicle moves
        world.insert_vehicle(&w, &mod_, i, vehicle(&mod_, &w, 30.5, 30.5));

        // Then
        assert!(!ids(&world, &w, 10, 10).contains(&ObjectId::Vehicle(i)));
        assert!(ids(&world, &w, 30, 30).contains(&ObjectId::Vehicle(i)));

        // When
        world.remove_vehicle(i);

        // Then
        assert!(world.vehicles_tiles.is_empty());
        assert!(ids(&world, &w, 30, 30).is_empty());
    }

    #[test]
    fn test_at_wrecks_replaced_and_removed_by_region() {
        // Given
        let (mod_, w) = (mod_(), WorldConfig::new(50, 50));
        let mut world = World::default();
        let wreck = |x, y| Wreck::from_vehicle(&vehicle(&mod_, &w, x, y));
        let region: WorldRegionIndex = TileXy(Xy(10, 10)).into_(&w);

        // When
        world.insert_wrecks(&w, &mod_, region, vec![wreck(10.5, 10.5)]);

        // Then
        assert_eq!(ids(&world, &w, 10, 10), vec![ObjectId::Wreck(region, 0)]);

        // When: region wrecks received again
        world.insert_wrecks(&w, &mod_, region, vec![wreck(12.5, 10.5)]);

        // Then: previous wreck forgotten
        assert!(ids(&world, &w, 10, 10).is_empty());
        assert_eq!(ids(&world, &w, 12, 10), vec![ObjectId::Wreck(region, 0)]);

        // When
        world.remove_wrecks(region);

        // Then
        assert!(world.wrecks_tiles.is_empty());
    }
}
