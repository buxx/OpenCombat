use std::time::{Duration, Instant};

use oc_individual::IndividualIndex;
use oc_root::geo::WorldVec2;
use rustc_hash::FxHashMap;

/// Time during which a trace is kept after its individual was last seen
pub const TRACE_LIFETIME: Duration = Duration::from_secs(60);

/// Trace of a seen opposite individual which is not visible anymore
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct IndividualTrace {
    /// Position where the individual was last seen
    pub position: WorldVec2,
    /// When the individual was last seen
    pub last: Instant,
}

impl IndividualTrace {
    pub fn new(position: WorldVec2, last: Instant) -> Self {
        Self { position, last }
    }

    pub fn expired(&self, now: Instant) -> bool {
        now.saturating_duration_since(self.last) >= TRACE_LIFETIME
    }

    /// Freshness of the trace: 1.0 when just lost, 0.0 when expiring
    pub fn freshness(&self, now: Instant) -> f32 {
        let elapsed = now.saturating_duration_since(self.last).as_secs_f32();
        (1.0 - elapsed / TRACE_LIFETIME.as_secs_f32()).clamp(0.0, 1.0)
    }
}

/// Opposite individual which can be targeted: a visible one, or the trace of a lost one
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum TargetIndividual {
    Visible(IndividualIndex),
    Trace(IndividualIndex, IndividualTrace),
}

impl TargetIndividual {
    pub fn individual(&self) -> IndividualIndex {
        match self {
            TargetIndividual::Visible(i) | TargetIndividual::Trace(i, _) => *i,
        }
    }
}

/// What a side knows about opposite individuals: the ones currently seen and traces of the
/// ones seen then lost.
#[derive(Debug, Clone, Default)]
pub struct IndividualTraces {
    /// Currently seen individuals, with their position when last seen
    seen: FxHashMap<IndividualIndex, (WorldVec2, Instant)>,
    traces: FxHashMap<IndividualIndex, IndividualTrace>,
}

impl IndividualTraces {
    /// Update with currently `seen` individuals (and their position). Seen individuals lose their
    /// trace; previously seen individuals not seen anymore become a trace; expired traces are
    /// dropped.
    pub fn update(
        &mut self,
        seen: impl IntoIterator<Item = (IndividualIndex, WorldVec2)>,
        now: Instant,
    ) {
        let seen: FxHashMap<IndividualIndex, (WorldVec2, Instant)> = seen
            .into_iter()
            .map(|(i, position)| (i, (position, now)))
            .collect();

        for i in seen.keys() {
            self.traces.remove(i);
        }
        for (i, (position, last)) in self.seen.drain() {
            if !seen.contains_key(&i) {
                self.traces.insert(i, IndividualTrace::new(position, last));
            }
        }
        self.seen = seen;
        self.purge(now);
    }

    /// Like [`Self::update`], then drop traces of individuals which can't be targeted anymore
    /// (like dead ones). `is_target` returns `None` when the individual is unknown: its trace is
    /// kept.
    pub fn refresh(
        &mut self,
        seen: impl IntoIterator<Item = (IndividualIndex, WorldVec2)>,
        is_target: impl Fn(IndividualIndex) -> Option<bool>,
        now: Instant,
    ) {
        self.update(seen, now);
        self.traces.retain(|i, _| is_target(*i) != Some(false));
    }

    /// Drop expired traces
    pub fn purge(&mut self, now: Instant) {
        self.traces.retain(|_, trace| !trace.expired(now));
    }

    /// Drop the trace of given individual (like when it is known as dead)
    pub fn forget(&mut self, i: IndividualIndex) {
        self.traces.remove(&i);
    }

    /// Position where given (currently seen) individual was last seen
    pub fn seen_position(&self, i: IndividualIndex) -> Option<WorldVec2> {
        self.seen.get(&i).map(|(position, _)| *position)
    }

    /// True if given individual is currently seen
    pub fn seen(&self, i: IndividualIndex) -> bool {
        self.seen.contains_key(&i)
    }

    /// Trace of given individual, if not expired
    pub fn get(&self, i: IndividualIndex) -> Option<&IndividualTrace> {
        let now = Instant::now();
        self.traces.get(&i).filter(|trace| !trace.expired(now))
    }

