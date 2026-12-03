//! Test doubles for the backend traits. They exist so the engine's logic
//! (reconnection, feedback protection, data flow) can be exercised without
//! hardware. They are never used by the shipping applications and never
//! pretend that real playback happened.

use crate::backend::*;
use crate::error::AudioError;
use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use synq_devices::DeviceId;

struct DropGuard(Option<Box<dyn FnOnce() + Send>>);
impl StreamHandle for DropGuard {}
impl Drop for DropGuard {
    fn drop(&mut self) {
        if let Some(f) = self.0.take() {
            f();
        }
    }
}

pub struct MockCapture {
    pub format: Mutex<StreamFormat>,
    sink: Arc<Mutex<Option<CaptureSink>>>,
    errors: Arc<Mutex<Option<ErrorSink>>>,
    fail: Mutex<bool>,
    pub opens: AtomicU64,
}

impl MockCapture {
    pub fn new(sample_rate: u32, channels: u16) -> Self {
        Self {
            format: Mutex::new(StreamFormat { sample_rate, channels }),
            sink: Arc::new(Mutex::new(None)),
            errors: Arc::new(Mutex::new(None)),
            fail: Mutex::new(false),
            opens: AtomicU64::new(0),
        }
    }
    pub fn set_fail(&self, fail: bool) {
        *self.fail.lock().unwrap() = fail;
    }
    pub fn is_open(&self) -> bool {
        self.sink.lock().unwrap().is_some()
    }
    /// Deliver a capture packet as the OS callback would. Returns false when no stream is open.
    pub fn push(&self, samples: &[f32]) -> bool {
        let ch = self.format.lock().unwrap().channels as usize;
        match self.sink.lock().unwrap().as_mut() {
            Some(s) => {
                s.push(samples, ch);
                true
            }
            None => false,
        }
    }
    pub fn trigger_error(&self, msg: &str) {
        if let Some(e) = self.errors.lock().unwrap().as_ref() {
            e(msg.to_string());
        }
    }
}

impl CaptureBackend for MockCapture {
    fn probe(&self, _device: Option<&str>) -> Result<StreamFormat, AudioError> {
        if *self.fail.lock().unwrap() {
            return Err(AudioError::Device("mock capture unavailable".into()));
        }
        Ok(*self.format.lock().unwrap())
    }
    fn open(&self, _d: Option<&str>, _f: StreamFormat, sink: CaptureSink, errors: ErrorSink) -> Result<Box<dyn StreamHandle>, AudioError> {
        if *self.fail.lock().unwrap() {
            return Err(AudioError::Open("mock capture unavailable".into()));
        }
        self.opens.fetch_add(1, Ordering::Relaxed);
        *self.sink.lock().unwrap() = Some(sink);
        *self.errors.lock().unwrap() = Some(errors);
        let slot = self.sink.clone();
        Ok(Box::new(DropGuard(Some(Box::new(move || {
            *slot.lock().unwrap() = None;
        })))))
    }
}

#[derive(Default)]
pub struct MockOutput {
    formats: Mutex<HashMap<String, StreamFormat>>,
    renders: Arc<Mutex<HashMap<String, RenderFn>>>,
    errors: Mutex<HashMap<String, ErrorSink>>,
    latencies: Mutex<HashMap<String, Arc<AtomicU64>>>,
    fail_open: Mutex<HashSet<String>>,
    pub opens: Mutex<HashMap<String, u64>>,
}

impl MockOutput {
    pub fn set_format(&self, id: &str, sample_rate: u32, channels: u16) {
        self.formats.lock().unwrap().insert(id.into(), StreamFormat { sample_rate, channels });
    }
    pub fn set_fail_open(&self, id: &str, fail: bool) {
        let mut f = self.fail_open.lock().unwrap();
        if fail {
            f.insert(id.into());
        } else {
            f.remove(id);
        }
    }
    pub fn is_open(&self, id: &str) -> bool {
        self.renders.lock().unwrap().contains_key(id)
    }
    /// Run the device's audio callback once. Returns false if the stream isn't open.
    pub fn render(&self, id: &str, out: &mut [f32]) -> bool {
        match self.renders.lock().unwrap().get_mut(id) {
            Some(r) => {
                r(out);
                true
            }
            None => false,
        }
    }
    pub fn trigger_error(&self, id: &str, msg: &str) {
        if let Some(e) = self.errors.lock().unwrap().get(id) {
            e(msg.to_string());
        }
    }
    pub fn set_latency_ms(&self, id: &str, ms: f64) {
        if let Some(l) = self.latencies.lock().unwrap().get(id) {
            l.store((ms * 1000.0) as u64, Ordering::Relaxed);
        }
    }
    pub fn open_count(&self, id: &str) -> u64 {
        *self.opens.lock().unwrap().get(id).unwrap_or(&0)
    }
}

impl OutputBackend for MockOutput {
    fn format(&self, id: &DeviceId) -> Result<StreamFormat, AudioError> {
        Ok(self
            .formats
            .lock()
            .unwrap()
            .get(id.as_str())
            .copied()
            .unwrap_or(StreamFormat { sample_rate: 48_000, channels: 2 }))
    }
    fn open(&self, id: &DeviceId, _f: StreamFormat, render: RenderFn, latency_us: Arc<AtomicU64>, errors: ErrorSink) -> Result<Box<dyn StreamHandle>, AudioError> {
        if self.fail_open.lock().unwrap().contains(id.as_str()) {
            return Err(AudioError::Open(format!("mock open failure for {}", id.as_str())));
        }
        *self.opens.lock().unwrap().entry(id.0.clone()).or_insert(0) += 1;
        self.renders.lock().unwrap().insert(id.0.clone(), render);
        self.errors.lock().unwrap().insert(id.0.clone(), errors);
        self.latencies.lock().unwrap().insert(id.0.clone(), latency_us);
        let renders = self.renders.clone();
        let key = id.0.clone();
        Ok(Box::new(DropGuard(Some(Box::new(move || {
            renders.lock().unwrap().remove(&key);
        })))))
    }
}
