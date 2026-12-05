use std::time::{Duration, Instant};

#[derive(Default)]
pub struct Repeat {
    period: Option<Duration>,
    delay: Duration,
    held: Option<(u32, Instant)>,
}

impl Repeat {
    pub fn configure(&mut self, rate: u32, delay_ms: u32) {
        self.held = None;
        self.period = (rate != 0).then(|| Duration::from_secs_f64(1.0 / f64::from(rate.min(1000))));
        self.delay = Duration::from_millis(u64::from(delay_ms));
    }

    pub fn start(&mut self, key: u32, now: Instant) {
        self.held = self.period.map(|_| (key, now + self.delay));
    }

    pub fn stop(&mut self, key: u32) {
        if self.held.is_some_and(|(held, _)| held == key) {
            self.reset();
        }
    }

    pub fn reset(&mut self) {
        self.held = None;
    }

    pub fn deadline(&self) -> Option<Instant> {
        self.held.map(|(_, deadline)| deadline)
    }

    pub fn due(&mut self, now: Instant) -> Option<u32> {
        let (key, deadline) = self.held?;
        if now < deadline {
            return None;
        }
        // A stalled event loop must not replay a burst of missed repeats.
        self.held = self.period.map(|period| (key, now + period));
        Some(key)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn respects_delay_and_release_and_discards_missed_ticks() {
        let now = Instant::now();
        let mut repeat = Repeat::default();
        repeat.start(108, now);
        assert!(repeat.deadline().is_none());
        repeat.configure(25, 300);
        repeat.start(108, now);
        repeat.stop(103);
        assert_eq!(repeat.due(now + Duration::from_millis(299)), None);
        let delayed = now + Duration::from_secs(2);
        assert_eq!(repeat.due(delayed), Some(108));
        assert_eq!(repeat.due(delayed), None);
        assert_eq!(repeat.deadline(), Some(delayed + Duration::from_millis(40)));
        repeat.stop(108);
        assert!(repeat.deadline().is_none());
        repeat.start(14, now);
        repeat.reset();
        assert!(repeat.deadline().is_none());
    }
}
