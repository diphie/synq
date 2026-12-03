//! Engine controller.
//!
//! One owner thread holds every audio stream (CPAL streams are not `Send`),
//! processes commands from the UI, and reacts to stream errors and device
//! changes. It sleeps on a channel when sync is off, and wakes only every
//! `poll_interval` while sync is on (CPAL offers no hot-plug notification; see
//! README "Known limitations").

use crate::status::*;
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::mpsc::{self, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};
use synq_audio::fanout::{FanOut, Sink};
use synq_audio::pipeline::{self, PipelineParams};
use synq_audio::timeline::Timeline;
use synq_audio::{AudioError, CaptureBackend, CaptureSink, ErrorSink, OutputBackend, StreamFormat, StreamHandle};
use synq_devices::{DeviceEnumerator, DeviceId, DeviceInfo, DeviceKind};
use synq_sync::latency::compensation_frames;
use synq_sync::monitor::{DeviceStats, Thresholds};
use synq_sync::ring::ring;

#[derive(Debug, thiserror::Error)]
pub enum EngineError {
    #[error("'{0}' is both the capture source and a selected output; its own output would be captured again (feedback). Capture a different device, e.g. a virtual cable, or deselect it")]
    FeedbackLoop(String),
    #[error(transparent)]
    Audio(#[from] AudioError),
    #[error("could not list audio devices: {0}")]
    Devices(String),
    #[error("the engine has shut down")]
    Stopped,
}

#[derive(Debug, Clone, PartialEq)]
pub struct EngineConfig {
    pub capture_device: Option<String>,
    pub buffer_ms: u32,
    pub selected: BTreeSet<String>,
    pub offsets_ms: BTreeMap<String, f64>,
    pub auto_reconnect: bool,
}

impl Default for EngineConfig {
    fn default() -> Self {
        Self { capture_device: None, buffer_ms: 60, selected: BTreeSet::new(), offsets_ms: BTreeMap::new(), auto_reconnect: true }
    }
}

#[derive(Clone)]
pub struct Backends {
    pub enumerator: Arc<dyn DeviceEnumerator>,
    pub capture: Arc<dyn CaptureBackend>,
    pub output: Arc<dyn OutputBackend>,
}

impl Backends {
    /// CPAL/WASAPI backends for the current platform.
    #[cfg(feature = "system-backends")]
    pub fn system() -> Self {
        Self {
            enumerator: Arc::new(synq_devices::cpal_backend::CpalEnumerator),
            capture: Arc::new(synq_audio::cpal_backend::CpalCapture),
            output: Arc::new(synq_audio::cpal_backend::CpalOutput),
        }
    }
}

#[derive(Debug, Clone, Copy)]
pub struct EngineOptions {
    /// Device re-scan interval while sync is on.
    pub poll_interval: Duration,
    /// Delay before the first latency/compensation pass after (re)opening streams.
    pub settle_delay: Duration,
    /// Minimum wait before retrying a failed stream.
    pub retry_backoff: Duration,
}
impl Default for EngineOptions {
    fn default() -> Self {
        Self { poll_interval: Duration::from_secs(2), settle_delay: Duration::from_millis(400), retry_backoff: Duration::from_secs(2) }
    }
}

enum Cmd {
    SetEnabled(bool, Sender<Result<(), EngineError>>),
    Configure(EngineConfig, Sender<Result<(), EngineError>>),
    Refresh(Sender<()>),
    StreamError { key: Option<String>, msg: String },
    Shutdown,
}

struct OutputView {
    stats: Arc<DeviceStats>,
    latency_us: Arc<AtomicU64>,
    compensation_ms: f64,
}

#[derive(Default)]
struct View {
    enabled: bool,
    capture_device: Option<String>,
    capture_running: bool,
    capture_idle: Option<Arc<AtomicBool>>,
    capture_format: Option<StreamFormat>,
    capture_dropped: Option<Arc<AtomicU64>>,
    capture_error: Option<String>,
    devices: Vec<DeviceInfo>,
    selected: BTreeSet<String>,
    offsets: BTreeMap<String, f64>,
    active: HashMap<String, OutputView>,
    failed: HashMap<String, String>,
    last_error: Option<String>,
}

pub struct Engine {
    tx: Sender<Cmd>,
    view: Arc<Mutex<View>>,
    join: Mutex<Option<JoinHandle<()>>>,
}

impl Engine {
    pub fn start(backends: Backends, config: EngineConfig, opts: EngineOptions) -> std::io::Result<Self> {
        let (tx, rx) = mpsc::channel();
        let view = Arc::new(Mutex::new(View::default()));
        let (view2, tx2) = (view.clone(), tx.clone());
        let (ready_tx, ready_rx) = mpsc::channel();
        // `Core` owns non-`Send` audio streams, so it is built on its own thread.
        let join = std::thread::Builder::new().name("synq-engine".into()).spawn(move || {
            let mut core = Core {
                cfg: config,
                be: backends,
                view: view2,
                tx: tx2,
                opts,
                enabled: false,
                capture: None,
                outputs: HashMap::new(),
                devices: Vec::new(),
                retry_at: HashMap::new(),
                capture_retry_at: None,
                capture_error: None,
                last_error: None,
                next_tick: Instant::now(),
            };
            core.run(rx, ready_tx)
        })?;
        // Don't hand out an Engine whose first device scan hasn't been published yet.
        let _ = ready_rx.recv_timeout(Duration::from_secs(10));
        Ok(Self { tx, view, join: Mutex::new(Some(join)) })
    }

