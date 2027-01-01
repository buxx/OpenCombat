use std::{
    sync::atomic::{AtomicU32, AtomicU64, Ordering},
    time::{Duration, Instant},
};

/// Load of one runner: time its threads slept vs. time they were given (tick intervals)
#[derive(Debug, Default)]
pub struct Load {
    slept_us: AtomicU64,
    given_us: AtomicU64,
    /// Last percent (f32 bits), kept when no tick happened since last report
    last: AtomicU32,
    /// Longest tick duration since last report
    longest_us: AtomicU64,
}

impl Load {
    /// A thread slept `wait` of its tick `interval`
    pub fn record(&self, wait: Duration, interval: Duration) {
        self.slept_us
            .fetch_add(wait.as_micros() as u64, Ordering::Relaxed);
        self.given_us
            .fetch_add(interval.as_micros() as u64, Ordering::Relaxed);
    }

    /// A thread tick lasted `duration`
    pub fn record_tick(&self, duration: Duration) {
        self.longest_us
            .fetch_max(duration.as_micros() as u64, Ordering::Relaxed);
    }

    /// Percent of load since last call: sleeping all the time is 0%, never sleeping is 100%
    fn take(&self) -> f32 {
        let slept = self.slept_us.swap(0, Ordering::Relaxed);
        let given = self.given_us.swap(0, Ordering::Relaxed);
        if given > 0 {
            let percent = (1. - slept as f32 / given as f32).clamp(0., 1.) * 100.;
            self.last.store(percent.to_bits(), Ordering::Relaxed);
        }
        f32::from_bits(self.last.load(Ordering::Relaxed))
    }
}

#[derive(Debug, Default)]
pub struct Perf {
    pub individuals: Load,
    pub squads: Load,
    pub visibilities: Load,
    pub physics: Load,
    pub world: Load,
    pub ai: Load,
}

impl Perf {
    /// Load percents and longest tick by runner since last call
    pub fn take(&self) -> [(&'static str, f32, Duration); 6] {
        [
            ("individuals", &self.individuals),
            ("squads", &self.squads),
            ("visibilities", &self.visibilities),
            ("physics", &self.physics),
            ("world", &self.world),
            ("ai", &self.ai),
        ]
        .map(|(name, load)| {
            let longest = Duration::from_micros(load.longest_us.swap(0, Ordering::Relaxed));
            (name, load.take(), longest)
        })
    }
}

macro_rules! sections {
    ($($name:ident),* $(,)?) => {
        /// Measured algorithm sections (see [`Guard`]). Times are inclusive: a section measured
        /// inside another one is counted in both.
        #[derive(Debug, Clone, Copy)]
        pub enum Section {
            $($name),*
        }

        const SECTIONS_NAMES: &[&str] = &[$(stringify!($name)),*];
    };
}

sections!(
    // Time waiting to acquire locks (wall time is the wait, cpu time is near zero)
    WorldReadWait,
    WorldWriteWait,
    IndexesReadWait,
    IndexesWriteWait,
    // Individuals runner (IndividualStep includes the following ones)
    IndividualStep,
    IndividualSituation,
    IndividualAccomplished,
    IndividualEmbarked,
    VehicleRoute,
    IndividualMelee,
    IndividualDecide,
    InfantryRoute,
    IndividualAct,
    IndividualGesture,
    IndividualForces,
    // Physics runner
    PhysicsIndividuals,
    PhysicsProjectiles,
    PhysicsWrite,
    // Squads runner
    SquadStep,
    // Visibilities runner
    VisibilityTickCache,
    VisibilityIndividuals,
    VisibilityVehicles,
    // Ai runner
    AiPerceive,
    AiDecide,
    AiUpdates,
    // World runners
    WorldCompute,
    Encumbrance,
    // Updates application (include their lock waits)
    UpdateWriteWorld,
    Update,
);

const SECTIONS_COUNT: usize = SECTIONS_NAMES.len();

struct Counter {
    calls: AtomicU64,
    cpu_ns: AtomicU64,
    wall_ns: AtomicU64,
}

impl Counter {
    const fn new() -> Self {
        Self {
            calls: AtomicU64::new(0),
            cpu_ns: AtomicU64::new(0),
            wall_ns: AtomicU64::new(0),
        }
    }
}

static COUNTERS: [Counter; SECTIONS_COUNT] = [const { Counter::new() }; SECTIONS_COUNT];

/// Measure wall and thread cpu time of a section until dropped (see `perf_section!`)
pub struct Guard {
    section: Section,
    wall: Instant,
    cpu_ns: u64,
}

impl Guard {
    pub fn new(section: Section) -> Self {
        Self {
            section,
            wall: Instant::now(),
            cpu_ns: thread_cpu_ns(),
        }
    }
}

impl Drop for Guard {
    fn drop(&mut self) {
        let counter = &COUNTERS[self.section as usize];
        counter.calls.fetch_add(1, Ordering::Relaxed);
        let cpu = thread_cpu_ns().saturating_sub(self.cpu_ns);
        counter.cpu_ns.fetch_add(cpu, Ordering::Relaxed);
        let wall = self.wall.elapsed().as_nanos() as u64;
        counter.wall_ns.fetch_add(wall, Ordering::Relaxed);
    }
}

/// Cpu time consumed by the current thread (excludes time blocked on locks or sleeping)
fn thread_cpu_ns() -> u64 {
    let mut ts = libc::timespec {
        tv_sec: 0,
        tv_nsec: 0,
    };
    // SAFETY: `ts` is a valid timespec and CLOCK_THREAD_CPUTIME_ID a supported clock
    unsafe { libc::clock_gettime(libc::CLOCK_THREAD_CPUTIME_ID, &mut ts) };
    ts.tv_sec as u64 * 1_000_000_000 + ts.tv_nsec as u64
}

/// Sections measured since last call (during `elapsed`), by decreasing cpu time, one line each
pub fn take_sections(elapsed: Duration) -> Vec<String> {
    let mut rows = COUNTERS
        .iter()
        .zip(SECTIONS_NAMES)
        .map(|(counter, name)| {
            let calls = counter.calls.swap(0, Ordering::Relaxed);
            let cpu = Duration::from_nanos(counter.cpu_ns.swap(0, Ordering::Relaxed));
            let wall = Duration::from_nanos(counter.wall_ns.swap(0, Ordering::Relaxed));
            (name, calls, cpu, wall)
        })
        .filter(|(_, calls, _, _)| *calls > 0)
        .collect::<Vec<_>>();
    rows.sort_by_key(|(_, _, cpu, wall)| std::cmp::Reverse((*cpu, *wall)));

    rows.into_iter()
        .map(|(name, calls, cpu, wall)| {
            let cores = cpu.as_secs_f64() / elapsed.as_secs_f64() * 100.;
            let average = wall.as_micros() / calls as u128;
            format!(
                "section {name} calls={calls} cpu_ms={} cpu_core_percent={cores:.1} wall_ms={} wall_avg_us={average}",
                cpu.as_millis(),
                wall.as_millis()
            )
        })
        .collect()
}