    /// All not expired traces
    pub fn iter(&self) -> impl Iterator<Item = (IndividualIndex, &IndividualTrace)> {
        let now = Instant::now();
        self.traces
            .iter()
            .filter(move |(_, trace)| !trace.expired(now))
            .map(|(i, trace)| (*i, trace))
    }

    /// Nearest trace from `point` within `radius`, matching `filter`
    pub fn nearest(
        &self,
        point: WorldVec2,
        radius: f32,
        filter: impl Fn(IndividualIndex) -> bool,
    ) -> Option<(IndividualIndex, &IndividualTrace)> {
        self.iter()
            .filter(|(i, _)| filter(*i))
            .map(|(i, trace)| (i, trace, trace.position.distance_squared(point)))
            .filter(|(_, _, d)| *d <= radius * radius)
            .min_by(|a, b| a.2.total_cmp(&b.2))
            .map(|(i, trace, _)| (i, trace))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const A: IndividualIndex = IndividualIndex(0);
    const B: IndividualIndex = IndividualIndex(1);

    fn p(x: f32, y: f32) -> WorldVec2 {
        WorldVec2::new(x, y)
    }

    #[test]
    fn test_lost_individual_becomes_trace_at_last_seen_position() {
        let mut traces = IndividualTraces::default();
        let now = Instant::now();

        traces.update([(A, p(1., 1.)), (B, p(2., 2.))], now);
        assert!(traces.get(A).is_none());
        assert!(traces.seen(A));

        traces.update([(B, p(3., 3.))], now + Duration::from_secs(1));
        assert!(!traces.seen(A));
        let trace = traces.traces.get(&A).expect("A must be traced");
        assert_eq!(trace.position, p(1., 1.));
        assert_eq!(trace.last, now);
        assert!(!traces.traces.contains_key(&B));
    }

    #[test]
    fn test_seen_again_individual_drops_its_trace() {
        let mut traces = IndividualTraces::default();
        let now = Instant::now();

        traces.update([(A, p(1., 1.))], now);
        traces.update([], now + Duration::from_secs(1));
        assert!(traces.traces.contains_key(&A));

        traces.update([(A, p(5., 5.))], now + Duration::from_secs(2));
        assert!(!traces.traces.contains_key(&A));
        assert!(traces.seen(A));
    }

    #[test]
    fn test_trace_dropped_after_lifetime() {
        let mut traces = IndividualTraces::default();
        let now = Instant::now();

        traces.update([(A, p(1., 1.))], now);
        traces.update([], now + Duration::from_secs(29));
        assert!(traces.traces.contains_key(&A));

        traces.update([], now + TRACE_LIFETIME);
        assert!(!traces.traces.contains_key(&A));
    }

    #[test]
    fn test_freshness() {
        let now = Instant::now();
        let trace = IndividualTrace::new(p(0., 0.), now);

        assert_eq!(trace.freshness(now), 1.0);
        assert_eq!(trace.freshness(now + TRACE_LIFETIME / 2), 0.5);
        assert_eq!(trace.freshness(now + TRACE_LIFETIME * 2), 0.0);
    }

    #[test]
    fn test_nearest() {
        let mut traces = IndividualTraces::default();
        let now = Instant::now();
        traces.update([(A, p(0., 0.)), (B, p(10., 0.))], now);
        traces.update([], now);

        assert_eq!(
            traces.nearest(p(8., 0.), 5., |_| true).map(|t| t.0),
            Some(B)
        );
        assert_eq!(traces.nearest(p(8., 0.), 5., |i| i != B).map(|t| t.0), None);
        assert_eq!(traces.nearest(p(50., 0.), 5., |_| true).map(|t| t.0), None);
    }

    #[test]
    fn test_refresh() {
        const C: IndividualIndex = IndividualIndex(2);
        let mut traces = IndividualTraces::default();
        let now = Instant::now();
        traces.update([(A, p(0., 0.)), (B, p(1., 0.)), (C, p(2., 0.))], now);

        let is_target = |i| match i {
            A => Some(false),
            B => None,
            _ => Some(true),
        };
        traces.refresh([(C, p(3., 0.))], is_target, now);

        // Seen individual is updated
        assert_eq!(traces.seen_position(C), Some(p(3., 0.)));
        // Not targetable anymore: forgotten
        assert!(!traces.traces.contains_key(&A));
        // Unknown: kept
        assert!(traces.traces.contains_key(&B));
    }
}