    pub fn set_enabled(&self, on: bool) -> Result<(), EngineError> {
        let (r, rx) = mpsc::channel();
        self.tx.send(Cmd::SetEnabled(on, r)).map_err(|_| EngineError::Stopped)?;
        rx.recv().map_err(|_| EngineError::Stopped)?
    }
    pub fn configure(&self, cfg: EngineConfig) -> Result<(), EngineError> {
        let (r, rx) = mpsc::channel();
        self.tx.send(Cmd::Configure(cfg, r)).map_err(|_| EngineError::Stopped)?;
        rx.recv().map_err(|_| EngineError::Stopped)?
    }
    /// Re-scan devices now and wait for the result.
    pub fn refresh(&self) -> Result<(), EngineError> {
        let (r, rx) = mpsc::channel();
        self.tx.send(Cmd::Refresh(r)).map_err(|_| EngineError::Stopped)?;
        rx.recv_timeout(Duration::from_secs(10)).map_err(|_| EngineError::Stopped)
    }

    /// Cheap, lock-light snapshot; safe to call at UI refresh rate.
    pub fn status(&self) -> EngineStatus {
        let v = self.view.lock().unwrap_or_else(|p| p.into_inner());
        build_status(&v)
    }

    /// Stop all streams and the engine thread. Idempotent.
    pub fn shutdown(&self) {
        let _ = self.tx.send(Cmd::Shutdown);
        if let Some(j) = self.join.lock().unwrap_or_else(|p| p.into_inner()).take() {
            let _ = j.join();
        }
    }
}

impl Drop for Engine {
    fn drop(&mut self) {
        self.shutdown();
    }
}

fn build_status(v: &View) -> EngineStatus {
    let idle = v.capture_idle.as_ref().map_or(false, |i| i.load(Ordering::Relaxed));
    let thr = Thresholds::default();
    let mut devices: Vec<DeviceStatus> = v
        .devices
        .iter()
        .map(|d| {
            let id = d.id.0.clone();
            let selected = v.selected.contains(&id);
            let manual = v.offsets.get(&id).copied().unwrap_or(0.0);
            let mut s = DeviceStatus {
                id: id.clone(),
                name: d.name.clone(),
                kind: d.kind,
                is_default: d.is_default,
                selected,
                state: DeviceState::Available,
                sync: SyncLabel::Off,
                latency_ms: None,
                manual_offset_ms: manual,
                compensation_ms: 0.0,
                offset_ms: 0.0,
                correction_ppm: 0.0,
                underruns: 0,
                overruns: 0,
                sample_rate: d.sample_rate,
                channels: d.channels,
                error: None,
            };
            if let Some(a) = v.active.get(&id) {
                let snap = a.stats.snapshot();
                let lat = a.latency_us.load(Ordering::Relaxed);
                s.state = DeviceState::Active;
                s.latency_ms = (lat > 0).then(|| lat as f64 / 1000.0);
                s.compensation_ms = a.compensation_ms;
                s.offset_ms = snap.offset_ms;
                s.correction_ppm = snap.correction_ppm;
                s.underruns = snap.underruns;
                s.overruns = snap.overruns;
                s.sync = if snap.priming {
                    if idle { SyncLabel::Idle } else { SyncLabel::Priming }
                } else {
                    match snap.classify(thr) {
                        synq_sync::monitor::SyncState::Locked => SyncLabel::Locked,
                        synq_sync::monitor::SyncState::Correcting => SyncLabel::Correcting,
                        synq_sync::monitor::SyncState::OutOfSync => SyncLabel::OutOfSync,
                    }
                };
            } else if let Some(e) = v.failed.get(&id) {
                s.state = DeviceState::Failed;
                s.error = Some(e.clone());
            }
            s
        })
        .collect();
    // Selected devices that are not currently connected stay visible, honestly marked.
    for id in &v.selected {
        if !devices.iter().any(|d| &d.id == id) {
            devices.push(DeviceStatus {
                id: id.clone(),
                name: id.clone(),
                kind: DeviceKind::Unknown,
                is_default: false,
                selected: true,
                state: DeviceState::Missing,
                sync: SyncLabel::Off,
                latency_ms: None,
                manual_offset_ms: v.offsets.get(id).copied().unwrap_or(0.0),
                compensation_ms: 0.0,
                offset_ms: 0.0,
                correction_ppm: 0.0,
                underruns: 0,
                overruns: 0,
                sample_rate: None,
                channels: None,
                error: Some("not connected".into()),
            });
        }
    }
    let active_outputs = v.active.len();
    let state = if !v.enabled {
        EngineState::Stopped
    } else if v.capture_running && active_outputs > 0 {
        EngineState::Running
    } else {
        EngineState::Degraded
    };
    EngineStatus {
        sync_enabled: v.enabled,
        state,
        active_outputs,
        capture: CaptureStatus {
            device: v.capture_device.clone(),
            running: v.capture_running,
            idle: v.capture_running && idle,
            sample_rate: v.capture_format.map(|f| f.sample_rate),
            channels: v.capture_format.map(|f| f.channels),
            dropped_frames: v.capture_dropped.as_ref().map_or(0, |d| d.load(Ordering::Relaxed)),
            error: v.capture_error.clone(),
        },
        devices,
        last_error: v.last_error.clone(),
        capture_supported: cfg!(windows),
    }
}

// ───────────────────────── owner thread ─────────────────────────

struct CaptureActive {
    // Field order matters: the stream stops before the fan-out thread is joined.
    _stream: Box<dyn StreamHandle>,
    fan: FanOut,
    format: StreamFormat,
    dropped: Arc<AtomicU64>,
    timeline: Arc<Timeline>,
}

struct Active {
    _stream: Box<dyn StreamHandle>,
    target: Arc<AtomicUsize>,
    latency_us: Arc<AtomicU64>,
    stats: Arc<DeviceStats>,
    compensation_ms: f64,
}

struct Core {
    cfg: EngineConfig,
    be: Backends,
    view: Arc<Mutex<View>>,
    tx: Sender<Cmd>,
    opts: EngineOptions,
    enabled: bool,
    capture: Option<CaptureActive>,
    outputs: HashMap<String, Active>,
    devices: Vec<DeviceInfo>,
    retry_at: HashMap<String, Instant>,
    capture_retry_at: Option<Instant>,
    capture_error: Option<String>,
    last_error: Option<String>,
    next_tick: Instant,
}

impl Core {
    fn run(&mut self, rx: mpsc::Receiver<Cmd>, ready: Sender<()>) {
        self.refresh_devices();
        self.publish();
        let _ = ready.send(());
        loop {
            let msg = if self.enabled {
                let wait = self.next_tick.saturating_duration_since(Instant::now());
                match rx.recv_timeout(wait) {
                    Ok(m) => Some(m),
                    Err(RecvTimeoutError::Timeout) => None,
                    Err(RecvTimeoutError::Disconnected) => break,
                }
            } else {
                match rx.recv() {
                    Ok(m) => Some(m),
                    Err(_) => break,
                }
            };
            match msg {
                None => self.tick(),
                Some(Cmd::Shutdown) => break,
                Some(Cmd::SetEnabled(on, reply)) => {
                    let r = if on { self.enable() } else { self.disable(); Ok(()) };
                    if let Err(e) = &r {
                        tracing::error!("cannot enable synchronisation: {e}");
                        self.last_error = Some(e.to_string());
                    } else {
                        self.last_error = None;
                    }
                    self.publish(); // state must be visible before the caller is released
                    let _ = reply.send(r);
                }
                Some(Cmd::Configure(cfg, reply)) => {
                    let r = self.configure(cfg);
                    self.publish();
                    let _ = reply.send(r);
                }
                Some(Cmd::Refresh(reply)) => {
                    self.refresh_devices();
                    if self.enabled {
                        self.reconcile();
                    }
                    self.publish();
                    let _ = reply.send(());
                }
                Some(Cmd::StreamError { key, msg }) => self.stream_error(key, msg),
            }
            self.publish();
        }
        self.teardown_all();
        self.enabled = false;
        self.publish();
        tracing::info!("engine stopped");
    }

