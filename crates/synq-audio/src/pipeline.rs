//! Per-device real-time pipeline: ring → resampler (drift-trimmed) → output.
//!
//! `DevicePipeline::render` is the body of the device's audio callback. It
//! allocates nothing, takes no locks and never blocks.
//!
//! Alignment model: every device holds its continuous fill (see
//! [`crate::timeline`]) at `target = base_buffer + compensation_i`, where
//! `compensation_i = max_latency - latency_i (+ manual offset)`. A sample
//! captured at time `t` is rendered at `t + target_i` and heard at
//! `t + target_i + latency_i = t + base + max_latency` on **every** device.

use crate::error::AudioError;
use crate::timeline::Timeline;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::Arc;
use synq_sync::drift::{DriftConfig, DriftController};
use synq_sync::monitor::DeviceStats;
use synq_sync::resample::{Resampler, MAX_CHANNELS};
use synq_sync::ring::{ring, RingConsumer, RingProducer};

#[derive(Debug, Clone, Copy)]
pub struct PipelineParams {
    pub capture_rate: u32,
    pub device_rate: u32,
    pub channels: usize,
    /// Capacity of the device ring in capture-rate frames.
    pub ring_frames: usize,
    /// Initial fill target in capture-rate frames (base buffer + compensation).
    pub target_frames: usize,
    /// Largest callback size expected; larger callbacks are processed in parts.
    pub max_callback_frames: usize,
}

pub struct PipelineHandles {
    pub producer: RingProducer,
    /// Fill target (capture-rate frames); the engine updates it when latency
    /// compensation changes.
    pub target: Arc<AtomicUsize>,
}

pub struct DevicePipeline {
    cons: RingConsumer,
    resampler: Resampler,
    drift: DriftController,
    stats: Arc<DeviceStats>,
    idle: Arc<AtomicBool>,
    timeline: Arc<Timeline>,
    control_target: Arc<AtomicUsize>,
    applied_target: usize,
    drift_target: usize,
    channels: usize,
    capture_rate: u32,
    device_rate: u32,
    nominal: f64,
    priming: bool,
    scratch_in: Vec<f32>,
    scratch_frames: usize,
    max_cb_frames: usize,
    /// Target changes larger than this realign immediately (brief gap).
    retarget_threshold: usize,
    /// Fill beyond target + this is dropped (hard resync).
    resync_excess: usize,
}

pub fn build(
    p: PipelineParams,
    stats: Arc<DeviceStats>,
    idle: Arc<AtomicBool>,
    timeline: Arc<Timeline>,
) -> Result<(DevicePipeline, PipelineHandles), AudioError> {
    if p.channels == 0 || p.channels > MAX_CHANNELS {
        return Err(AudioError::Params(format!("channel count {} unsupported", p.channels)));
    }
    if p.capture_rate == 0 || p.device_rate == 0 || p.max_callback_frames == 0 {
        return Err(AudioError::Params("zero sample rate or callback size".into()));
    }
    let nominal = p.capture_rate as f64 / p.device_rate as f64;
    if !(0.1..=10.0).contains(&nominal) {
        return Err(AudioError::Params(format!("sample-rate ratio {nominal:.3} out of range")));
    }
    let (producer, cons) = ring(p.ring_frames * p.channels);
    let target = Arc::new(AtomicUsize::new(p.target_frames));
    let scratch_frames = (p.max_callback_frames as f64 * nominal * 1.05).ceil() as usize + 16;
    let resampler = Resampler::new(p.channels, nominal).map_err(|e| AudioError::Params(e.to_string()))?;
    let drift = DriftController::new(DriftConfig::new(p.target_frames as f64), nominal, p.capture_rate as f64);
    let pipe = DevicePipeline {
        cons,
        resampler,
        drift,
        stats,
        idle,
        timeline,
        control_target: target.clone(),
        applied_target: p.target_frames,
        drift_target: p.target_frames,
        channels: p.channels,
        capture_rate: p.capture_rate,
        device_rate: p.device_rate,
        nominal,
        priming: true,
        scratch_in: vec![0.0; scratch_frames * p.channels],
        scratch_frames,
        max_cb_frames: p.max_callback_frames,
        retarget_threshold: (p.capture_rate as usize * 10) / 1000,
        resync_excess: (p.capture_rate as usize) / 5,
    };
    pipe.stats.set_priming(true);
    Ok((pipe, PipelineHandles { producer, target }))
}

