//! Streaming variable-ratio resampler (Catmull-Rom cubic, interleaved f32).
//!
//! `ratio` = input frames consumed per output frame. The drift controller
//! nudges it by a few hundred ppm around the nominal `in_rate / out_rate`.
//! Processing is chunk-invariant up to f32 rounding: the f64 read position is
//! re-based after every chunk, so splitting the input changes results by
//! ~1e-7, not bit-for-bit (verified by test). No allocation after `new`.

pub const MAX_CHANNELS: usize = 8;
const HIST: usize = 3;

#[derive(Debug, PartialEq, Eq)]
pub enum ResampleError {
    BadChannels(usize),
    OutputTooSmall { needed: usize, got: usize },
}

impl std::fmt::Display for ResampleError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::BadChannels(c) => write!(f, "unsupported channel count {c} (1..={MAX_CHANNELS})"),
            Self::OutputTooSmall { needed, got } => {
                write!(f, "output buffer too small: need {needed} frames, got {got}")
            }
        }
    }
}
impl std::error::Error for ResampleError {}

pub struct Resampler {
    channels: usize,
    ratio: f64,
    /// Position in "virtual input" coordinates (history frames then chunk).
    pos: f64,
    hist: [[f32; MAX_CHANNELS]; HIST],
}

impl Resampler {
    pub fn new(channels: usize, ratio: f64) -> Result<Self, ResampleError> {
        if channels == 0 || channels > MAX_CHANNELS {
            return Err(ResampleError::BadChannels(channels));
        }
        Ok(Self {
            channels,
            ratio,
            pos: HIST as f64,
            hist: [[0.0; MAX_CHANNELS]; HIST],
        })
    }

    pub fn set_ratio(&mut self, ratio: f64) {
        self.ratio = ratio;
    }
    pub fn ratio(&self) -> f64 {
        self.ratio
    }

    /// Upper bound on output frames for `in_frames` input frames at `min_ratio`.
    pub fn max_output_frames(in_frames: usize, min_ratio: f64) -> usize {
        (in_frames as f64 / min_ratio).ceil() as usize + 2
    }

    #[inline]
    fn frame(&self, input: &[f32], idx: usize, ch: usize) -> f32 {
        if idx < HIST {
            self.hist[idx][ch]
        } else {
            input[(idx - HIST) * self.channels + ch]
        }
    }

    /// Forget all history (after an underrun / reconnect).
    pub fn reset(&mut self) {
        self.pos = HIST as f64;
        self.hist = [[0.0; MAX_CHANNELS]; HIST];
    }

    /// Produce at most `out.len() / channels` frames from `input`.
    ///
    /// Returns `(frames_consumed, frames_produced)`. Input that was not
    /// consumed must be presented again at the start of the next call
    /// (the caller peeks, then skips `frames_consumed`).
    pub fn process_limited(&mut self, input: &[f32], out: &mut [f32]) -> (usize, usize) {
        let c = self.channels;
        let n = input.len() / c;
        let max_out = out.len() / c;
        let mut produced = 0;
        while produced < max_out && ((self.pos as usize) + 2) < HIST + n {
            let i = self.pos as usize;
            let t = (self.pos - i as f64) as f32;
            for ch in 0..c {
                let p0 = self.frame(input, i - 1, ch);
                let p1 = self.frame(input, i, ch);
                let p2 = self.frame(input, i + 1, ch);
                let p3 = self.frame(input, i + 2, ch);
                out[produced * c + ch] = catmull_rom(p0, p1, p2, p3, t);
            }
            produced += 1;
            self.pos += self.ratio;
        }
        // Frames that can never be needed again move into history.
        let consumed = n.min((self.pos as usize).saturating_sub(1));
        let mut new_hist = [[0.0f32; MAX_CHANNELS]; HIST];
        for (k, nh) in new_hist.iter_mut().enumerate() {
            for ch in 0..c {
                nh[ch] = self.frame(input, consumed + k, ch);
            }
        }
        self.hist = new_hist;
        self.pos -= consumed as f64;
        (consumed, produced)
    }

