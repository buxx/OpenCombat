//! Routes computed by a pool of threads, out of individuals steps.
//!
//! A route search can be long (milliseconds for infantry, more for vehicles on big maps). Computed
//! inside an individual step, it holds the world read lock of the whole step batch: waiting
//! writers then block every other runner thread, and the batches owning the costly individuals
//! make one thread work while the others wait. A step rather asks the route to the pool and gets
//! [`Routed::Pending`] until a pool thread computed it (under its own short world read lock).
use std::sync::{Arc, Mutex, OnceLock};

use oc_individual::{IndividualIndex, behavior::MovePath};
use oc_root::geo::WorldVec2;
use oc_utils::d2::AlmostEqual;
use oc_world::{World, route::RouteProfile};
use rustc_hash::FxHashMap;

#[cfg(feature = "debug_locks")]
use oc_utils::debug::lock::RwLock;
#[cfg(not(feature = "debug_locks"))]
use std::sync::RwLock;

/// Route request of an individual: it walks or it drives a vehicle
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
enum Kind {
    Infantry,
    Vehicle,
}

#[derive(Debug)]
struct Job {
    to: WorldVec2,
    /// `None` while computing
    result: Option<Option<MovePath>>,
}

type Jobs = Mutex<FxHashMap<(IndividualIndex, Kind), Job>>;

/// Result of a route request
#[derive(Debug)]
pub enum Routed {
    /// Computed route (`None` when there is no route)
    Ready(Option<MovePath>),
    /// Being computed, ask again later
    Pending,
}

pub struct RoutePool {
    world: Arc<RwLock<World>>,
    /// Built on first request (states never running a battle don't spawn threads)
    pool: OnceLock<rayon::ThreadPool>,
    jobs: Arc<Jobs>,
}

impl RoutePool {
    pub fn new(world: Arc<RwLock<World>>) -> Self {
        Self {
            world,
            pool: OnceLock::new(),
            jobs: Arc::new(Mutex::new(FxHashMap::default())),
        }
    }

    /// Infantry route of `i` from `from` to `to`, computed by `route`
    pub fn infantry(
        &self,
        i: IndividualIndex,
        from: WorldVec2,
        to: WorldVec2,
        profile: RouteProfile,
        route: fn(&World, WorldVec2, WorldVec2, &RouteProfile) -> Option<MovePath>,
    ) -> Routed {
        self.request((i, Kind::Infantry), to, move |world| {
            route(world, from, to, &profile)
        })
    }

    /// Route of the vehicle driven by `i`, of chassis `size` (see [`World::vehicle_route`])
    pub fn vehicle(
        &self,
        i: IndividualIndex,
        from: WorldVec2,
        to: WorldVec2,
        size: (f32, f32),
    ) -> Routed {
        self.request((i, Kind::Vehicle), to, move |world| {
            perf_measure!(VehicleRoute, world.vehicle_route(from, to, size))
        })
    }

    /// Result of the job of `key` if it targets `to` (taking it when computed), else start a
    /// job replacing the previous one
    fn request(
        &self,
        key: (IndividualIndex, Kind),
        to: WorldVec2,
        compute: impl FnOnce(&World) -> Option<MovePath> + Send + 'static,
    ) -> Routed {
        let mut jobs = self.jobs.lock().expect("Assume lock");
        if let Some(job) = jobs.get(&key)
            && job
                .to
                .almost_equal(to, crate::individual::ROUTE_TARGET_TOLERANCE)
        {
            if job.result.is_none() {
                return Routed::Pending;
            }
            let result = jobs.remove(&key).and_then(|job| job.result).flatten();
            return Routed::Ready(result);
        }
        jobs.insert(key, Job { to, result: None });
        drop(jobs);

        let world = self.world.clone();
        let jobs = self.jobs.clone();
        self.pool().spawn(move || {
            let path = compute(&world.read().expect("Assume lock"));
            let mut jobs = jobs.lock().expect("Assume lock");
            // Job may have been replaced by a request to another target meanwhile
            if let Some(job) = jobs.get_mut(&key)
                && job.to == to
            {
                job.result = Some(path);
            }
        });
        Routed::Pending
    }

    fn pool(&self) -> &rayon::ThreadPool {
        self.pool.get_or_init(|| {
            rayon::ThreadPoolBuilder::new()
                .num_threads(num_cpus::get())
                .thread_name(|i| format!("route-{i}"))
                .build()
                .expect("Build route pool")
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{Duration, Instant};

    fn routed(pool: &RoutePool, to: WorldVec2) -> Routed {
        pool.infantry(
            IndividualIndex(0),
            WorldVec2::new(0., 0.),
            to,
            RouteProfile::RUN,
            |_, _, to, _| Some(MovePath(vec![to])),
        )
    }

    /// Ask until ready (pool threads compute in background)
    fn wait_ready(pool: &RoutePool, to: WorldVec2) -> Option<MovePath> {
        let started = Instant::now();
        loop {
            if let Routed::Ready(path) = routed(pool, to) {
                return path;
            }
            assert!(
                started.elapsed() < Duration::from_secs(5),
                "route never ready"
            );
            std::thread::sleep(Duration::from_millis(1));
        }
    }

    fn pool() -> RoutePool {
        let w = oc_root::WorldConfig::new(4, 4);
        let world = ::tests::world::TestWorld::builder().build().make(&w);
        RoutePool::new(Arc::new(crate::rw_lock!(world)))
    }

    #[test]
    fn test_route_pending_then_ready_once() {
        // Given
        let pool = pool();
        let to = WorldVec2::new(10., 10.);

        // When / Then: first request starts the job
        assert!(matches!(routed(&pool, to), Routed::Pending));
        // When / Then: computed route is given once, a new request starts again
        assert_eq!(wait_ready(&pool, to), Some(MovePath(vec![to])));
        assert!(matches!(routed(&pool, to), Routed::Pending));
    }

    #[test]
    fn test_route_drifted_target_uses_pending_job() {
        // Given
        let pool = pool();
        let to = WorldVec2::new(10., 10.);
        assert!(matches!(routed(&pool, to), Routed::Pending));

        // When: target drifted by float conversions
        let path = wait_ready(&pool, WorldVec2::new(10.001, 9.999));

        // Then: route of the first request
        assert_eq!(path, Some(MovePath(vec![to])));
    }

    #[test]
    fn test_route_new_target_replaces_job() {
        // Given
        let pool = pool();
        assert!(matches!(
            routed(&pool, WorldVec2::new(10., 10.)),
            Routed::Pending
        ));

        // When
        let other = WorldVec2::new(50., 50.);
        let path = wait_ready(&pool, other);

        // Then
        assert_eq!(path, Some(MovePath(vec![other])));
    }
}
