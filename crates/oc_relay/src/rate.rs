use std::time::Instant;

/// Token bucket: allows `rate` bytes per second, up to `burst` bytes at once
pub struct RateLimit {
    rate: f64,
    burst: f64,
    available: f64,
    last: Instant,
}

impl RateLimit {
    pub fn new(rate: u64, burst: u64) -> Self {
        Self {
            rate: rate as f64,
            burst: burst as f64,
            available: burst as f64,
            last: Instant::now(),
        }
    }

    pub fn allow(&mut self, bytes: u64) -> bool {
        self.refill();
        let bytes = bytes as f64;
        if bytes > self.available {
            return false;
        }
        self.available -= bytes;
        true
    }

    fn refill(&mut self) {
        let now = Instant::now();
        let elapsed = now.duration_since(self.last).as_secs_f64();
        self.available = (self.available + elapsed * self.rate).min(self.burst);
        self.last = now;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_burst_is_limited() {
        let mut rate = RateLimit::new(0, 10);

        assert!(rate.allow(6));
        assert!(!rate.allow(6));
        assert!(rate.allow(4));
    }
}
