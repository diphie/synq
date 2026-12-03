//! Bounded lock-free single-producer/single-consumer ring buffer of `f32`.
//!
//! Capacity is rounded up to a power of two. Positions are free-running
//! `usize` counters, so `write - read` is the fill level even after wrap.

use std::cell::UnsafeCell;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;

struct Shared {
    buf: Box<[UnsafeCell<f32>]>,
    mask: usize,
    /// Total samples ever written (producer-owned).
    write: AtomicUsize,
    /// Total samples ever read (consumer-owned).
    read: AtomicUsize,
}

// SAFETY: the producer only writes slots in [read+cap-free.., write) region it
// exclusively owns, the consumer only reads slots in [read, write). Ownership
// is handed over through release/acquire on `write`/`read`.
unsafe impl Sync for Shared {}
unsafe impl Send for Shared {}

pub struct RingProducer(Arc<Shared>);
pub struct RingConsumer(Arc<Shared>);

/// Create a ring with at least `min_capacity` samples.
pub fn ring(min_capacity: usize) -> (RingProducer, RingConsumer) {
    let cap = min_capacity.max(2).next_power_of_two();
    let buf: Box<[UnsafeCell<f32>]> = (0..cap).map(|_| UnsafeCell::new(0.0)).collect();
    let shared = Arc::new(Shared {
        buf,
        mask: cap - 1,
        write: AtomicUsize::new(0),
        read: AtomicUsize::new(0),
    });
    (RingProducer(shared.clone()), RingConsumer(shared))
}

impl RingProducer {
    pub fn capacity(&self) -> usize {
        self.0.mask + 1
    }
    /// Samples currently buffered.
    pub fn len(&self) -> usize {
        let w = self.0.write.load(Ordering::Relaxed);
        let r = self.0.read.load(Ordering::Acquire);
        w.wrapping_sub(r)
    }
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }
    pub fn free(&self) -> usize {
        self.capacity() - self.len()
    }
    /// Write as many samples as fit; returns the number written.
    /// A short return is an **overrun** the caller must account for.
    pub fn push_slice(&mut self, data: &[f32]) -> usize {
        let n = data.len().min(self.free());
        let w = self.0.write.load(Ordering::Relaxed);
        for (i, &s) in data[..n].iter().enumerate() {
            // SAFETY: slot is outside [read, write) so the consumer won't touch it.
            unsafe { *self.0.buf[w.wrapping_add(i) & self.0.mask].get() = s };
        }
        self.0.write.store(w.wrapping_add(n), Ordering::Release);
        n
    }
}

impl RingConsumer {
    pub fn capacity(&self) -> usize {
        self.0.mask + 1
    }
    pub fn len(&self) -> usize {
        let r = self.0.read.load(Ordering::Relaxed);
        let w = self.0.write.load(Ordering::Acquire);
        w.wrapping_sub(r)
    }
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }
    /// Read up to `out.len()` samples; returns the number read.
    /// A short return is an **underrun** the caller must account for.
    pub fn pop_slice(&mut self, out: &mut [f32]) -> usize {
        let n = out.len().min(self.len());
        let r = self.0.read.load(Ordering::Relaxed);
        for (i, o) in out[..n].iter_mut().enumerate() {
            // SAFETY: slot is inside [read, write), producer won't touch it.
            *o = unsafe { *self.0.buf[r.wrapping_add(i) & self.0.mask].get() };
        }
        self.0.read.store(r.wrapping_add(n), Ordering::Release);
        n
    }
    /// Copy without consuming (used by the resampler to look ahead).
    pub fn peek_slice(&self, out: &mut [f32]) -> usize {
        let n = out.len().min(self.len());
        let r = self.0.read.load(Ordering::Relaxed);
        for (i, o) in out[..n].iter_mut().enumerate() {
            *o = unsafe { *self.0.buf[r.wrapping_add(i) & self.0.mask].get() };
        }
        n
    }
    /// Drop up to `n` samples; returns the number dropped.
    pub fn skip(&mut self, n: usize) -> usize {
        let n = n.min(self.len());
        let r = self.0.read.load(Ordering::Relaxed);
        self.0.read.store(r.wrapping_add(n), Ordering::Release);
        n
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn capacity_rounds_up() {
        let (p, c) = ring(100);
        assert_eq!(p.capacity(), 128);
        assert_eq!(c.capacity(), 128);
    }

    #[test]
    fn push_pop_with_wraparound() {
        let (mut p, mut c) = ring(8);
        let mut out = [0.0; 5];
        for round in 0..20 {
            let data: Vec<f32> = (0..5).map(|i| (round * 5 + i) as f32).collect();
            assert_eq!(p.push_slice(&data), 5);
            assert_eq!(c.pop_slice(&mut out), 5);
            assert_eq!(&out[..], &data[..]);
        }
    }

    #[test]
    fn overrun_and_underrun_are_reported() {
        let (mut p, mut c) = ring(4);
        assert_eq!(p.push_slice(&[1.0; 10]), 4, "overrun: only capacity fits");
        let mut out = [0.0; 10];
        assert_eq!(c.pop_slice(&mut out), 4, "underrun: only 4 available");
        assert_eq!(c.pop_slice(&mut out), 0);
    }

    #[test]
    fn peek_and_skip() {
        let (mut p, mut c) = ring(8);
        p.push_slice(&[1.0, 2.0, 3.0]);
        let mut out = [0.0; 2];
        assert_eq!(c.peek_slice(&mut out), 2);
        assert_eq!(out, [1.0, 2.0]);
        assert_eq!(c.len(), 3);
        assert_eq!(c.skip(2), 2);
        assert_eq!(c.pop_slice(&mut out), 1);
        assert_eq!(out[0], 3.0);
    }

    #[test]
    fn threaded_integrity() {
        let (mut p, mut c) = ring(1024);
        const N: usize = 500_000;
        let prod = std::thread::spawn(move || {
            let mut next = 0usize;
            while next < N {
                let end = (next + 64).min(N);
                let chunk: Vec<f32> = (next..end).map(|v| v as f32).collect();
                let w = p.push_slice(&chunk);
                next += w;
                if w == 0 {
                    std::thread::yield_now();
                }
            }
        });
        let mut expect = 0usize;
        let mut buf = [0.0f32; 100];
        while expect < N {
            let n = c.pop_slice(&mut buf);
            for &v in &buf[..n] {
                assert_eq!(v, expect as f32);
                expect += 1;
            }
            if n == 0 {
                std::thread::yield_now();
            }
        }
        prod.join().unwrap();
    }
}
