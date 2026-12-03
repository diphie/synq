import type { DeviceKind, DeviceStatus, SyncLabel } from "../types";
import { Switch } from "./ui";

const KIND: Record<DeviceKind, string> = {
  speakers: "Speakers",
  headphones: "Headphones",
  bluetooth: "Bluetooth",
  usb: "USB",
  hdmi: "HDMI / display",
  virtual: "Virtual device",
  unknown: "Output device",
};

const SYNC: Record<SyncLabel, { text: string; cls: string }> = {
  off: { text: "Not syncing", cls: "text-mute" },
  priming: { text: "Buffering", cls: "text-warn" },
  idle: { text: "Waiting for audio", cls: "text-mute" },
  locked: { text: "In sync", cls: "text-ok" },
  correcting: { text: "Correcting", cls: "text-warn" },
  outOfSync: { text: "Out of sync", cls: "text-bad" },
};

function connection(d: DeviceStatus): { text: string; cls: string } {
  switch (d.state) {
    case "active": return { text: "Connected", cls: "text-ok" };
    case "available": return { text: "Connected", cls: "text-mute" };
    case "failed": return { text: "Reconnecting", cls: "text-warn" };
    case "missing": return { text: "Not connected", cls: "text-bad" };
  }
}

function Row({ d, busy, onToggle }: { d: DeviceStatus; busy: boolean; onToggle: (sel: boolean) => void }) {
  const conn = connection(d);
  const sync = SYNC[d.sync];
  const fmt = d.sampleRate && d.channels ? `${(d.sampleRate / 1000).toFixed(d.sampleRate % 1000 ? 1 : 0)} kHz · ${d.channels} ch` : null;
  return (
    <li className={`flex items-start gap-3 rounded-md border px-3 py-2.5 transition-colors duration-150 ${d.selected ? "border-accent/40 bg-accent/[0.06]" : "border-line bg-surface"}`}>
      <div className="pt-0.5">
        <Switch checked={d.selected} disabled={busy} onChange={onToggle} label={`Use ${d.name}`} />
      </div>
      <div className="min-w-0 flex-1">
        <div className="flex items-baseline justify-between gap-2">
          <span className="truncate text-ink" title={d.name}>{d.name}</span>
          {d.isDefault && <span className="shrink-0 text-[10.5px] uppercase tracking-wide text-mute">Default</span>}
        </div>
        <div className="mt-0.5 flex flex-wrap items-center gap-x-2 gap-y-0.5 text-[11.5px] text-mute">
          <span>{KIND[d.kind]}</span>
          {fmt && <><span aria-hidden>·</span><span>{fmt}</span></>}
          <span aria-hidden>·</span>
          <span className={conn.cls}>{conn.text}</span>
        </div>
        {d.selected && (
          <div className="mt-1 flex flex-wrap items-center gap-x-3 gap-y-0.5 text-[11.5px]">
            <span className={sync.cls}>{sync.text}</span>
            {d.state === "active" && d.sync !== "off" && d.sync !== "priming" && d.sync !== "idle" && (
              <span className="text-mute tabular-nums">{d.offsetMs >= 0 ? "+" : ""}{d.offsetMs.toFixed(1)} ms</span>
            )}
            {d.state === "active" && (
              <span className="text-mute tabular-nums" title="Delay added so this device lines up with the slowest one">
                delay {d.compensationMs.toFixed(0)} ms{d.latencyMs !== null ? ` · reported ${d.latencyMs.toFixed(0)} ms` : ""}
              </span>
            )}
            {(d.underruns > 0 || d.overruns > 0) && <span className="text-warn tabular-nums">{d.underruns} underruns · {d.overruns} overruns</span>}
          </div>
        )}
        {d.error && d.state !== "missing" && <div className="mt-1 break-words text-[11.5px] text-bad select-text">{d.error}</div>}
      </div>
    </li>
  );
}

export function DeviceList({ devices, busyId, onToggle }: { devices: DeviceStatus[]; busyId: string | null; onToggle: (id: string, sel: boolean) => void }) {
  if (devices.length === 0) {
    return <div className="rounded-md border border-dashed border-line px-3 py-6 text-center text-mute">No audio output devices found.</div>;
  }
  return (
    <ul className="space-y-2">
      {devices.map((d) => (
        <Row key={d.id} d={d} busy={busyId === d.id} onToggle={(s) => onToggle(d.id, s)} />
      ))}
    </ul>
  );
}
