//! Clock-drift control.
//!
//! Each output device runs on its own crystal, so a nominally 48 kHz device
//! consumes slightly more or fewer frames per second than the capture clock
//! produces. If left alone its ring either drains (underrun) or fills
//! (overrun). We observe the ring fill level (smoothed), compare it with a
//! fixed target and trim the resampler ratio with a PI controller:
//!
//! * fill above target → device is draining too slowly → consume *more* input
//!   per output frame (ratio up);
//! * fill below target → ratio down.
//!
//! The proportional term reacts to offset, the integral term learns the
//! device's steady ppm error. The correction is clamped to `max_ppm` so a
//! glitch can never produce audible pitch shifts, and the integrator is
//! frozen while clamped (anti-windup).
//!
//! # Tuning
//!
//! With offset `e` (ms) the plant is an integrator: `de/dt = -1e-3 * (corr - drift)`
//! (ms/s, ppm). With `corr = kp*e + I`, `dI/dt = ki*e` this gives
//! `e'' + 1e-3*kp*e' + 1e-3*ki*e = 0`, i.e. `wn^2 = 1e-3*ki`, `2*zeta*wn = 1e-3*kp`.
//! Defaults `kp = 400`, `ki = 40` give `wn ≈ 0.2 rad/s`, `zeta ≈ 1`
//! (critically damped, ~5 s settling). The EMA on the fill level (~200 ms at
//! 10 ms callbacks) is much faster than that, so it only removes callback-size
//! jitter without destabilising the loop. 1000 ppm ≈ 1.7 cents of pitch.

#[derive(Debug, Clone, Copy)]
pub struct DriftConfig {
    /// Target ring fill, in frames.
    pub target_frames: f64,
    /// Proportional gain: ppm of correction per millisecond of error.
    pub kp_ppm_per_ms: f64,
    /// Integral gain: ppm per (millisecond · second).
    pub ki_ppm_per_ms_s: f64,
    /// Hard limit on |correction|.
    pub max_ppm: f64,
    /// EMA coefficient for the fill measurement, 0 < alpha <= 1.
    pub smoothing: f64,
}

impl DriftConfig {
    pub fn new(target_frames: f64) -> Self {
        Self {
            target_frames,
            kp_ppm_per_ms: 400.0,
            ki_ppm_per_ms_s: 40.0,
            max_ppm: 1000.0,
            smoothing: 0.05,
        }
    }
}

pub struct DriftController {
    cfg: DriftConfig,
    nominal_ratio: f64,
    sample_rate: f64,
    smoothed_fill: Option<f64>,
    integral_ppm: f64,
    correction_ppm: f64,
}

impl DriftController {
    /// `nominal_ratio` is input_rate / output_rate; `sample_rate` is the
    /// device rate (used to convert frames to milliseconds).
    pub fn new(cfg: DriftConfig, nominal_ratio: f64, sample_rate: f64) -> Self {
        Self {
            cfg,
            nominal_ratio,
            sample_rate,
            smoothed_fill: None,
            integral_ppm: 0.0,
            correction_ppm: 0.0,
        }
    }

    /// Call once per audio callback. `fill_frames` is the ring fill measured
    /// at callback start, `dt_secs` the duration of the callback's output.
    /// Returns the ratio to give the resampler.
    pub fn update(&mut self, fill_frames: f64, dt_secs: f64) -> f64 {
        let a = self.cfg.smoothing;
        let s = match self.smoothed_fill {
            None => fill_frames,
            Some(prev) => prev + a * (fill_frames - prev),
        };
        self.smoothed_fill = Some(s);

        let err_ms = (s - self.cfg.target_frames) / self.sample_rate * 1000.0;
        let p = self.cfg.kp_ppm_per_ms * err_ms;
        let candidate_i = self.integral_ppm + self.cfg.ki_ppm_per_ms_s * err_ms * dt_secs;
        let total = p + candidate_i;
        if total.abs() <= self.cfg.max_ppm {
            self.integral_ppm = candidate_i; // only integrate when not saturated
            self.correction_ppm = total;
        } else {
            self.correction_ppm = total.clamp(-self.cfg.max_ppm, self.cfg.max_ppm);
        }
        self.nominal_ratio * (1.0 + self.correction_ppm * 1e-6)
    }

