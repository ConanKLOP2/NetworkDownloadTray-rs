use crate::adapters::{decide, Native, Overrides, STATUS_UP};
use crate::tracker::Tracker;

const FULL_READ_INTERVAL_MS: u64 = 5_000;
const HOT_LIMIT: usize = 8;
const DESC_MAX: usize = 128;

struct Hot {
    guid: [u8; 16],
    luid: u64,
    octets: u64,
    next: u64,
}

/// Feeds the tracker. Polls only the included ("hot") adapters with `GetIfEntry2` and does a full
/// `GetIfTable2` read when the interval is over, the adapter set may have changed, or anything looks off.
pub struct Provider<N: Native> {
    pub native: N,
    hot: Vec<Hot>,
    scratch: Vec<Hot>,
    fast_ok: bool,
    dirty: bool,
    last_full_ms: u64,
    seen_generation: u32,
    #[cfg(test)]
    pub last_read_full: bool,
    desc: [u16; DESC_MAX],
    desc_len: usize,
}

impl<N: Native> Provider<N> {
    pub const fn new(native: N) -> Self {
        Provider {
            native,
            hot: Vec::new(),
            scratch: Vec::new(),
            fast_ok: false,
            dirty: true,
            last_full_ms: 0,
            seen_generation: 0,
            #[cfg(test)]
            last_read_full: true,
            desc: [0; DESC_MAX],
            desc_len: 0,
        }
    }

    /// The next read is a full one (overrides changed, baseline reset, resume).
    pub fn invalidate(&mut self) {
        self.dirty = true;
    }

    #[cfg(test)]
    pub fn full_read_pending(&self) -> bool {
        self.dirty
    }

    /// As after a successful full read: nothing asks for another one.
    #[cfg(test)]
    pub fn settle(&mut self) {
        self.dirty = false;
    }

    /// Description of the first included adapter as of the last full read (the hot set cannot change
    /// between full reads), cut to what a tooltip can hold.
    pub fn description(&self) -> &[u16] {
        &self.desc[..self.desc_len]
    }

    /// Adds every included adapter to `tracker` (which must be inside `begin`..`finish`).
    /// False when the native read failed; nothing was added then.
    pub fn read(&mut self, now_ms: u64, overrides: &Overrides, tracker: &mut Tracker) -> bool {
        if self.can_fast(now_ms) && self.read_fast(tracker) {
            #[cfg(test)]
            {
                self.last_read_full = false;
            }
            return true;
        }
        #[cfg(test)]
        {
            self.last_read_full = true;
        }
        self.read_full(now_ms, overrides, tracker)
    }

    fn can_fast(&self, now_ms: u64) -> bool {
        self.fast_ok
            && !self.dirty
            && self.native.generation() == self.seen_generation
            && now_ms.saturating_sub(self.last_full_ms) < FULL_READ_INTERVAL_MS
    }

    // All adapters are verified before the tracker sees any, so an anomaly leaves it untouched.
    fn read_fast(&mut self, tracker: &mut Tracker) -> bool {
        for h in self.hot.iter_mut() {
            match self.native.entry(h.luid) {
                // A reused Luid must not attribute another adapter's bytes to this GUID.
                Some(e) if e.guid == h.guid && e.status == STATUS_UP && e.in_octets >= h.octets => {
                    h.next = e.in_octets
                }
                _ => return false,
            }
        }
        for h in self.hot.iter_mut() {
            h.octets = h.next;
            tracker.add(h.guid, h.octets);
        }
        true
    }

