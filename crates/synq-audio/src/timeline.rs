//! Shared capture timeline.
//!
//! Capture delivers audio in bursts (one packet per ~10 ms). Measuring a
//! device's buffer fill at its own callback instants would therefore see a
//! sawtooth whose phase differs per device, and devices would settle up to one
//! burst apart even with a perfectly tuned controller. Instead every device
//! measures its fill against a continuous estimate of "frames captured so far":
//!
//! `fill = frames in the device ring + (captured_estimate - distributed)`
//!
//! where `captured_estimate` interpolates linearly inside the current packet.
//! The estimate is exact for steady packet arrival and degrades gracefully
//! (interpolation is capped at the last packet size, and dropped to zero when
//! the capture is idle).

use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Instant;

/// If no packet arrived for this long the capture is treated as idle.
const IDLE_NS: u64 = 100_000_000;

pub struct Timeline {
    epoch: Instant,
    captured: AtomicU64,
    distributed: AtomicU64,
    last_push_ns: AtomicU64,
    last_push_frames: AtomicU64,
    /// Test clock: when `manual` is set, `now_ns` returns `manual_ns`.
    manual: std::sync::atomic::AtomicBool,
    manual_ns: AtomicU64,
}

impl Default for Timeline {
    fn default() -> Self {
        Self {
            epoch: Instant::now(),
            captured: AtomicU64::new(0),
            distributed: AtomicU64::new(0),
            last_push_ns: AtomicU64::new(0),
            last_push_frames: AtomicU64::new(0),
            manual: std::sync::atomic::AtomicBool::new(false),
            manual_ns: AtomicU64::new(0),
        }
    }
}

impl Timeline {
    fn now_ns(&self) -> u64 {
        if self.manual.load(Ordering::Relaxed) {
            self.manual_ns.load(Ordering::Relaxed)
        } else {
            self.epoch.elapsed().as_nanos() as u64
        }
    }

    /// Switch to a caller-driven clock (simulation / tests only).
    pub fn use_manual_clock(&self) {
        self.manual.store(true, Ordering::Relaxed);
    }
    pub fn set_manual_ns(&self, ns: u64) {
        self.manual_ns.store(ns, Ordering::Relaxed);
    }

    /// Capture side: a packet of `frames` was just delivered.
    pub fn on_capture(&self, frames: u64) {
        self.last_push_frames.store(frames, Ordering::Relaxed);
        self.last_push_ns.store(self.now_ns(), Ordering::Relaxed);
        self.captured.fetch_add(frames, Ordering::Release);
    }

    /// Fan-out side: `frames` were handed to every device ring.
    pub fn on_distributed(&self, frames: u64) {
        self.distributed.fetch_add(frames, Ordering::Release);
    }

    /// Deterministic variant for simulation: `now_ns` supplied by the caller.
    pub fn on_capture_at(&self, frames: u64, now_ns: u64) {
        self.last_push_frames.store(frames, Ordering::Relaxed);
        self.last_push_ns.store(now_ns, Ordering::Relaxed);
        self.captured.fetch_add(frames, Ordering::Release);
    }

    /// Frames captured but not yet in device rings (≥ 0), including the
    /// interpolated part of the packet currently "in flight".
    pub fn in_flight_frames(&self, capture_rate: u32) -> f64 {
        self.in_flight_at(capture_rate, self.now_ns())
    }

    pub fn in_flight_at(&self, capture_rate: u32, now_ns: u64) -> f64 {
        let captured = self.captured.load(Ordering::Acquire);
        let distributed = self.distributed.load(Ordering::Acquire);
        let pending = captured.saturating_sub(distributed) as f64;
        let dt = now_ns.saturating_sub(self.last_push_ns.load(Ordering::Relaxed));
        let fluid = if dt >= IDLE_NS {
            0.0
        } else {
            let last = self.last_push_frames.load(Ordering::Relaxed) as f64;
            (dt as f64 * 1e-9 * capture_rate as f64).min(last)
        };
        pending + fluid
    }

    pub fn captured_frames(&self) -> u64 {
        self.captured.load(Ordering::Relaxed)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn interpolates_inside_packet_and_caps() {
        let t = Timeline::default();
        t.on_capture_at(480, 1_000_000_000);
        t.on_distributed(480);
        // 5 ms after a 480-frame packet at 48 kHz → 240 frames in flight.
        let f = t.in_flight_at(48_000, 1_005_000_000);
        assert!((f - 240.0).abs() < 1e-6);
        // capped at one packet
        assert!((t.in_flight_at(48_000, 1_050_000_000) - 480.0).abs() < 1e-6);
        // idle → zero
        assert_eq!(t.in_flight_at(48_000, 1_500_000_000), 0.0);
    }

    #[test]
    fn counts_undistributed_frames() {
        let t = Timeline::default();
        t.on_capture_at(480, 0);
        assert!((t.in_flight_at(48_000, 0) - 480.0).abs() < 1e-9);
        t.on_distributed(480);
        assert!(t.in_flight_at(48_000, 0).abs() < 1e-9);
    }
}