    fn errors_for(&self, key: Option<String>) -> ErrorSink {
        let tx = self.tx.clone();
        Arc::new(move |msg| {
            let _ = tx.send(Cmd::StreamError { key: key.clone(), msg });
        })
    }

    fn refresh_devices(&mut self) {
        match self.be.enumerator.output_devices() {
            Ok(d) => self.devices = d,
            Err(e) => {
                tracing::warn!("device enumeration failed: {e}");
                self.last_error = Some(format!("could not list audio devices: {e}"));
            }
        }
    }

    fn capture_name(&self) -> Option<String> {
        self.cfg
            .capture_device
            .clone()
            .or_else(|| self.devices.iter().find(|d| d.is_default).map(|d| d.name.clone()))
    }

    fn feedback_check(&self) -> Result<(), EngineError> {
        if let Some(c) = self.capture_name() {
            if self.cfg.selected.contains(&c) {
                return Err(EngineError::FeedbackLoop(c));
            }
        }
        Ok(())
    }

    fn enable(&mut self) -> Result<(), EngineError> {
        if self.enabled {
            return Ok(());
        }
        self.refresh_devices();
        self.feedback_check()?;
        self.start_capture()?;
        self.enabled = true;
        self.reconcile();
        self.next_tick = Instant::now() + self.opts.settle_delay;
        tracing::info!("synchronisation enabled");
        Ok(())
    }

