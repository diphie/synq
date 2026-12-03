//! Measures the cost of one audio callback (`DevicePipeline::render`) and counts
//! heap allocations made inside it.  Run: `cargo run --release -p synq-audio --example render_bench`

use std::alloc::{GlobalAlloc, Layout, System};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::Arc;
use std::time::Instant;
use synq_audio::pipeline::{build, PipelineParams};
use synq_audio::timeline::Timeline;
use synq_sync::monitor::DeviceStats;

struct Counting;
static ALLOCS: AtomicU64 = AtomicU64::new(0);
unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, l: Layout) -> *mut u8 {
        ALLOCS.fetch_add(1, Ordering::Relaxed);
        System.alloc(l)
    }
    unsafe fn dealloc(&self, p: *mut u8, l: Layout) {
        System.dealloc(p, l)
    }
}
#[global_allocator]
static A: Counting = Counting;

fn main() {
    for (dev_rate, ch) in [(48_000u32, 2usize), (44_100, 2), (96_000, 2), (48_000, 8)] {
        let tl = Arc::new(Timeline::default());
        let (mut pipe, mut h) = build(
            PipelineParams { capture_rate: 48_000, device_rate: dev_rate, channels: ch, ring_frames: 96_000, target_frames: 2880, max_callback_frames: 8192 },
            Arc::new(DeviceStats::default()),
            Arc::new(AtomicBool::new(false)),
            tl.clone(),
        )
        .unwrap();
        let cb = (dev_rate / 100) as usize; // 10 ms callbacks
        let in_per_cb = (480 * ch) as usize;
        let block = vec![0.1f32; in_per_cb];
        let mut out = vec![0f32; cb * ch];
        // warm up / prime
        for _ in 0..50 {
            h.producer.push_slice(&block);
            tl.on_capture(480);
            tl.on_distributed(480);
            pipe.render(&mut out);
        }
        let n = 20_000;
        let before = ALLOCS.load(Ordering::Relaxed);
        let mut worst = 0u128;
        let t0 = Instant::now();
        for _ in 0..n {
            h.producer.push_slice(&block);
            tl.on_capture(480);
            tl.on_distributed(480);
            let t = Instant::now();
            pipe.render(&mut out);
            worst = worst.max(t.elapsed().as_nanos());
        }
        let total = t0.elapsed();
        let allocs = ALLOCS.load(Ordering::Relaxed) - before;
        println!(
            "{dev_rate} Hz x {ch} ch: avg {:.1} µs per 10 ms callback (incl. producer push), worst render {:.1} µs, allocations in {n} callbacks: {allocs}",
            total.as_secs_f64() * 1e6 / n as f64,
            worst as f64 / 1000.0
        );
    }
}
