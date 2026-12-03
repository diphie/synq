import { invoke } from "@tauri-apps/api/core";
import { listen, type UnlistenFn } from "@tauri-apps/api/event";
import type { About, EngineStatus, Settings } from "./types";

/** Backend errors arrive as plain strings. */
export const errorText = (e: unknown): string => (typeof e === "string" ? e : e instanceof Error ? e.message : String(e));

export const api = {
  getStatus: () => invoke<EngineStatus>("get_status"),
  setSync: (enabled: boolean) => invoke<void>("set_sync", { enabled }),
  setDeviceSelected: (id: string, selected: boolean) => invoke<void>("set_device_selected", { id, selected }),
  refreshDevices: () => invoke<void>("refresh_devices"),
  getSettings: () => invoke<Settings>("get_settings"),
  saveSettings: (settings: Settings) => invoke<void>("save_settings", { settings }),
  getAbout: () => invoke<About>("get_about"),
};

export const onStatus = (cb: (s: EngineStatus) => void): Promise<UnlistenFn> =>
  listen<EngineStatus>("status", (e) => cb(e.payload));

export const onNavigate = (cb: (view: string) => void): Promise<UnlistenFn> =>
  listen<string>("navigate", (e) => cb(e.payload));