    fn read_full(&mut self, now_ms: u64, overrides: &Overrides, tracker: &mut Tracker) -> bool {
        // Taken before the read so a change that lands during it forces another full read.
        let generation = self.native.generation();
        self.scratch.clear();
        let scratch = &mut self.scratch;
        let (desc, desc_len) = (&mut self.desc, &mut self.desc_len);
        *desc_len = 0;
        let ok = self.native.full(|r| {
            if decide(r, overrides).included {
                if scratch.is_empty() {
                    *desc_len = r.desc.len().min(DESC_MAX);
                    desc[..*desc_len].copy_from_slice(&r.desc[..*desc_len]);
                }
                tracker.add(r.guid, r.in_octets);
                scratch.push(Hot {
                    guid: r.guid,
                    luid: r.luid,
                    octets: r.in_octets,
                    next: 0,
                });
            }
        });
        if !ok {
            self.scratch.clear();
            self.hot.clear();
            self.desc_len = 0;
            self.fast_ok = false;
            self.dirty = true;
            return false;
        }
        core::mem::swap(&mut self.hot, &mut self.scratch);
        self.fast_ok = (1..=HOT_LIMIT).contains(&self.hot.len());
        self.dirty = false;
        self.last_full_ms = now_ms;
        self.seen_generation = generation;
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::adapters::{Entry, Row};
    use core::cell::Cell;

    #[derive(Clone)]
    struct Fake {
        guid: [u8; 16],
        luid: u64,
        virt: bool,
        up: bool,
        octets: u64,
    }

    #[derive(Default)]
    struct FakeNative {
        rows: Vec<Fake>,
        full_calls: u32,
        entry_calls: u32,
        generation: Cell<u32>,
        fail_full: bool,
        fail_entry: bool,
        swap_guid: bool,
        /// An interface change that lands while the table is being read.
        change_during_full: bool,
        /// Extra characters appended to every description.
        desc_padding: usize,
    }

    fn fake(n: u8, octets: u64) -> Fake {
        Fake {
            guid: [n; 16],
            luid: n as u64 * 100,
            virt: false,
            up: true,
            octets,
        }
    }

    impl Native for FakeNative {
        fn full(&mut self, mut f: impl FnMut(&Row)) -> bool {
            self.full_calls += 1;
            if self.change_during_full {
                self.generation.set(self.generation.get() + 1);
            }
            if self.fail_full {
                return false;
            }
            let name: Vec<u16> = "Ethernet".encode_utf16().collect();
            let mut desc: Vec<u16> = "Intel".encode_utf16().collect();
            desc.resize(desc.len() + self.desc_padding, b'x' as u16);
            for r in &self.rows {
                f(&Row {
                    luid: r.luid,
                    guid: r.guid,
                    name: &name,
                    desc: &desc,
                    typ: if r.virt { 24 } else { 6 },
                    status: if r.up { 1 } else { 2 },
                    in_octets: r.octets,
                });
            }
            true
        }

        fn entry(&mut self, luid: u64) -> Option<Entry> {
            self.entry_calls += 1;
            if self.fail_entry {
                return None;
            }
            let r = self.rows.iter().find(|r| r.luid == luid)?;
            Some(Entry {
                guid: if self.swap_guid { [0xEE; 16] } else { r.guid },
                status: if r.up { 1 } else { 2 },
                in_octets: r.octets,
            })
        }

        fn generation(&self) -> u32 {
            self.generation.get()
        }
    }

    // Runs one tick `ms` after the start; every adapter gains `step` bytes first.
    fn tick(p: &mut Provider<FakeNative>, t: &mut Tracker, ms: u64, step: u64) -> (f64, usize) {
        for r in p.native.rows.iter_mut() {
            r.octets += step;
        }
        t.begin(ms as f64 / 1000.0);
        let ok = p.read(ms, &Overrides::new(), t);
        assert!(ok);
        let r = t.finish();
        (r.speed, r.included)
    }

    fn provider(rows: Vec<Fake>) -> Provider<FakeNative> {
        Provider::new(FakeNative {
            rows,
            ..Default::default()
        })
    }

    #[test]
    fn full_read_happens_exactly_at_the_interval() {
        let mut p = provider(vec![fake(1, 0), fake(2, 0)]);
        let mut t = Tracker::new();
        tick(&mut p, &mut t, 0, 0);
        assert_eq!((p.native.full_calls, p.native.entry_calls), (1, 0));
        for ms in [1000, 2000, 3000, 4000, 4999] {
            tick(&mut p, &mut t, ms, 0);
            assert!(!p.last_read_full, "{ms}");
        }
        assert_eq!((p.native.full_calls, p.native.entry_calls), (1, 10));
        tick(&mut p, &mut t, 5000, 0);
        assert!(p.last_read_full);
        assert_eq!(p.native.full_calls, 2);
        tick(&mut p, &mut t, 6000, 0);
        assert!(!p.last_read_full);
        tick(&mut p, &mut t, 10000, 0);
        assert!(p.last_read_full);
    }

    #[test]
    fn fast_and_full_reads_give_the_same_speed() {
        let mut p = provider(vec![fake(1, 0), fake(2, 0)]);
        let mut t = Tracker::new();
        let (s, n) = tick(&mut p, &mut t, 0, 0);
        assert_eq!((s, n), (0.0, 2));
        for ms in (1000..=12000).step_by(1000) {
            // 1.25 MB per adapter per second = 20 Mbps in total.
            let (speed, n) = tick(&mut p, &mut t, ms, 1_250_000);
            assert_eq!(n, 2);
            assert!((speed - 20.0).abs() < 1e-9, "{ms}: {speed}");
        }
    }

    #[test]
    fn network_change_forces_a_full_read() {
        let mut p = provider(vec![fake(1, 0)]);
        let mut t = Tracker::new();
        tick(&mut p, &mut t, 0, 0);
        tick(&mut p, &mut t, 1000, 10);
        assert!(!p.last_read_full);
        p.native.generation.set(1);
        tick(&mut p, &mut t, 2000, 10);
        assert!(p.last_read_full);
        tick(&mut p, &mut t, 3000, 10);
        assert!(!p.last_read_full);
    }

    #[test]
    fn invalidate_forces_a_full_read() {
        let mut p = provider(vec![fake(1, 0)]);
        let mut t = Tracker::new();
        tick(&mut p, &mut t, 0, 0);
        p.invalidate();
        tick(&mut p, &mut t, 1000, 10);
        assert!(p.last_read_full);
    }

    #[test]
    fn anomalies_fall_back_to_a_full_read_in_the_same_tick() {
        type Apply = fn(&mut FakeNative);
        let anomalies: [(&str, Apply); 4] = [
            ("entry error", |n| n.fail_entry = true),
            ("guid mismatch", |n| n.swap_guid = true),
            ("status not up", |n| n.rows[0].up = false),
            ("counter backwards", |n| n.rows[0].octets = 5),
        ];
        for (name, apply) in anomalies {
            let mut p = provider(vec![fake(1, 1000), fake(2, 1000)]);
            let mut t = Tracker::new();
            tick(&mut p, &mut t, 0, 0);
            tick(&mut p, &mut t, 1000, 0);
            assert!(!p.last_read_full);
            apply(&mut p.native);
            let full_before = p.native.full_calls;
            t.begin(2.0);
            assert!(p.read(2000, &Overrides::new(), &mut t), "{name}");
            t.finish();
            assert!(p.last_read_full, "{name}");
            assert_eq!(p.native.full_calls, full_before + 1, "{name}");
        }
    }

    #[test]
    fn anomaly_does_not_leave_a_partial_sample_in_the_tracker() {
        let mut p = provider(vec![fake(1, 1000), fake(2, 1000)]);
        let mut t = Tracker::new();
        tick(&mut p, &mut t, 0, 0);
        // Only the second adapter goes backwards: the first must not be added twice.
        p.native.rows[1].octets = 1;
        t.begin(1.0);
        p.read(1000, &Overrides::new(), &mut t);
        let r = t.finish();
        assert_eq!(r.included, 2);
    }

    #[test]
    fn full_read_failure_adds_nothing_and_retries() {
        let mut p = provider(vec![fake(1, 0)]);
        let mut t = Tracker::new();
        p.native.fail_full = true;
        t.begin(0.0);
        assert!(!p.read(0, &Overrides::new(), &mut t));
        assert!(!t.finish().available());
        p.native.fail_full = false;
        tick(&mut p, &mut t, 1000, 0);
        assert!(p.last_read_full);
        tick(&mut p, &mut t, 2000, 0);
        assert!(!p.last_read_full);
    }

    #[test]
    fn more_than_eight_hot_adapters_always_read_full() {
        let rows = (1..=9).map(|n| fake(n, 0)).collect();
        let mut p = provider(rows);
        let mut t = Tracker::new();
        for ms in [0, 1000, 2000] {
            tick(&mut p, &mut t, ms, 0);
            assert!(p.last_read_full);
        }
        assert_eq!(p.native.entry_calls, 0);
        // Eight is still fast.
        let mut p = provider((1..=8).map(|n| fake(n, 0)).collect());
        tick(&mut p, &mut t, 0, 0);
        tick(&mut p, &mut t, 1000, 0);
        assert!(!p.last_read_full);
    }

    #[test]
    fn excluded_adapters_are_not_polled_and_a_new_one_waits_for_the_next_full_read() {
        let mut virt = fake(2, 0);
        virt.virt = true;
        let mut p = provider(vec![fake(1, 0), virt]);
        let mut t = Tracker::new();
        tick(&mut p, &mut t, 0, 0);
        let (_, n) = tick(&mut p, &mut t, 1000, 0);
        assert_eq!(n, 1);
        assert_eq!(p.native.entry_calls, 1);
        // A new adapter appears: it is not seen until the full read, and then it starts with a baseline.
        p.native.rows.push(fake(3, 7_000_000_000));
        let (speed, n) = tick(&mut p, &mut t, 2000, 1_250_000);
        assert_eq!(n, 1);
        assert!((speed - 10.0).abs() < 1e-9);
        for ms in [3000, 4000] {
            tick(&mut p, &mut t, ms, 1_250_000);
        }
        let (speed, n) = tick(&mut p, &mut t, 5000, 1_250_000);
        assert!(p.last_read_full);
        assert_eq!(n, 2);
        assert!(
            (speed - 10.0).abs() < 1e-9,
            "no spike from the new counter: {speed}"
        );
        let (speed, n) = tick(&mut p, &mut t, 6000, 1_250_000);
        assert_eq!(n, 2);
        assert!((speed - 20.0).abs() < 1e-9);
    }

    #[test]
    fn override_change_after_invalidate_is_picked_up_at_once() {
        let mut p = provider(vec![fake(1, 0), fake(2, 0)]);
        let mut t = Tracker::new();
        tick(&mut p, &mut t, 0, 0);
        let mut map = std::collections::BTreeMap::new();
        map.insert(crate::adapters::guid_string(&[2; 16]), false);
        let ov = Overrides::from_settings(&map);
        p.invalidate();
        t.reset();
        t.begin(1.0);
        p.read(1000, &ov, &mut t);
        assert_eq!(t.finish().included, 1);
        assert!(p.last_read_full);
    }

    // The software loopback exists and is up on every Windows machine; forcing it in (and everything
    // else out) makes the hot set independent of the real adapters.
    #[test]
    fn the_real_native_source_takes_the_fast_path_for_an_included_adapter() {
        let mut loopback = None;
        let mut map = std::collections::BTreeMap::new();
        let ok = unsafe {
            crate::adapters::for_each_row(|r| {
                let chosen = loopback.is_none() && r.typ == 24 && r.status == STATUS_UP;
                if chosen {
                    loopback = Some(r.guid);
                }
                map.insert(crate::adapters::guid_string(&r.guid), chosen);
            })
        };
        assert!(ok);
        let loopback = loopback.expect("no loopback interface");
        let overrides = Overrides::from_settings(&map);
        let mut p = Provider::new(crate::adapters::SystemNative::new());
        let mut t = Tracker::new();
        // A real interface change between the two reads rightly forces a full one: try again.
        let fast = (0..5).any(|_| {
            p.invalidate();
            t.reset();
            t.begin(0.0);
            assert!(p.read(0, &overrides, &mut t));
            assert!(p.last_read_full);
            assert_eq!(t.finish().included, 1);
            t.begin(1.0);
            assert!(p.read(1000, &overrides, &mut t));
            let r = t.finish();
            assert_eq!(r.included, 1);
            assert!(!r.measuring() && r.speed >= 0.0);
            !p.last_read_full
        });
        assert!(fast, "GetIfEntry2 never matched the full read");
        assert_eq!(p.hot.len(), 1);
        assert_eq!(p.hot[0].guid, loopback);
    }

    #[test]
    fn the_description_is_that_of_the_included_adapter_and_clears_on_failure() {
        let mut virt = fake(1, 0);
        virt.virt = true;
        let mut p = provider(vec![virt, fake(2, 0)]);
        let mut t = Tracker::new();
        tick(&mut p, &mut t, 0, 0);
        assert_eq!(String::from_utf16_lossy(p.description()), "Intel");
        tick(&mut p, &mut t, 1000, 0);
        assert_eq!(String::from_utf16_lossy(p.description()), "Intel");
        p.native.fail_full = true;
        p.invalidate();
        t.begin(2.0);
        assert!(!p.read(2000, &Overrides::new(), &mut t));
        assert!(p.description().is_empty());
    }

    #[test]
    fn steady_ticks_do_not_allocate() {
        let mut p = provider(vec![fake(1, 0), fake(2, 0)]);
        let mut t = Tracker::new();
        for ms in [0, 1000, 2000] {
            tick(&mut p, &mut t, ms, 1000);
        }
        let before = crate::alloc_count::get();
        for ms in [3000, 4000] {
            p.native.rows[0].octets += 1000;
            t.begin(ms as f64 / 1000.0);
            p.read(ms, &Overrides::new(), &mut t);
            let r = t.finish();
            let mut tip = [0u16; 128];
            crate::render::write_tip(
                &mut tip,
                r.measuring(),
                r.available(),
                r.value(),
                crate::render::Source::Adapter(p.description()),
            );
        }
        assert_eq!(crate::alloc_count::get() - before, 0);
        assert!(!p.last_read_full);
    }

    #[test]
    fn a_change_that_lands_during_a_full_read_forces_the_next_one() {
        let mut p = provider(vec![fake(1, 0)]);
        let mut t = Tracker::new();
        p.native.change_during_full = true;
        tick(&mut p, &mut t, 0, 0);
        p.native.change_during_full = false;
        tick(&mut p, &mut t, 1000, 0);
        assert!(p.last_read_full);
        tick(&mut p, &mut t, 2000, 0);
        assert!(!p.last_read_full);
    }

    #[test]
    fn with_nothing_included_every_read_is_full() {
        let mut down = fake(1, 0);
        down.up = false;
        let mut p = provider(vec![down]);
        let mut t = Tracker::new();
        tick(&mut p, &mut t, 0, 0);
        // An adapter that came up without a notification is seen on the very next tick.
        p.native.rows[0].up = true;
        let (_, n) = tick(&mut p, &mut t, 1000, 0);
        assert!(p.last_read_full);
        assert_eq!(n, 1);
    }

    #[test]
    fn a_description_longer_than_the_buffer_is_cut() {
        let mut p = provider(vec![fake(1, 0)]);
        p.native.desc_padding = 300;
        let mut t = Tracker::new();
        tick(&mut p, &mut t, 0, 0);
        let want = format!("Intel{}", "x".repeat(DESC_MAX - 5));
        assert_eq!(String::from_utf16_lossy(p.description()), want);
    }
}
