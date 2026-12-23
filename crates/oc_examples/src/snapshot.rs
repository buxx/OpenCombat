//! Fight phase snapshot files built from examples individuals, squads and vehicles
use std::path::PathBuf;

use anyhow::Context;
use oc_individual::{Individual, squad::Squad};
use oc_mod::Mod;
use oc_root::{WorldConfig, battle::BattlePhase};
use oc_world::{reader::MapReader, snapshot::Snapshot, support::Supports, tile::Tile};

use crate::utils::save_snapshot;

/// Where snapshot tiles come from: a map to read, or tiles already read
pub trait Tiles {
    fn tiles(self, w: &WorldConfig, mod_: &Mod) -> anyhow::Result<Vec<Tile>>;
}

impl Tiles for MapReader {
    fn tiles(self, w: &WorldConfig, mod_: &Mod) -> anyhow::Result<Vec<Tile>> {
        MapReader::tiles(&self, w, mod_).context("Read map tiles")
    }
}

impl Tiles for Vec<Tile> {
    fn tiles(self, _: &WorldConfig, _: &Mod) -> anyhow::Result<Vec<Tile>> {
        Ok(self)
    }
}

pub struct SnapshotBuilder<T: Tiles> {
    tiles: T,
    individuals: Vec<Individual>,
    squads: Vec<Squad>,
    vehicles: Vec<oc_vehicle::Vehicle>,
    phase: BattlePhase,
    supports: Supports,
    persisted: Option<PathBuf>,
}

impl<T: Tiles> SnapshotBuilder<T> {
    /// Fight phase snapshot, without projectiles nor spawn zones
    pub fn fight(tiles: T, individuals: Vec<Individual>, squads: Vec<Squad>) -> Self {
        Self {
            tiles,
            individuals,
            squads,
            vehicles: vec![],
            phase: BattlePhase::Fight,
            supports: Supports::default(),
            persisted: None,
        }
    }

    pub fn with_phase(mut self, phase: BattlePhase) -> Self {
        self.phase = phase;
        self
    }

    pub fn with_supports(mut self, supports: Supports) -> Self {
        self.supports = supports;
        self
    }

    pub fn with_vehicles(mut self, vehicles: Vec<oc_vehicle::Vehicle>) -> Self {
        self.vehicles = vehicles;
        self
    }

    pub fn with_persisted(mut self, path: PathBuf) -> Self {
        self.persisted = Some(path);
        self
    }

    /// Save the snapshot into a (kept) temporary file and return its path
    pub fn build(self, w: WorldConfig, mod_: &Mod) -> anyhow::Result<PathBuf> {
        let tiles = self.tiles.tiles(&w, mod_).context("Generate tiles")?;
        let duration = w.fight_duration();
        let mut snapshot = Snapshot::empty(w)
            .with_tiles(tiles)
            .with_individuals(self.individuals)
            .with_squads(self.squads)
            .with_vehicles(self.vehicles)
            .with_phase(self.phase)
            .with_supports(self.supports);
        snapshot.duration = duration;
        if let Some(path) = &self.persisted {
            let context = || format!("Apply persisted map {}", path.display());
            let state = oc_world::versioning::read(path).with_context(context)?;
            oc_world_server::generate::apply_from_persisted_map(&mut snapshot, state)
                .with_context(context)?;
        }
        oc_world_server::generate::apply_orders(&mut snapshot, mod_);
        save_snapshot(&snapshot)
    }
}
