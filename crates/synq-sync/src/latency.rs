//! Per-device latency compensation.
//!
//! Each backend reports (or the user calibrates) an output latency. To make
//! sound leave every device at the same instant, the lowest-latency devices
//! are delayed until they match the slowest one:
//! `delay_i = max_latency - latency_i + manual_offset_i`.
//! The delay is realised by pre-filling the device ring with silence, so it
//! costs nothing in the real-time callback.

/// Compute per-device extra delay in **frames** (at each device's own rate).
///
/// `devices` holds `(latency_ms, manual_offset_ms, sample_rate)`. A negative
/// total (manual offset larger than the headroom) is clamped to zero.
pub fn compensation_frames(devices: &[(f64, f64, u32)]) -> Vec<usize> {
    let max = devices
        .iter()
        .map(|d| d.0)
        .fold(0.0f64, f64::max);
    devices
        .iter()
        .map(|&(lat, manual, rate)| {
            let ms = (max - lat + manual).max(0.0);
            (ms / 1000.0 * rate as f64).round() as usize
        })
        .collect()
}

/// Convert a latency estimate in frames to milliseconds.
pub fn frames_to_ms(frames: u64, rate: u32) -> f64 {
    frames as f64 * 1000.0 / rate as f64
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn slowest_device_gets_no_delay() {
        // wired 10 ms, USB 25 ms, bluetooth 180 ms
        let d = compensation_frames(&[(10.0, 0.0, 48_000), (25.0, 0.0, 48_000), (180.0, 0.0, 48_000)]);
        assert_eq!(d, vec![8160, 7440, 0]);
    }

    #[test]
    fn respects_each_devices_sample_rate() {
        let d = compensation_frames(&[(0.0, 0.0, 44_100), (100.0, 0.0, 44_100), (50.0, 0.0, 96_000)]);
        assert_eq!(d, vec![4410, 0, 4800]);
    }

    #[test]
    fn manual_offset_adds_and_clamps() {
        let d = compensation_frames(&[(50.0, 20.0, 48_000), (100.0, -30.0, 48_000)]);
        assert_eq!(d, vec![(70.0 / 1000.0 * 48000.0) as usize, 0]);
    }

    #[test]
    fn empty_and_single() {
        assert!(compensation_frames(&[]).is_empty());
        assert_eq!(compensation_frames(&[(42.0, 0.0, 48_000)]), vec![0]);
    }

    #[test]
    fn frames_ms_roundtrip() {
        assert_eq!(frames_to_ms(48_000, 48_000), 1000.0);
    }
}