    /// Change the fill target (frames) without resetting the integrator.
    pub fn set_target(&mut self, frames: f64) {
        self.cfg.target_frames = frames;
    }

    /// Current correction in ppm (positive = consuming faster).
    pub fn correction_ppm(&self) -> f64 {
        self.correction_ppm
    }
    /// Smoothed offset from target in milliseconds.
    pub fn offset_ms(&self) -> f64 {
        self.smoothed_fill
            .map(|s| (s - self.cfg.target_frames) / self.sample_rate * 1000.0)
            .unwrap_or(0.0)
    }
    /// Forget history, e.g. after a device reconnect.
    pub fn reset(&mut self) {
        self.smoothed_fill = None;
        self.integral_ppm = 0.0;
        self.correction_ppm = 0.0;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const RATE: f64 = 48_000.0;
    const CB: f64 = 480.0; // output frames per callback

    /// Fluid simulation of one device: producer at exactly RATE, consumer
    /// clock at RATE*(1+drift_ppm). Returns (final fill, worst |offset| after
    /// settling, min fill seen, max fill seen).
    fn simulate(drift_ppm: f64, control: bool, seconds: f64, initial_fill: f64) -> (f64, f64, f64, f64) {
        let target = 2400.0; // 50 ms
        let mut ctl = DriftController::new(DriftConfig::new(target), 1.0, RATE);
        let mut fill = initial_fill;
        let dev_rate = RATE * (1.0 + drift_ppm * 1e-6);
        let dt = CB / dev_rate;
        let mut t = 0.0;
        let (mut worst, mut lo, mut hi) = (0.0f64, f64::MAX, f64::MIN);
        while t < seconds {
            let ratio = if control { ctl.update(fill, dt) } else { 1.0 };
            fill += RATE * dt; // producer
            fill -= CB * ratio; // consumer drains input frames
            t += dt;
            lo = lo.min(fill);
            hi = hi.max(fill);
            if t > seconds * 0.5 {
                worst = worst.max(((fill - target) / RATE * 1000.0).abs());
            }
        }
        (fill, worst, lo, hi)
    }

    #[test]
    fn uncontrolled_drift_accumulates() {
        let (fill, ..) = simulate(300.0, false, 120.0, 2400.0);
        assert!((fill - 2400.0).abs() > 1000.0, "fill {fill} should have wandered");
    }

    #[test]
    fn controller_holds_target_for_fast_and_slow_clocks() {
        for ppm in [-800.0, -300.0, -50.0, 0.0, 50.0, 300.0, 800.0] {
            let (_, worst, lo, hi) = simulate(ppm, true, 180.0, 2400.0);
            assert!(worst < 1.0, "ppm {ppm}: steady-state offset {worst} ms");
            assert!(lo > 0.0 && hi < 9600.0, "ppm {ppm}: fill left safe range ({lo}..{hi})");
        }
    }

    #[test]
    fn recovers_from_initial_offset() {
        let (_, worst, lo, _) = simulate(100.0, true, 240.0, 2400.0 + 960.0); // +20 ms
        assert!(worst < 1.0, "offset after recovery {worst} ms");
        assert!(lo > 0.0);
    }

    #[test]
    fn correction_is_clamped() {
        let mut c = DriftController::new(DriftConfig::new(2400.0), 1.0, RATE);
        let r = c.update(1_000_000.0, 0.01);
        assert!((r - 1.0 - 1000e-6).abs() < 1e-12);
        let r = c.update(-1_000_000.0, 0.01);
        assert!(r >= 1.0 - 1000e-6 - 1e-12);
    }

    #[test]
    fn reset_clears_state() {
        let mut c = DriftController::new(DriftConfig::new(2400.0), 1.0, RATE);
        for _ in 0..100 {
            c.update(3000.0, 0.01);
        }
        assert!(c.correction_ppm() != 0.0);
        c.reset();
        assert_eq!(c.correction_ppm(), 0.0);
        assert_eq!(c.offset_ms(), 0.0);
    }
}