    fn disable(&mut self) {
        if self.enabled {
            tracing::info!("synchronisation disabled");
        }
        self.teardown_all();
        self.enabled = false;
    }

    fn configure(&mut self, cfg: EngineConfig) -> Result<(), EngineError> {
        let old = std::mem::replace(&mut self.cfg, cfg);
        // Refuse a configuration that would create a feedback loop; keep the old one.
        if let Err(e) = self.feedback_check() {
            self.cfg = old;
            return Err(e);
        }
        if !self.enabled {
            return Ok(());
        }
        if self.cfg.capture_device != old.capture_device {
            self.teardown_all();
            if let Err(e) = self.start_capture() {
                self.enabled = false;
                self.last_error = Some(e.to_string());
                return Err(e);
            }
        }
        self.reconcile();
        self.recompute_targets();
        Ok(())
    }

    fn start_capture(&mut self) -> Result<(), EngineError> {
        let dev = self.cfg.capture_device.clone();
        let format = self.be.capture.probe(dev.as_deref())?;
        let timeline = Arc::new(Timeline::default());
        let (producer, consumer) = ring(format.sample_rate as usize * format.channels as usize);
        let fan = FanOut::spawn(consumer, format.channels as usize, timeline.clone())
            .map_err(|e| AudioError::Open(format!("could not start fan-out thread: {e}")))?;
        let dropped = Arc::new(AtomicU64::new(0));
        let sink = CaptureSink::new(producer, timeline.clone(), fan.waker(), dropped.clone());
        let stream = self.be.capture.open(dev.as_deref(), format, sink, self.errors_for(None))?;
        tracing::info!(rate = format.sample_rate, channels = format.channels, "capture started");
        self.capture = Some(CaptureActive { _stream: stream, fan, format, dropped, timeline });
        self.capture_error = None;
        self.capture_retry_at = None;
        Ok(())
    }