impl DevicePipeline {
    fn enter_priming(&mut self) {
        self.priming = true;
        self.stats.set_priming(true);
        self.resampler.reset();
        self.drift.reset();
    }

    /// Audio callback body. `out` is interleaved with `channels` channels.
    pub fn render(&mut self, out: &mut [f32]) {
        let chunk = self.max_cb_frames * self.channels;
        for part in out.chunks_mut(chunk) {
            self.render_chunk(part);
        }
    }

    fn continuous_fill(&self) -> f64 {
        let ring = (self.cons.len() / self.channels) as f64;
        ring + self.timeline.in_flight_frames(self.capture_rate)
    }

    fn render_chunk(&mut self, out: &mut [f32]) {
        let ch = self.channels;
        let frames = out.len() / ch;
        out[frames * ch..].fill(0.0);
        let out = &mut out[..frames * ch];

        // Engine-requested target change.
        let t = self.control_target.load(Ordering::Relaxed);
        if t != self.applied_target {
            let big = t.abs_diff(self.applied_target) > self.retarget_threshold;
            self.applied_target = t;
            if big {
                let fill = self.continuous_fill();
                if fill > t as f64 {
                    self.cons.skip(((fill - t as f64) as usize) * ch);
                } else {
                    self.enter_priming();
                }
            }
        }
        // Never target less than 1.5 callbacks of input or we would underrun by design.
        let min_target = (frames as f64 * self.nominal * 1.5).ceil() as usize;
        let eff = self.applied_target.max(min_target);
        if eff != self.drift_target {
            self.drift_target = eff;
            self.drift.set_target(eff as f64);
        }

        let mut fill = self.continuous_fill();
        if self.priming {
            if fill >= eff as f64 {
                self.priming = false;
                self.stats.set_priming(false);
            } else {
                out.fill(0.0);
                let off = (fill - eff as f64) / self.capture_rate as f64 * 1000.0;
                self.stats.record_callback(off, 0.0);
                return;
            }
        }
        if fill > (eff + self.resync_excess) as f64 {
            self.cons.skip(((fill - eff as f64) as usize) * ch);
            self.stats.record_overrun();
            fill = self.continuous_fill();
        }

        let dt = frames as f64 / self.device_rate as f64;
        let ratio = self.drift.update(fill, dt);
        self.resampler.set_ratio(ratio);

        let mut produced = 0;
        while produced < frames {
            let want = (((frames - produced) as f64 * ratio).ceil() as usize + 4).min(self.scratch_frames);
            let got = self.cons.peek_slice(&mut self.scratch_in[..want * ch]) / ch;
            if got == 0 {
                break;
            }
            let (c, p) = self
                .resampler
                .process_limited(&self.scratch_in[..got * ch], &mut out[produced * ch..]);
            self.cons.skip(c * ch);
            produced += p;
            if c == 0 && p == 0 {
                break;
            }
        }
        if produced < frames {
            out[produced * ch..].fill(0.0);
            if !self.idle.load(Ordering::Relaxed) {
                self.stats.record_underrun();
            }
            self.enter_priming();
        }
        self.stats.record_callback(self.drift.offset_ms(), self.drift.correction_ppm());
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use synq_sync::latency::compensation_frames;

    const CAP_RATE: u32 = 48_000;
    const NS: f64 = 1e9;

    struct Dev {
        pipe: DevicePipeline,
        prod: RingProducer,
        stats: Arc<DeviceStats>,
        rate: u32,
        cb: usize,
        ppm: f64,
        lat_s: f64,
        next_t: f64,
        worst: f64,
        measured: usize,
        underruns_before: u64,
    }

    /// Fluid event simulation. Capture index `i` is captured at `i / 48000`
    /// seconds; packets of 480 frames are delivered every 10 ms. Sample values
    /// are `1000 + capture_index`, so output value ↔ capture time. A device's
    /// callback at wall time `t` plays frame `j` acoustically at
    /// `t + j/rate_eff + latency`. Every device must satisfy
    /// `acoustic - capture_time = base + max_latency` within `tol_ms`.
    fn simulate(specs: &[(u32, f64, f64)], base_ms: f64, secs: f64, settle: f64) -> (f64, Vec<(u64, u64)>) {
        let timeline = Arc::new(Timeline::default());
        timeline.use_manual_clock();
        let idle = Arc::new(AtomicBool::new(false));
        let lats: Vec<(f64, f64, u32)> = specs.iter().map(|s| (s.1, 0.0, CAP_RATE)).collect();
        let comp = compensation_frames(&lats);
        let max_lat = specs.iter().map(|s| s.1).fold(0.0, f64::max);
        let base_frames = (base_ms / 1000.0 * CAP_RATE as f64) as usize;

        let mut devs: Vec<Dev> = specs
            .iter()
            .zip(&comp)
            .map(|(&(rate, lat_ms, ppm), &c)| {
                let stats = Arc::new(DeviceStats::default());
                let cb = (rate / 100) as usize;
                let (pipe, h) = build(
                    PipelineParams {
                        capture_rate: CAP_RATE,
                        device_rate: rate,
                        channels: 1,
                        ring_frames: CAP_RATE as usize * 2,
                        target_frames: base_frames + c,
                        max_callback_frames: 4096,
                    },
                    stats.clone(),
                    idle.clone(),
                    timeline.clone(),
                )
                .unwrap();
                Dev {
                    pipe,
                    prod: h.producer,
                    stats,
                    rate,
                    cb,
                    ppm,
                    lat_s: lat_ms / 1000.0,
                    next_t: 0.0,
                    worst: 0.0,
                    measured: 0,
                    underruns_before: 0,
                }
            })
            .collect();

        let expected_delay = base_ms / 1000.0 + max_lat / 1000.0;
        let mut next_prod = 0.01f64; // first packet holds audio captured during 0..10 ms
        let mut produced_frames = 0u64;
        let mut out = vec![0f32; 4096];
        let mut t = 0.0f64;
        while t < secs {
            let (mut tn, mut which) = (next_prod, usize::MAX);
            for (i, d) in devs.iter().enumerate() {
                if d.next_t < tn {
                    tn = d.next_t;
                    which = i;
                }
            }
            t = tn;
            timeline.set_manual_ns((t * NS) as u64);
            if which == usize::MAX {
                // capture packet: 480 frames captured during the previous 10 ms
                let n = 480u64;
                timeline.on_capture(n);
                let block: Vec<f32> = (0..n).map(|k| 1000.0 + (produced_frames + k) as f32).collect();
                for d in devs.iter_mut() {
                    let _ = d.prod.push_slice(&block);
                }
                timeline.on_distributed(n);
                produced_frames += n;
                next_prod += 0.01;
            } else {
                let d = &mut devs[which];
                let buf = &mut out[..d.cb];
                d.pipe.render(buf);
                let rate_eff = d.rate as f64 * (1.0 + d.ppm * 1e-6);
                if t > settle {
                    for (j, &v) in buf.iter().enumerate() {
                        if v == 0.0 {
                            continue; // priming silence
                        }
                        let acoustic = t + j as f64 / rate_eff + d.lat_s;
                        let cap_time = (v as f64 - 1000.0) / CAP_RATE as f64;
                        let err = (acoustic - cap_time - expected_delay).abs();
                        d.worst = d.worst.max(err);
                        d.measured += 1;
                    }
                    if d.underruns_before == 0 {
                        d.underruns_before = d.stats.snapshot().underruns + 1;
                    }
                }
                d.next_t += d.cb as f64 / rate_eff;
            }
        }
        let worst = devs.iter().map(|d| d.worst).fold(0.0, f64::max);
        for d in &devs {
            assert!(d.measured > 1000, "device produced too little audio after settling");
        }
        let counters = devs
            .iter()
            .map(|d| (d.underruns_before - 1, d.stats.snapshot().underruns))
            .collect();
        (worst * 1000.0, counters)
    }

    #[test]
    fn three_mismatched_devices_stay_aligned_within_1ms() {
        // (rate, latency ms, clock error ppm): wired, 44.1k USB, 96k "Bluetooth"
        let specs = [(48_000, 10.0, 120.0), (44_100, 60.0, -80.0), (96_000, 180.0, 0.0)];
        let (worst_ms, underruns) = simulate(&specs, 50.0, 90.0, 40.0);
        assert!(worst_ms < 1.0, "worst alignment error {worst_ms:.3} ms");
        for (before, after) in underruns {
            assert_eq!(before, after, "underrun after settling");
        }
    }

    #[test]
    fn fast_and_slow_clocks_do_not_underrun_over_5_minutes() {
        let specs = [(48_000, 20.0, 500.0), (48_000, 20.0, -500.0)];
        let (worst_ms, underruns) = simulate(&specs, 40.0, 300.0, 60.0);
        assert!(worst_ms < 1.0, "worst alignment error {worst_ms:.3} ms");
        for (before, after) in underruns {
            assert_eq!(before, after);
        }
    }

    fn quick_pipeline(target: usize) -> (DevicePipeline, PipelineHandles, Arc<DeviceStats>, Arc<AtomicBool>, Arc<Timeline>) {
        let stats = Arc::new(DeviceStats::default());
        let idle = Arc::new(AtomicBool::new(false));
        let tl = Arc::new(Timeline::default());
        tl.use_manual_clock();
        let (p, h) = build(
            PipelineParams {
                capture_rate: 48_000,
                device_rate: 48_000,
                channels: 2,
                ring_frames: 48_000,
                target_frames: target,
                max_callback_frames: 1024,
            },
            stats.clone(),
            idle.clone(),
            tl.clone(),
        )
        .unwrap();
        (p, h, stats, idle, tl)
    }

    #[test]
    fn silent_while_priming_then_plays() {
        let (mut p, mut h, stats, _idle, tl) = quick_pipeline(2400);
        let mut out = vec![1.0f32; 960];
        p.render(&mut out);
        assert!(out.iter().all(|&s| s == 0.0));
        assert!(stats.snapshot().priming);
        tl.on_capture(4800);
        h.producer.push_slice(&vec![0.25f32; 4800 * 2]);
        tl.on_distributed(4800);
        p.render(&mut out);
        assert!(!stats.snapshot().priming);
        assert!(out.iter().all(|&s| (s - 0.25).abs() < 1e-4 || s == 0.0));
        assert!(out.iter().filter(|&&s| s != 0.0).count() > 900);
    }

    #[test]
    fn underrun_is_counted_unless_capture_is_idle() {
        let (mut p, mut h, stats, idle, tl) = quick_pipeline(1200);
        tl.on_capture(1500);
        h.producer.push_slice(&vec![0.5f32; 1500 * 2]);
        tl.on_distributed(1500);
        let mut out = vec![0.0f32; 1000 * 2];
        p.render(&mut out); // consumes 1000 of 1500 frames
        p.render(&mut out); // only ~500 left → underrun
        assert_eq!(stats.snapshot().underruns, 1);
        assert!(stats.snapshot().priming, "re-primes after an underrun");

        // Same again, but capture is idle (loopback silence): not an error.
        idle.store(true, Ordering::Relaxed);
        h.producer.push_slice(&vec![0.5f32; 1500 * 2]);
        p.render(&mut out);
        p.render(&mut out);
        p.render(&mut out);
        assert_eq!(stats.snapshot().underruns, 1);
    }

    #[test]
    fn rejects_bad_parameters() {
        let mk = |ch, cr, dr| {
            build(
                PipelineParams { capture_rate: cr, device_rate: dr, channels: ch, ring_frames: 100, target_frames: 10, max_callback_frames: 64 },
                Arc::new(DeviceStats::default()),
                Arc::new(AtomicBool::new(false)),
                Arc::new(Timeline::default()),
            )
            .err()
        };
        assert!(mk(0, 48_000, 48_000).is_some());
        assert!(mk(9, 48_000, 48_000).is_some());
        assert!(mk(2, 48_000, 0).is_some());
        assert!(mk(2, 192_000, 8_000).is_some()); // ratio 24
        assert!(mk(2, 48_000, 44_100).is_none());
    }

    #[test]
    fn large_target_change_realigns_without_panicking() {
        let (mut p, mut h, stats, _idle, tl) = quick_pipeline(2400);
        tl.on_capture(9600);
        h.producer.push_slice(&vec![0.1f32; 9600 * 2]);
        tl.on_distributed(9600);
        let mut out = vec![0.0f32; 480 * 2];
        p.render(&mut out);
        assert!(!stats.snapshot().priming);
        h.target.store(12_000, Ordering::Relaxed); // more fill than available → re-prime
        p.render(&mut out);
        assert!(stats.snapshot().priming);
        h.target.store(1000, Ordering::Relaxed); // less fill → skip ahead, resume
        p.render(&mut out);
        p.render(&mut out);
        assert!(!stats.snapshot().priming);
    }
}
