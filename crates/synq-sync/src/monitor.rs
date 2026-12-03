//! Lock-free per-device health counters and sync classification.
//!
//! The audio callback holds an `Arc<DeviceStats>` and updates it with relaxed
//! atomics; the UI/engine thread reads [`DeviceStats::snapshot`].

use std::sync::atomic::{AtomicBool, AtomicI64, AtomicU64, Ordering};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SyncState {
    /// |offset| below `locked_ms`.
    Locked,
    /// Offset between thresholds; controller is pulling it back.
    Correcting,
    /// Offset too large to be inaudible (or ring starved).
    OutOfSync,
}

#[derive(Debug, Clone, Copy)]
pub struct Thresholds {
    pub locked_ms: f64,
    pub out_of_sync_ms: f64,
}
impl Default for Thresholds {
    fn default() -> Self {
        Self { locked_ms: 1.0, out_of_sync_ms: 10.0 }
    }
}

#[derive(Default)]
pub struct DeviceStats {
    underruns: AtomicU64,
    overruns: AtomicU64,
    /// Offset from target in microseconds (signed).
    offset_us: AtomicI64,
    /// Drift correction in ppm × 1000 (signed).
    correction_mppm: AtomicI64,
    callbacks: AtomicU64,
    priming: AtomicBool,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct StatsSnapshot {
    pub underruns: u64,
    pub overruns: u64,
    pub offset_ms: f64,
    pub correction_ppm: f64,
    pub callbacks: u64,
    /// True while the device is (re)filling its buffer and outputs silence.
    pub priming: bool,
}

impl DeviceStats {
    pub fn record_callback(&self, offset_ms: f64, correction_ppm: f64) {
        self.callbacks.fetch_add(1, Ordering::Relaxed);
        self.offset_us.store((offset_ms * 1000.0) as i64, Ordering::Relaxed);
        self.correction_mppm.store((correction_ppm * 1000.0) as i64, Ordering::Relaxed);
    }
    pub fn set_priming(&self, priming: bool) {
        self.priming.store(priming, Ordering::Relaxed);
    }
    pub fn record_underrun(&self) {
        self.underruns.fetch_add(1, Ordering::Relaxed);
    }
    pub fn record_overrun(&self) {
        self.overruns.fetch_add(1, Ordering::Relaxed);
    }
    pub fn snapshot(&self) -> StatsSnapshot {
        StatsSnapshot {
            underruns: self.underruns.load(Ordering::Relaxed),
            overruns: self.overruns.load(Ordering::Relaxed),
            offset_ms: self.offset_us.load(Ordering::Relaxed) as f64 / 1000.0,
            correction_ppm: self.correction_mppm.load(Ordering::Relaxed) as f64 / 1000.0,
            callbacks: self.callbacks.load(Ordering::Relaxed),
            priming: self.priming.load(Ordering::Relaxed),
        }
    }
}

impl StatsSnapshot {
    pub fn classify(&self, t: Thresholds) -> SyncState {
        let a = self.offset_ms.abs();
        if a < t.locked_ms {
            SyncState::Locked
        } else if a < t.out_of_sync_ms {
            SyncState::Correcting
        } else {
            SyncState::OutOfSync
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;

    #[test]
    fn counters_and_snapshot() {
        let s = DeviceStats::default();
        s.record_underrun();
        s.record_underrun();
        s.record_overrun();
        s.record_callback(-2.5, 120.5);
        let snap = s.snapshot();
        assert_eq!((snap.underruns, snap.overruns, snap.callbacks), (2, 1, 1));
        assert!((snap.offset_ms + 2.5).abs() < 1e-9);
        assert!((snap.correction_ppm - 120.5).abs() < 1e-9);
    }

    #[test]
    fn classification_thresholds() {
        let t = Thresholds::default();
        let mk = |o| StatsSnapshot { underruns: 0, overruns: 0, offset_ms: o, correction_ppm: 0.0, callbacks: 1, priming: false };
        assert_eq!(mk(0.2).classify(t), SyncState::Locked);
        assert_eq!(mk(-4.0).classify(t), SyncState::Correcting);
        assert_eq!(mk(25.0).classify(t), SyncState::OutOfSync);
    }

    #[test]
    fn shared_across_threads() {
        let s = Arc::new(DeviceStats::default());
        let h: Vec<_> = (0..4)
            .map(|_| {
                let s = s.clone();
                std::thread::spawn(move || (0..1000).for_each(|_| s.record_underrun()))
            })
            .collect();
        h.into_iter().for_each(|j| j.join().unwrap());
        assert_eq!(s.snapshot().underruns, 4000);
    }
}
