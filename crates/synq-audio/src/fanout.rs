//! Non-real-time fan-out: reads the capture ring, maps channels and pushes the
//! result into every device ring. Woken by the capture callback (`unpark`),
//! so it sleeps when nothing is being captured.

use crate::timeline::Timeline;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle, Thread};
use std::time::{Duration, Instant};
use synq_sync::monitor::DeviceStats;
use synq_sync::ring::{RingConsumer, RingProducer};

/// Wake-up interval used only to detect capture idleness and shutdown.
const IDLE_CHECK: Duration = Duration::from_millis(250);

/// Convert interleaved `src` (src_ch) to `dst` (dst_ch, len = frames*dst_ch).
/// Rules: equal → copy; mono → duplicate; →mono → average; otherwise copy the
/// common leading channels and zero the rest.
pub fn map_channels(src: &[f32], src_ch: usize, dst: &mut [f32], dst_ch: usize) {
    let frames = src.len() / src_ch;
    debug_assert_eq!(dst.len(), frames * dst_ch);
    if src_ch == dst_ch {
        dst.copy_from_slice(src);
    } else if src_ch == 1 {
        for f in 0..frames {
            dst[f * dst_ch..(f + 1) * dst_ch].fill(src[f]);
        }
    } else if dst_ch == 1 {
        for f in 0..frames {
            dst[f] = src[f * src_ch..(f + 1) * src_ch].iter().sum::<f32>() / src_ch as f32;
        }
    } else {
        let common = src_ch.min(dst_ch);
        for f in 0..frames {
            let d = &mut dst[f * dst_ch..(f + 1) * dst_ch];
            d[..common].copy_from_slice(&src[f * src_ch..f * src_ch + common]);
            d[common..].fill(0.0);
        }
    }
}

pub struct Sink {
    pub key: String,
    pub producer: RingProducer,
    pub channels: usize,
    pub stats: Arc<DeviceStats>,
}

pub type SharedSinks = Arc<Mutex<Vec<Sink>>>;

pub struct FanOut {
    sinks: SharedSinks,
    stop: Arc<AtomicBool>,
    idle: Arc<AtomicBool>,
    thread: Thread,
    join: Option<JoinHandle<()>>,
}

impl FanOut {
    pub fn spawn(mut input: RingConsumer, src_ch: usize, timeline: Arc<Timeline>) -> std::io::Result<Self> {
        let sinks: SharedSinks = Arc::new(Mutex::new(Vec::new()));
        let stop = Arc::new(AtomicBool::new(false));
        let idle = Arc::new(AtomicBool::new(true));
        let (s2, st2, id2) = (sinks.clone(), stop.clone(), idle.clone());
        let join = thread::Builder::new().name("synq-fanout".into()).spawn(move || {
            let mut buf = vec![0f32; 4096 * src_ch];
            let mut scratch: Vec<f32> = Vec::new();
            let mut last_data = Instant::now();
            while !st2.load(Ordering::Acquire) {
                let n = input.pop_slice(&mut buf);
                if n == 0 {
                    thread::park_timeout(IDLE_CHECK);
                    if last_data.elapsed() >= IDLE_CHECK {
                        id2.store(true, Ordering::Release);
                    }
                    continue;
                }
                last_data = Instant::now();
                id2.store(false, Ordering::Release);
                let frames = n / src_ch;
                {
                    let mut sinks = s2.lock().unwrap_or_else(|p| p.into_inner());
                    for s in sinks.iter_mut() {
                        let need = frames * s.channels;
                        if s.producer.free() < need {
                            s.stats.record_overrun();
                            continue;
                        }
                        if s.channels == src_ch {
                            s.producer.push_slice(&buf[..n]);
                        } else {
                            scratch.resize(need, 0.0);
                            map_channels(&buf[..n], src_ch, &mut scratch, s.channels);
                            s.producer.push_slice(&scratch);
                        }
                    }
                }
                timeline.on_distributed(frames as u64);
            }
        })?;
        let thread = join.thread().clone();
        Ok(Self { sinks, stop, idle, thread, join: Some(join) })
    }

    pub fn waker(&self) -> Thread {
        self.thread.clone()
    }
    pub fn sinks(&self) -> SharedSinks {
        self.sinks.clone()
    }
    /// True when no capture packet arrived recently (e.g. loopback silence).
    pub fn idle_flag(&self) -> Arc<AtomicBool> {
        self.idle.clone()
    }

    pub fn add_sink(&self, sink: Sink) {
        self.sinks.lock().unwrap_or_else(|p| p.into_inner()).push(sink);
    }
    pub fn remove_sink(&self, key: &str) {
        self.sinks.lock().unwrap_or_else(|p| p.into_inner()).retain(|s| s.key != key);
    }
}

impl Drop for FanOut {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Release);
        self.thread.unpark();
        if let Some(j) = self.join.take() {
            let _ = j.join();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use synq_sync::ring::ring;

    #[test]
    fn channel_mapping_rules() {
        let mut d = [0.0; 4];
        map_channels(&[1.0, 2.0], 1, &mut d, 2);
        assert_eq!(&d[..4], &[1.0, 1.0, 2.0, 2.0]);
        let mut m = [0.0; 2];
        map_channels(&[1.0, 3.0, 5.0, 7.0], 2, &mut m, 1);
        assert_eq!(m, [2.0, 6.0]);
        let mut six = [9.0; 6];
        map_channels(&[1.0, 2.0], 2, &mut six, 6);
        assert_eq!(six, [1.0, 2.0, 0.0, 0.0, 0.0, 0.0]);
        let mut st = [0.0; 2];
        map_channels(&[1.0, 2.0, 3.0, 4.0, 5.0, 6.0], 6, &mut st, 2);
        assert_eq!(st, [1.0, 2.0]);
    }

    #[test]
    fn fanout_distributes_and_reports_overrun() {
        let (mut cap_p, cap_c) = ring(4096);
        let tl = Arc::new(Timeline::default());
        let fan = FanOut::spawn(cap_c, 2, tl.clone()).unwrap();
        let (dev_p, mut dev_c) = ring(64); // tiny: will overrun
        let stats = Arc::new(DeviceStats::default());
        fan.add_sink(Sink { key: "a".into(), producer: dev_p, channels: 1, stats: stats.clone() });

        cap_p.push_slice(&[1.0, 3.0, 5.0, 7.0]); // 2 stereo frames → mono [2, 6]
        tl.on_capture(2);
        fan.waker().unpark();
        let mut out = [0.0; 2];
        let t0 = Instant::now();
        while dev_c.len() < 2 && t0.elapsed() < Duration::from_secs(2) {
            thread::sleep(Duration::from_millis(1));
        }
        assert_eq!(dev_c.pop_slice(&mut out), 2);
        assert_eq!(out, [2.0, 6.0]);

        cap_p.push_slice(&vec![0.5; 400]); // 200 frames > 64 capacity
        fan.waker().unpark();
        let t0 = Instant::now();
        while stats.snapshot().overruns == 0 && t0.elapsed() < Duration::from_secs(2) {
            thread::sleep(Duration::from_millis(1));
        }
        assert_eq!(stats.snapshot().overruns, 1);
    }

    #[test]
    fn drop_stops_thread() {
        let (_p, c) = ring(64);
        let fan = FanOut::spawn(c, 2, Arc::new(Timeline::default())).unwrap();
        drop(fan); // must join without hanging
    }
}