    fn teardown_all(&mut self) {
        self.outputs.clear(); // streams first…
        self.capture = None; // …then capture, then the fan-out joins
        self.retry_at.clear();
    }

    fn close_output(&mut self, key: &str) {
        self.outputs.remove(key);
        if let Some(c) = &self.capture {
            c.fan.remove_sink(key);
        }
    }

    fn open_output(&mut self, key: &str) {
        let Some(cap) = &self.capture else { return };
        let id = DeviceId(key.to_string());
        let result: Result<Active, EngineError> = (|| {
            let fmt = self.be.output.format(&id)?;
            let base = self.cfg.buffer_ms as usize * cap.format.sample_rate as usize / 1000;
            let stats = Arc::new(DeviceStats::default());
            let (mut pipe, handles) = pipeline::build(
                PipelineParams {
                    capture_rate: cap.format.sample_rate,
                    device_rate: fmt.sample_rate,
                    channels: fmt.channels as usize,
                    ring_frames: cap.format.sample_rate as usize,
                    target_frames: base,
                    max_callback_frames: 8192,
                },
                stats.clone(),
                cap.fan.idle_flag(),
                cap.timeline.clone(),
            )?;
            cap.fan.add_sink(Sink { key: key.to_string(), producer: handles.producer, channels: fmt.channels as usize, stats: stats.clone() });
            let latency_us = Arc::new(AtomicU64::new(0));
            let stream = self.be.output.open(
                &id,
                fmt,
                Box::new(move |buf| pipe.render(buf)),
                latency_us.clone(),
                self.errors_for(Some(key.to_string())),
            );
            match stream {
                Ok(stream) => Ok(Active { _stream: stream, target: handles.target, latency_us, stats, compensation_ms: 0.0 }),
                Err(e) => {
                    cap.fan.remove_sink(key);
                    Err(e.into())
                }
            }
        })();
        match result {
            Ok(a) => {
                tracing::info!(device = key, "output opened");
                self.outputs.insert(key.to_string(), a);
                self.retry_at.remove(key);
                self.view_failed(key, None);
            }
            Err(e) => {
                tracing::warn!(device = key, "could not open output: {e}");
                self.retry_at.insert(key.to_string(), Instant::now() + self.opts.retry_backoff);
                self.view_failed(key, Some(e.to_string()));
            }
        }
    }

    fn view_failed(&self, key: &str, err: Option<String>) {
        let mut v = self.view.lock().unwrap_or_else(|p| p.into_inner());
        match err {
            Some(e) => {
                v.failed.insert(key.to_string(), e);
            }
            None => {
                v.failed.remove(key);
            }
        }
    }

    /// Bring open streams in line with: selection, presence, backoff.
    fn reconcile(&mut self) {
        if self.capture.is_none() {
            return;
        }
        let present: BTreeSet<String> = self.devices.iter().map(|d| d.id.0.clone()).collect();
        let open: Vec<String> = self.outputs.keys().cloned().collect();
        for k in open {
            if !self.cfg.selected.contains(&k) || !present.contains(&k) {
                tracing::info!(device = %k, "closing output (deselected or disconnected)");
                self.close_output(&k);
            }
        }
        {
            let mut v = self.view.lock().unwrap_or_else(|p| p.into_inner());
            v.failed.retain(|k, _| self.cfg.selected.contains(k) && present.contains(k));
        }
        let now = Instant::now();
        let wanted: Vec<String> = self.cfg.selected.iter().filter(|k| present.contains(*k) && !self.outputs.contains_key(*k)).cloned().collect();
        for k in wanted {
            let blocked = self.retry_at.get(&k).map_or(false, |t| *t > now) || (!self.cfg.auto_reconnect && self.retry_at.contains_key(&k));
            if !blocked {
                self.open_output(&k);
            }
        }
        self.recompute_targets();
    }

