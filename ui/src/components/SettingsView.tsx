import { useEffect, useMemo, useState } from "react";
import { openUrl } from "@tauri-apps/plugin-opener";
import { api, errorText } from "../api";
import type { About, EngineStatus, LaunchBehaviour, Settings } from "../types";
import { Banner, Button, Row, Switch } from "./ui";

type Tab = "general" | "audio" | "about";
const TABS: { id: Tab; label: string }[] = [
  { id: "general", label: "General" },
  { id: "audio", label: "Audio" },
  { id: "about", label: "About" },
];

const field = "rounded-md border border-line bg-raised px-2 py-1 text-ink focus:border-accent focus:outline-none";

export function SettingsView({ status }: { status: EngineStatus | null }) {
  const [tab, setTab] = useState<Tab>("general");
  const [saved, setSaved] = useState<Settings | null>(null);
  const [draft, setDraft] = useState<Settings | null>(null);
  const [about, setAbout] = useState<About | null>(null);
  const [err, setErr] = useState<string | null>(null);
  const [saving, setSaving] = useState(false);

  useEffect(() => {
    api.getSettings().then((s) => { setSaved(s); setDraft(s); }).catch((e) => setErr(errorText(e)));
    api.getAbout().then(setAbout).catch((e) => setErr(errorText(e)));
  }, []);

  const dirty = useMemo(() => JSON.stringify(saved) !== JSON.stringify(draft), [saved, draft]);
  if (!draft) return <div className="p-4 text-mute">{err ?? "Loading settings…"}</div>;

  const g = (patch: Partial<Settings["general"]>) => setDraft({ ...draft, general: { ...draft.general, ...patch } });
  const a = (patch: Partial<Settings["audio"]>) => setDraft({ ...draft, audio: { ...draft.audio, ...patch } });

  const save = async () => {
    setSaving(true); setErr(null);
    try { await api.saveSettings(draft); setSaved(draft); } catch (e) { setErr(errorText(e)); } finally { setSaving(false); }
  };

  const outputs = status?.devices ?? [];
  const selected = outputs.filter((d) => draft.audio.selectedDevices.includes(d.id));

  return (
    <div className="flex h-full flex-col">
      <nav className="flex gap-1 border-b border-line px-3 pt-2" role="tablist">
        {TABS.map((t) => (
          <button
            key={t.id}
            role="tab"
            aria-selected={tab === t.id}
            onClick={() => setTab(t.id)}
            className={`-mb-px rounded-t px-3 py-1.5 transition-colors focus:outline-none focus-visible:ring-1 focus-visible:ring-accent ${tab === t.id ? "border-b-2 border-accent text-ink" : "text-mute hover:text-ink"}`}
          >
            {t.label}
          </button>
        ))}
      </nav>

      <div className="min-h-0 flex-1 overflow-y-auto px-4 py-2">
        {tab === "general" && (
          <>
            <Row title="Start with Windows" hint="Registers synq for the current user. No administrator rights needed.">
              <Switch label="Start with Windows" checked={draft.general.startWithWindows} onChange={(v) => g({ startWithWindows: v })} />
            </Row>
            <Row title="Start minimised" hint="Open in the tray instead of showing the window.">
              <Switch label="Start minimised" checked={draft.general.startMinimised} onChange={(v) => g({ startMinimised: v })} />
            </Row>
            <Row title="Close to system tray" hint="Closing the window keeps synq and your audio running. Exit from the tray menu.">
              <Switch label="Close to system tray" checked={draft.general.closeToTray} onChange={(v) => g({ closeToTray: v })} />
            </Row>
            <Row title="On launch">
              <select className={field} value={draft.general.launch} onChange={(e) => g({ launch: e.target.value as LaunchBehaviour })}>
                <option value="resumeLastState">Resume last state</option>
                <option value="alwaysEnableSync">Always turn sync on</option>
                <option value="neverEnableSync">Always start with sync off</option>
              </select>
            </Row>
          </>
        )}

        {tab === "audio" && (
          <>
            <Row title="Capture device" hint="synq records what this output plays (WASAPI loopback) and re-plays it on the selected devices. It must not also be a selected output. Best: a virtual cable set as the Windows default output.">
              <select className={`${field} max-w-[190px]`} value={draft.audio.captureDevice ?? ""} onChange={(e) => a({ captureDevice: e.target.value || null })}>
                <option value="">System default output</option>
                {outputs.filter((d) => !draft.audio.selectedDevices.includes(d.id)).map((d) => <option key={d.id} value={d.id}>{d.name}</option>)}
                {draft.audio.captureDevice && !outputs.some((d) => d.id === draft.audio.captureDevice) && <option value={draft.audio.captureDevice}>{draft.audio.captureDevice} (not connected)</option>}
              </select>
            </Row>
            <Row title="Buffer" hint="Base delay before playback. Larger is more robust against stutter; smaller adds less lag.">
              <div className="flex items-center gap-2">
                <input type="number" min={20} max={500} step={10} className={`${field} w-20 text-right tabular-nums`} value={draft.audio.bufferMs} onChange={(e) => a({ bufferMs: Number(e.target.value) })} />
                <span className="text-mute">ms</span>
              </div>
            </Row>
            <Row title="Sample rate" hint="Each device runs at the format set in Windows Sound settings; synq resamples to match. It is not configurable here.">
              <span className="text-mute tabular-nums">{status?.capture.sampleRate ? `capture ${status.capture.sampleRate} Hz` : "—"}</span>
            </Row>
            <Row title="Reconnect automatically" hint="Retry devices that disconnect or fail.">
              <Switch label="Reconnect automatically" checked={draft.audio.autoReconnect} onChange={(v) => a({ autoReconnect: v })} />
            </Row>

            <div className="pb-1 pt-4 text-[11.5px] font-medium uppercase tracking-wide text-mute">Latency compensation</div>
            <p className="pb-1 text-[11.5px] leading-snug text-mute">
              synq delays faster devices to match the slowest. It only sees buffer latency; Bluetooth codec delay is invisible to Windows, so add it here. Positive values delay that device further. Adjust by ear.
            </p>
            {selected.length === 0 && <div className="py-2 text-mute">Select output devices on the main screen first.</div>}
            {selected.map((d) => (
              <Row key={d.id} title={d.name}>
                <div className="flex items-center gap-2">
                  <input
                    type="number" min={-1000} max={1000} step={5}
                    className={`${field} w-20 text-right tabular-nums`}
                    value={draft.audio.deviceOffsetsMs[d.id] ?? 0}
                    onChange={(e) => a({ deviceOffsetsMs: { ...draft.audio.deviceOffsetsMs, [d.id]: Number(e.target.value) } })}
                  />
                  <span className="text-mute">ms</span>
                </div>
              </Row>
            ))}
          </>
        )}

        {tab === "about" && (
          <>
            <Row title="synq"><span className="tabular-nums text-mute">{about?.version ?? "…"}</span></Row>
            <Row title="Build"><span className="select-text text-right text-mute">{about?.build ?? "…"}</span></Row>
            <Row title="Settings file"><span className="select-text break-all text-right text-[11.5px] text-mute">{about?.settingsPath ?? "…"}</span></Row>
            <Row title="Logs"><span className="select-text break-all text-right text-[11.5px] text-mute">{about?.logDir ?? "…"}</span></Row>
            <Row title="Source code">
              <Button onClick={() => about && void openUrl(about.repository)}>GitHub</Button>
            </Row>
            <p className="pt-3 text-[11.5px] leading-snug text-mute">A multi-device audio synchronisation engine for seamless, simultaneous playback across multiple outputs.</p>
            {about?.warnings.map((w) => <div key={w} className="pt-3"><Banner tone="warn">{w}</Banner></div>)}
          </>
        )}
      </div>

      {tab !== "about" && (
        <footer className="flex items-center justify-between gap-3 border-t border-line px-4 py-2.5">
          <div className="min-w-0 flex-1">{err && <Banner tone="bad">{err}</Banner>}</div>
          <div className="flex shrink-0 gap-2">
            <Button disabled={!dirty || saving} onClick={() => { setDraft(saved); setErr(null); }}>Revert</Button>
            <Button primary disabled={!dirty || saving} onClick={() => void save()}>{saving ? "Saving…" : "Save"}</Button>
          </div>
        </footer>
      )}
    </div>
  );
}
