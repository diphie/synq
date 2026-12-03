//! Serialisable status model shared with the UI (camelCase JSON).

use serde::Serialize;
use synq_devices::DeviceKind;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum EngineState {
    /// Synchronisation is off.
    Stopped,
    /// On, capture running, at least one output active.
    Running,
    /// On, but capture is down or no selected output is active.
    Degraded,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum DeviceState {
    /// Present, not currently receiving audio.
    Available,
    Active,
    /// Selected and present but its stream could not be opened or failed; retrying.
    Failed,
    /// Selected earlier but not currently connected.
    Missing,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum SyncLabel {
    Off,
    /// Filling its buffer (start-up or after an underrun).
    Priming,
    /// Nothing is being captured (e.g. silence on a loopback), nothing to sync.
    Idle,
    Locked,
    Correcting,
    OutOfSync,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DeviceStatus {
    pub id: String,
    pub name: String,
    pub kind: DeviceKind,
    pub is_default: bool,
    pub selected: bool,
    pub state: DeviceState,
    pub sync: SyncLabel,
    /// Latency CPAL can see (buffer only). `None` until a stream reports one.
    pub latency_ms: Option<f64>,
    pub manual_offset_ms: f64,
    /// Extra delay currently applied to line this device up with the slowest one.
    pub compensation_ms: f64,
    pub offset_ms: f64,
    pub correction_ppm: f64,
    pub underruns: u64,
    pub overruns: u64,
    pub sample_rate: Option<u32>,
    pub channels: Option<u16>,
    pub error: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CaptureStatus {
    pub device: Option<String>,
    pub running: bool,
    pub idle: bool,
    pub sample_rate: Option<u32>,
    pub channels: Option<u16>,
    pub dropped_frames: u64,
    pub error: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct EngineStatus {
    pub sync_enabled: bool,
    pub state: EngineState,
    pub active_outputs: usize,
    pub capture: CaptureStatus,
    pub devices: Vec<DeviceStatus>,
    pub last_error: Option<String>,
    /// False where system capture has no implementation (everything but Windows).
    pub capture_supported: bool,
}
