/// Turns per-adapter in-octet counters sampled once per tick into a download speed.
pub struct Tracker {
    prev: Vec<([u8; 16], u64)>,
    scratch: Vec<([u8; 16], u64)>,
    ts: f64,
    has_ts: bool,
    elapsed: f64,
    in_window: bool,
    included: usize,
    bytes: f64,
    comparable: bool,
}

pub struct Reading {
    pub included: usize,
    pub comparable: bool,
    pub speed: f64,
}

impl Reading {
    pub fn available(&self) -> bool {
        self.included > 0
    }

    pub fn measuring(&self) -> bool {
        self.available() && !self.comparable
    }

    /// Rounded Mbps (full value; only the icon text clamps at 9999).
    pub fn value(&self) -> u32 {
        (self.speed + 0.5) as u32
    }
}

impl Tracker {
    pub const fn new() -> Self {
        Tracker {
            prev: Vec::new(),
            scratch: Vec::new(),
            ts: 0.0,
            has_ts: false,
            elapsed: 0.0,
            in_window: false,
            included: 0,
            bytes: 0.0,
            comparable: false,
        }
    }

    /// Drops the baseline: the next reading is "measuring".
    pub fn reset(&mut self) {
        self.prev.clear();
        self.scratch.clear();
        self.has_ts = false;
    }

    /// Starts a sample at `now` seconds; follow with `add` per included adapter, then `finish`.
    pub fn begin(&mut self, now: f64) {
        self.elapsed = if self.has_ts { now - self.ts } else { 0.0 };
        self.in_window = self.elapsed > 0.0 && self.elapsed <= 10.0;
        self.ts = now;
        self.has_ts = true;
        self.included = 0;
        self.bytes = 0.0;
        self.comparable = false;
        self.scratch.clear();
    }

    pub fn add(&mut self, guid: [u8; 16], in_octets: u64) {
        self.included += 1;
        if self.in_window {
            if let Some(&(_, before)) = self.prev.iter().find(|(g, _)| *g == guid) {
                if in_octets >= before {
                    self.bytes += (in_octets - before) as f64;
                    self.comparable = true;
                }
            }
        }
        self.scratch.push((guid, in_octets));
    }

    pub fn finish(&mut self) -> Reading {
        core::mem::swap(&mut self.prev, &mut self.scratch);
        self.scratch.clear();
        let speed = if self.comparable {
            self.bytes / self.elapsed * 8.0 / 1_000_000.0
        } else {
            0.0
        };
        Reading {
            included: self.included,
            comparable: self.comparable,
            speed,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const A: [u8; 16] = [1; 16];
    const B: [u8; 16] = [2; 16];

    fn sample(t: &mut Tracker, now: f64, rows: &[([u8; 16], u64)]) -> Reading {
        t.begin(now);
        for &(g, v) in rows {
            t.add(g, v);
        }
        t.finish()
    }

    #[test]
    fn first_sample_is_measuring() {
        let mut t = Tracker::new();
        let r = sample(&mut t, 0.0, &[(A, 0)]);
        assert!(r.available() && r.measuring());
        assert_eq!(r.value(), 0);
    }

    #[test]
    fn steady_speed() {
        let mut t = Tracker::new();
        sample(&mut t, 0.0, &[(A, 0)]);
        for i in 1..=3u64 {
            let r = sample(&mut t, i as f64, &[(A, i * 1_250_000)]);
            assert!(!r.measuring());
            assert!((r.speed - 10.0).abs() < 1e-9);
            assert_eq!(r.value(), 10);
        }
    }

    #[test]
    fn adapters_are_summed_and_new_ones_need_a_baseline() {
        let mut t = Tracker::new();
        sample(&mut t, 0.0, &[(A, 0)]);
        let r = sample(&mut t, 1.0, &[(A, 125_000), (B, 9_999_999)]);
        assert!((r.speed - 1.0).abs() < 1e-9);
        let r = sample(&mut t, 2.0, &[(A, 250_000), (B, 10_124_999)]);
        assert!((r.speed - 2.0).abs() < 1e-9);
    }

    #[test]
    fn counter_going_backwards_is_skipped() {
        let mut t = Tracker::new();
        sample(&mut t, 0.0, &[(A, 1_000_000)]);
        let r = sample(&mut t, 1.0, &[(A, 500)]);
        assert!(r.measuring());
        assert_eq!(r.speed, 0.0);
        let r = sample(&mut t, 2.0, &[(A, 125_500)]);
        assert!(!r.measuring());
        assert!((r.speed - 1.0).abs() < 1e-9);
    }

    #[test]
    fn reset_drops_the_baseline() {
        let mut t = Tracker::new();
        sample(&mut t, 0.0, &[(A, 0)]);
        t.reset();
        let r = sample(&mut t, 1.0, &[(A, 125_000)]);
        assert!(r.measuring());
        let r = sample(&mut t, 2.0, &[(A, 250_000)]);
        assert!(!r.measuring());
    }

    #[test]
    fn long_gap_is_not_comparable() {
        let mut t = Tracker::new();
        sample(&mut t, 0.0, &[(A, 0)]);
        assert!(sample(&mut t, 11.0, &[(A, 1_000_000)]).measuring());
    }

    #[test]
    fn no_adapters_is_unavailable() {
        let mut t = Tracker::new();
        let r = sample(&mut t, 0.0, &[]);
        assert!(!r.available() && !r.measuring());
        let r = sample(&mut t, 1.0, &[]);
        assert!(!r.available());
    }

    #[test]
    fn value_is_not_clamped() {
        let r = Reading {
            included: 1,
            comparable: true,
            speed: 123_456.0,
        };
        assert_eq!(r.value(), 123_456);
        let r = Reading { speed: 9999.4, ..r };
        assert_eq!(r.value(), 9999);
        let r = Reading {
            speed: 12_000.0,
            ..r
        };
        assert_eq!(r.value(), 12_000);
        let r = Reading { speed: 0.49, ..r };
        assert_eq!(r.value(), 0);
        let r = Reading { speed: 0.5, ..r };
        assert_eq!(r.value(), 1);
    }

    #[test]
    fn an_idle_adapter_reads_zero_not_measuring() {
        let mut t = Tracker::new();
        sample(&mut t, 0.0, &[(A, 5_000)]);
        for i in 1..=3 {
            let r = sample(&mut t, i as f64, &[(A, 5_000)]);
            assert!(r.comparable && !r.measuring(), "{i}");
            assert_eq!((r.speed, r.value()), (0.0, 0));
        }
    }

    #[test]
    fn speed_uses_the_time_actually_elapsed() {
        let mut t = Tracker::new();
        sample(&mut t, 0.0, &[(A, 0)]);
        // A late tick: 2.5 MB in two seconds is 10 Mbps.
        let r = sample(&mut t, 2.0, &[(A, 2_500_000)]);
        assert!((r.speed - 10.0).abs() < 1e-9, "{}", r.speed);
        // An early one: 625 kB in half a second is 10 Mbps too.
        let r = sample(&mut t, 2.5, &[(A, 3_125_000)]);
        assert!((r.speed - 10.0).abs() < 1e-9, "{}", r.speed);
    }
}
