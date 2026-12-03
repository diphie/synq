import { useEffect, useState } from "react";
import { api, errorText, onNavigate, onStatus } from "./api";
import { Header } from "./components/Header";
import { MainView } from "./components/MainView";
import { SettingsView } from "./components/SettingsView";
import { Banner } from "./components/ui";
import type { EngineStatus } from "./types";

export default function App() {
  const [status, setStatus] = useState<EngineStatus | null>(null);
  const [view, setView] = useState<"main" | "settings">("main");
  const [error, setError] = useState<string | null>(null);

  useEffect(() => {
    let alive = true;
    const unlisten: Array<() => void> = [];
    api.getStatus().then((s) => alive && setStatus(s)).catch((e) => alive && setError(`Backend unavailable: ${errorText(e)}`));
    // The backend pushes status only while this window is visible, so a hidden window costs nothing.
    void onStatus((s) => alive && setStatus(s)).then((u) => (alive ? unlisten.push(u) : u()));
    void onNavigate((v) => alive && setView(v === "settings" ? "settings" : "main")).then((u) => (alive ? unlisten.push(u) : u()));
    return () => { alive = false; unlisten.forEach((u) => u()); };
  }, []);

  return (
    <div className="flex h-full flex-col">
      <Header status={status} inSettings={view === "settings"} onSettings={() => setView("settings")} onBack={() => setView("main")} />
      {error && <div className="px-4 pt-3"><Banner tone="bad">{error}</Banner></div>}
      <main className="min-h-0 flex-1">
        {view === "settings" ? (
          <SettingsView status={status} />
        ) : status ? (
          <MainView status={status} onError={setError} />
        ) : (
          !error && <div className="p-4 text-mute">Starting…</div>
        )}
      </main>
    </div>
  );
}
