// Mirrors synq-core's camelCase JSON (crates/synq-core/src/status.rs, settings.rs).

export type DeviceKind = "speakers" | "headphones" | "bluetooth" | "usb" | "hdmi" | "virtual" | "unknown";
export type DeviceState = "available" | "active" | "failed" | "missing";
export type SyncLabel = "off" | "priming" | "idle" | "locked" | "correcting" | "outOfSync";
export type EngineState = "stopped" | "running" | "degraded";

export interface DeviceStatus {
  id: string;
  name: string;
  kind: DeviceKind;
  isDefault: boolean;
  selected: boolean;
  state: DeviceState;
  sync: SyncLabel;
  latencyMs: number | null;
  manualOffsetMs: number;
  compensationMs: number;
  offsetMs: number;
  correctionPpm: number;
  underruns: number;
  overruns: number;
  sampleRate: number | null;
  channels: number | null;
  error: string | null;
}

export interface CaptureStatus {
  device: string | null;
  running: boolean;
  idle: boolean;
  sampleRate: number | null;
  channels: number | null;
  droppedFrames: number;
  error: string | null;
}

export interface EngineStatus {
  syncEnabled: boolean;
  state: EngineState;
  activeOutputs: number;
  capture: CaptureStatus;
  devices: DeviceStatus[];
  lastError: string | null;
  captureSupported: boolean;
}

export type LaunchBehaviour = "resumeLastState" | "alwaysEnableSync" | "neverEnableSync";

export interface Settings {
  version: number;
  general: {
    startWithWindows: boolean;
    startMinimised: boolean;
    closeToTray: boolean;
    launch: LaunchBehaviour;
  };
  audio: {
    captureDevice: string | null;
    bufferMs: number;
    selectedDevices: string[];
    deviceOffsetsMs: Record<string, number>;
    autoReconnect: boolean;
    lastSyncEnabled: boolean;
  };
}

export interface About {
  version: string;
  build: string;
  repository: string;
  logDir: string;
  settingsPath: string;
  warnings: string[];
}
