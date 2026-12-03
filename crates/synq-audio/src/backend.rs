//! Backend traits. Real implementations live in `cpal_backend`; test doubles
//! in `testing`. Streams are created and dropped on the engine thread (CPAL
//! streams are not `Send`), so `StreamHandle` has no `Send` bound.

use crate::error::AudioError;
use crate::timeline::Timeline;
use std::sync::atomic::AtomicU64;
use std::sync::Arc;
use std::thread::Thread;
use synq_devices::DeviceId;
use synq_sync::ring::RingProducer;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct StreamFormat {
    pub sample_rate: u32,
    pub channels: u16,
}

/// Dropping the handle stops and closes the stream.
pub trait StreamHandle {}

pub type RenderFn = Box<dyn FnMut(&mut [f32]) + Send + 'static>;
/// Called from a backend thread when a stream fails (e.g. device unplugged).
pub type ErrorSink = Arc<dyn Fn(String) + Send + Sync>;

/// Producer side of the capture ring, owned by the capture callback.
pub struct CaptureSink {
    producer: RingProducer,
    timeline: Arc<Timeline>,
    waker: Thread,
    dropped: Arc<AtomicU64>,
}

impl CaptureSink {
    pub fn new(producer: RingProducer, timeline: Arc<Timeline>, waker: Thread, dropped: Arc<AtomicU64>) -> Self {
        Self { producer, timeline, waker, dropped }
    }

    /// Real-time safe: no locks, no allocation. `samples` must hold whole
    /// frames. If the ring is full the whole packet is dropped and counted
    /// (never partially written, so frame alignment is preserved).
    pub fn push(&mut self, samples: &[f32], channels: usize) {
        if samples.is_empty() || channels == 0 {
            return;
        }
        if self.producer.free() < samples.len() {
            self.dropped.fetch_add((samples.len() / channels) as u64, std::sync::atomic::Ordering::Relaxed);
            return;
        }
        self.producer.push_slice(samples);
        self.timeline.on_capture((samples.len() / channels) as u64);
        self.waker.unpark();
    }
}

pub trait CaptureBackend: Send + Sync {
    /// Format the capture will deliver. `device` is an output endpoint name to
    /// loop back; `None` means the system default output.
    fn probe(&self, device: Option<&str>) -> Result<StreamFormat, AudioError>;
    fn open(
        &self,
        device: Option<&str>,
        format: StreamFormat,
        sink: CaptureSink,
        errors: ErrorSink,
    ) -> Result<Box<dyn StreamHandle>, AudioError>;
}

pub trait OutputBackend: Send + Sync {
    fn format(&self, id: &DeviceId) -> Result<StreamFormat, AudioError>;
    /// `latency_us` is written by the backend with its best latency estimate
    /// (0 = unknown). `render` is called from the audio thread with an
    /// interleaved f32 buffer of `format.channels` channels to fill.
    fn open(
        &self,
        id: &DeviceId,
        format: StreamFormat,
        render: RenderFn,
        latency_us: Arc<AtomicU64>,
        errors: ErrorSink,
    ) -> Result<Box<dyn StreamHandle>, AudioError>;
}
