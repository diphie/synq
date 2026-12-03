import { useState } from "react";
import { api, errorText } from "../api";
import type { EngineStatus } from "../types";
import { DeviceList } from "./DeviceList";
import { Banner, Button, Switch } from "./ui";

export function MainView({ status, onError }: { status: EngineStatus; onError: (e: string | null) => void }) {
  const [busy, setBusy] = useState<string | null>(null);
  const [toggling, setToggling] = useState(false);
  const [refreshing, setRefreshing] = useState(false);

  const run = async (fn: () => Promise<void>) => {
    onError(null);
    try { await fn(); } catch (e) { onError(errorText(e)); }
  };

  const selected = status.devices.filter((d) => d.selected).length;
  const cap = status.capture;
  const summary = !status.syncEnabled
    ? "Select the devices to play through, then turn synchronisation on."
    : status.state === "running"
      ? cap.idle ? "Waiting for audio to play." : "Playing the same audio on every selected device."
      : "Synchronisation is on but not fully running.";

  return (
    <div className="flex h-full flex-col gap-3 overflow-y-auto p-4">
      <section className="rounded-lg border border-line bg-surface p-3.5">
        <div className="flex items-center justify-between gap-3">
          <div>
            <div className="text-[14px] font-medium">Audio synchronisation</div>
            <div className="mt-0.5 text-[11.5px] leading-snug text-mute">{summary}</div>
          </div>
          <Switch
            label="Audio synchronisation"
            checked={status.syncEnabled}
            disabled={toggling}
            onChange={(v) => { setToggling(true); void run(() => api.setSync(v)).finally(() => setToggling(false)); }}
          />
        </div>
        <dl className="mt-3 grid grid-cols-3 gap-2 border-t border-line pt-3 text-[11.5px]">
          <div><dt className="text-mute">Engine</dt><dd className="mt-0.5 capitalize">{status.state}</dd></div>
          <div><dt className="text-mute">Active outputs</dt><dd className="mt-0.5 tabular-nums">{status.activeOutputs} of {selected}</dd></div>
          <div className="min-w-0"><dt className="text-mute">Capturing</dt><dd className="mt-0.5 truncate" title={cap.device ?? ""}>{cap.running ? (cap.device ?? "Default output") : "—"}</dd></div>
        </dl>
      </section>

      {!status.captureSupported && <Banner tone="warn">System audio capture is only implemented on Windows. Devices are listed, but synchronisation cannot start on this system.</Banner>}
      {status.lastError && <Banner tone="bad">{status.lastError}</Banner>}
      {cap.error && <Banner tone="bad">Capture: {cap.error}</Banner>}
      {cap.droppedFrames > 0 && <Banner tone="warn">{cap.droppedFrames.toLocaleString()} captured frames were dropped (the engine fell behind).</Banner>}

      <section className="min-h-0">
        <div className="mb-2 flex items-center justify-between">
          <h2 className="text-[11.5px] font-medium uppercase tracking-wide text-mute">Output devices</h2>
          <Button
            disabled={refreshing}
            onClick={() => { setRefreshing(true); void run(() => api.refreshDevices()).finally(() => setRefreshing(false)); }}
          >
            {refreshing ? "Refreshing…" : "Refresh"}
          </Button>
        </div>
        <DeviceList
          devices={status.devices}
          busyId={busy}
          onToggle={(id, sel) => { setBusy(id); void run(() => api.setDeviceSelected(id, sel)).finally(() => setBusy(null)); }}
        />
      </section>
    </div>
  );
}
