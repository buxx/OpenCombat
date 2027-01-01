use oc_root::format::RkyvFile;
use oc_vehicle::VehicleIndex;
use std::{
    sync::{Arc, Mutex, MutexGuard},
    time::Instant,
};

#[cfg(feature = "perfs")]
use crate::perf::Perf;
use oc_geo::tile::WorldTileIndex;
use oc_individual::IndividualIndex;
use oc_mod::Mod;
use oc_projectile::ProjectileId;
use oc_root::{Client, REGION_SIZE, WorldConfig, ids::Ids};
use oc_world::{
    World, load::WorldLoader, reader::MapReader, snapshot::Snapshot, wreck::WreckIndex,
};
use serde::{Deserialize, Serialize};

use crate::{
    config::ServerConfig, index::Indexes, route_pool::RoutePool, routing::Listeners,
    runner::update::Update, rw_lock, rw_lock_imports,
};

rw_lock_imports!();

#[derive(Clone)]
pub struct State<E: Client> {
    pub w: WorldConfig,
    pub _ids: Ids,
    pub _mod: Mod,
    #[cfg(feature = "perfs")]
    pub perf: Arc<Perf>,
    pub world: Arc<RwLock<World>>,
    pub indexes: Arc<RwLock<Indexes>>,
    pub listeners: Arc<RwLock<Listeners<E>>>,
    pub scheduled: Arc<Mutex<Vec<(Instant, Update)>>>,
    /// Individuals routes computed out of their steps
    pub routes: Arc<RoutePool>,
}

impl<E: Client> State<E> {
    pub fn new(w: WorldConfig, ids: Ids, mod_: Mod, world: World) -> Self {
        #[cfg(feature = "perfs")]
        let perf = Arc::new(Perf::default());
        let indexes = Arc::new(rw_lock!(Indexes::new(&world, &w)));
        let world = Arc::new(rw_lock!(world));
        let listeners = Arc::new(rw_lock!(Listeners::new(&w)));
        let scheduled = Arc::new(Mutex::new(vec![]));
        let routes = Arc::new(RoutePool::new(world.clone()));

        Self {
            w,
            _ids: ids,
            _mod: mod_,
            #[cfg(feature = "perfs")]
            perf,
            world,
            indexes,
            listeners,
            scheduled,
            routes,
        }
    }

    pub fn _mod(&self) -> &Mod {
        &self._mod
    }

    pub fn world(&self) -> RwLockReadGuard<'_, World> {
        perf_section!(WorldReadWait);
        self.world.read().expect("Assume lock")
    }

    pub fn world_mut(&self) -> RwLockWriteGuard<'_, World> {
        perf_section!(WorldWriteWait);
        self.world.write().expect("Assume lock")
    }

    pub fn indexes(&self) -> RwLockReadGuard<'_, Indexes> {
        perf_section!(IndexesReadWait);
        self.indexes.read().expect("Assume lock")
    }

    pub fn indexes_mut(&self) -> RwLockWriteGuard<'_, Indexes> {
        perf_section!(IndexesWriteWait);
        self.indexes.write().expect("Assume lock")
    }

    pub fn listeners(&self) -> RwLockReadGuard<'_, Listeners<E>> {
        self.listeners.read().expect("Assume lock")
    }

    pub fn listeners_mut(&self) -> RwLockWriteGuard<'_, Listeners<E>> {
        self.listeners.write().expect("Assume lock")
    }

    pub fn scheduled(&self) -> MutexGuard<'_, Vec<(Instant, Update)>> {
        self.scheduled.lock().expect("Assume lock")
    }
}

// TODO: move code
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum ObjectId {
    Individual(IndividualIndex),
    Projectile(ProjectileId),
    Tile(WorldTileIndex),
    Vehicle(VehicleIndex),
    Wreck(WreckIndex),
}

/// Force save chances of given natures (by name), see `ServerConfig::debug_natures_save`
#[cfg(feature = "debug")]
fn force_natures_save(mod_: &mut Mod, saves: &[(String, f32)]) -> Result<(), anyhow::Error> {
    for (name, save) in saves {
        let nature = mod_
            .natures
            .iter_mut()
            .find(|nature| nature.1.name == *name)
            .ok_or_else(|| anyhow::anyhow!("Nature '{name}' not found"))?;
        nature.1.save = *save;
        nature.1.hiding_save = *save;
        nature.1.prone_save = *save;
    }
    Ok(())
}

pub fn init<E: Client>(config: ServerConfig, map: &MapReader) -> Result<State<E>, anyhow::Error> {
    let cache = config.roots.clone();
    let world = config.world.clone();
    let mod_ = config.mod_.clone();

    let ids = Ids::default();
    #[cfg_attr(not(feature = "debug"), allow(unused_mut))]
    let mut mod_ = Mod::load(&mod_, Some(&cache))?;
    #[cfg(feature = "debug")]
    force_natures_save(&mut mod_, &config.debug_natures_save)?;
    let snapshot = Snapshot::load(&config.snapshot)?;
    let w = snapshot.w.clone();
    let region_width = config
        .region_width
        .unwrap_or(REGION_SIZE.min(w.world_width()));
    let region_height = config
        .region_height
        .unwrap_or(REGION_SIZE.min(w.world_height()));
    let w = w
        .with_region_width(region_width)
        .with_region_height(region_height);
    let world = WorldLoader::new(w.clone(), mod_.clone(), world.clone(), cache.clone());
    let world = world.load(&ids, snapshot, map)?;

    Ok(State::new(w.clone(), ids, mod_.clone(), world))
}