    /// delay_i = max_latency − latency_i + manual_i, applied as the fill target.
    fn recompute_targets(&mut self) {
        let Some(cap) = &self.capture else { return };
        let rate = cap.format.sample_rate;
        let keys: Vec<String> = self.outputs.keys().cloned().collect();
        let inputs: Vec<(f64, f64, u32)> = keys
            .iter()
            .map(|k| {
                let a = &self.outputs[k];
                let lat = a.latency_us.load(Ordering::Relaxed) as f64 / 1000.0;
                (lat, self.cfg.offsets_ms.get(k).copied().unwrap_or(0.0), rate)
            })
            .collect();
        let comp = compensation_frames(&inputs);
        let base = self.cfg.buffer_ms as usize * rate as usize / 1000;
        for (k, c) in keys.iter().zip(comp) {
            let a = self.outputs.get_mut(k).expect("key came from outputs");
            let new = base + c;
            let old = a.target.load(Ordering::Relaxed);
            // 1 ms hysteresis keeps measurement jitter from moving the target.
            if new.abs_diff(old) >= rate as usize / 1000 {
                a.target.store(new, Ordering::Relaxed);
            }
            a.compensation_ms = c as f64 * 1000.0 / rate as f64;
        }
    }

    fn tick(&mut self) {
        self.refresh_devices();
        if self.capture.is_none() && self.capture_retry_at.map_or(true, |t| t <= Instant::now()) {
            if let Err(e) = self.start_capture() {
                tracing::warn!("capture restart failed: {e}");
                self.capture_error = Some(e.to_string());
                self.capture_retry_at = Some(Instant::now() + self.opts.retry_backoff);
            }
        }
        if let Err(e) = self.feedback_check() {
            tracing::error!("{e}");
            self.teardown_all();
            self.enabled = false;
            self.last_error = Some(e.to_string());
            return;
        }
        self.reconcile();
        self.next_tick = Instant::now() + self.opts.poll_interval;
    }

    fn stream_error(&mut self, key: Option<String>, msg: String) {
        match key {
            Some(k) => {
                // Ignore late errors from a stream we already closed.
                if !self.outputs.contains_key(&k) {
                    return;
                }
                tracing::warn!(device = %k, "output stream error: {msg}");
                self.close_output(&k);
                self.view_failed(&k, Some(msg));
                self.retry_at.insert(k, Instant::now() + self.opts.retry_backoff);
            }
            None => {
                if self.capture.is_none() {
                    return;
                }
                tracing::warn!("capture stream error: {msg}");
                self.teardown_all(); // outputs depend on the capture format
                self.capture_error = Some(msg);
                self.capture_retry_at = Some(Instant::now() + self.opts.retry_backoff);
            }
        }
        if self.enabled {
            self.next_tick = Instant::now() + self.opts.retry_backoff;
        }
    }

    fn publish(&self) {
        let mut v = self.view.lock().unwrap_or_else(|p| p.into_inner());
        v.enabled = self.enabled;
        v.capture_device = self.capture_name();
        v.capture_running = self.capture.is_some();
        v.capture_idle = self.capture.as_ref().map(|c| c.fan.idle_flag());
        v.capture_format = self.capture.as_ref().map(|c| c.format);
        v.capture_dropped = self.capture.as_ref().map(|c| c.dropped.clone());
        v.capture_error = self.capture_error.clone();
        v.devices = self.devices.clone();
        v.selected = self.cfg.selected.clone();
        v.offsets = self.cfg.offsets_ms.clone();
        v.last_error = self.last_error.clone();
        v.active = self
            .outputs
            .iter()
            .map(|(k, a)| (k.clone(), OutputView { stats: a.stats.clone(), latency_us: a.latency_us.clone(), compensation_ms: a.compensation_ms }))
            .collect();
    }
}