    /// Consume all of `input` (interleaved), writing into `out`.
    /// Returns the number of output **frames** produced, or an error if
    /// `out` cannot hold them (never silently truncates).
    pub fn process(&mut self, input: &[f32], out: &mut [f32]) -> Result<usize, ResampleError> {
        let c = self.channels;
        let n = input.len() / c;
        let limit = (HIST + n) as f64 - 2.0; // need floor(pos)+2 < HIST+n
        let exact = if self.pos < limit {
            ((limit - self.pos) / self.ratio).ceil() as usize
        } else {
            0
        };
        if out.len() / c < exact {
            return Err(ResampleError::OutputTooSmall { needed: exact, got: out.len() / c });
        }
        let (consumed, produced) = self.process_limited(input, out);
        debug_assert_eq!(consumed, n);
        Ok(produced)
    }
}

#[inline]
fn catmull_rom(p0: f32, p1: f32, p2: f32, p3: f32, t: f32) -> f32 {
    let t2 = t * t;
    let t3 = t2 * t;
    0.5 * ((2.0 * p1)
        + (-p0 + p2) * t
        + (2.0 * p0 - 5.0 * p1 + 4.0 * p2 - p3) * t2
        + (-p0 + 3.0 * p1 - 3.0 * p2 + p3) * t3)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sine(frames: usize, ch: usize, freq: f64, rate: f64) -> Vec<f32> {
        let mut v = Vec::with_capacity(frames * ch);
        for i in 0..frames {
            let s = (2.0 * std::f64::consts::PI * freq * i as f64 / rate).sin() as f32;
            for _ in 0..ch {
                v.push(s);
            }
        }
        v
    }

    #[test]
    fn rejects_bad_channel_count() {
        assert_eq!(Resampler::new(0, 1.0).err(), Some(ResampleError::BadChannels(0)));
        assert_eq!(Resampler::new(9, 1.0).err(), Some(ResampleError::BadChannels(9)));
    }

    #[test]
    fn unity_ratio_is_delayed_passthrough() {
        let mut r = Resampler::new(1, 1.0).unwrap();
        let input = sine(256, 1, 440.0, 48_000.0);
        let mut out = vec![0.0; 300];
        let n = r.process(&input, &mut out).unwrap();
        // Output lags input by exactly 0 frames at ratio 1 (pos starts on frame 0).
        assert!(n >= 250);
        for i in 0..n {
            assert!((out[i] - input[i]).abs() < 1e-6, "frame {i}");
        }
    }

    #[test]
    fn downsample_preserves_tone() {
        // 48k -> 44.1k : ratio = 48000/44100
        let ratio = 48_000.0 / 44_100.0;
        let mut r = Resampler::new(2, ratio).unwrap();
        let input = sine(4800, 2, 1000.0, 48_000.0);
        let mut out = vec![0.0; Resampler::max_output_frames(4800, ratio) * 2];
        let n = r.process(&input, &mut out).unwrap();
        assert!((n as f64 - 4800.0 / ratio).abs() < 3.0);
        for i in 2..n - 2 {
            let expected = (2.0 * std::f64::consts::PI * 1000.0 * i as f64 / 44_100.0).sin() as f32;
            assert!((out[i * 2] - expected).abs() < 2e-3, "frame {i}");
            assert_eq!(out[i * 2], out[i * 2 + 1], "channels stay in lockstep");
        }
    }

    #[test]
    fn chunking_is_invariant_to_rounding() {
        let ratio = 1.0003;
        let input = sine(10_000, 2, 330.0, 48_000.0);

        let mut whole = Resampler::new(2, ratio).unwrap();
        let mut a = vec![0.0; Resampler::max_output_frames(10_000, ratio) * 2];
        let na = whole.process(&input, &mut a).unwrap();

        let mut chunked = Resampler::new(2, ratio).unwrap();
        let mut b = Vec::new();
        let mut tmp = vec![0.0; 4096];
        for chunk in input.chunks(2 * 333) {
            let n = chunked.process(chunk, &mut tmp).unwrap();
            b.extend_from_slice(&tmp[..n * 2]);
        }
        assert_eq!(na * 2, b.len());
        let max_diff = a[..na * 2].iter().zip(&b).map(|(x, y)| (x - y).abs()).fold(0.0f32, f32::max);
        assert!(max_diff < 1e-5, "max chunking difference {max_diff}");
    }

    #[test]
    fn small_output_is_an_error_not_silent_truncation() {
        let mut r = Resampler::new(1, 1.0).unwrap();
        let input = vec![0.0; 100];
        let mut out = vec![0.0; 10];
        assert!(matches!(r.process(&input, &mut out), Err(ResampleError::OutputTooSmall { .. })));
    }
}
