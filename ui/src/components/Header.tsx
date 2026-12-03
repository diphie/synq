import type { EngineStatus } from "../types";

function Logo() {
  return (
    <svg width="20" height="20" viewBox="0 0 24 24" fill="none" aria-hidden="true">
      <circle cx="12" cy="12" r="2.4" fill="#6ea8fe" />
      <circle cx="12" cy="12" r="6.2" stroke="#6ea8fe" strokeOpacity="0.7" strokeWidth="1.6" />
      <circle cx="12" cy="12" r="10" stroke="#6ea8fe" strokeOpacity="0.35" strokeWidth="1.6" />
    </svg>
  );
}

const label = (s: EngineStatus | null): { text: string; dot: string } => {
  if (!s) return { text: "Starting…", dot: "bg-mute" };
  if (!s.syncEnabled) return { text: "Sync off", dot: "bg-mute" };
  if (s.state === "running") return { text: "Synchronising", dot: "bg-ok" };
  return { text: "Needs attention", dot: "bg-warn" };
};

export function Header({ status, inSettings, onSettings, onBack }: { status: EngineStatus | null; inSettings: boolean; onSettings: () => void; onBack: () => void }) {
  const l = label(status);
  return (
    <header className="flex items-center justify-between border-b border-line px-4 py-3">
      <div className="flex items-center gap-2">
        {inSettings ? (
          <button onClick={onBack} aria-label="Back" className="-ml-1 rounded p-1 text-mute hover:bg-raised hover:text-ink focus:outline-none focus-visible:ring-1 focus-visible:ring-accent">
            <svg width="16" height="16" viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="2" strokeLinecap="round" strokeLinejoin="round"><path d="M15 18l-6-6 6-6" /></svg>
          </button>
        ) : (
          <Logo />
        )}
        <span className="text-[15px] font-semibold tracking-tight">{inSettings ? "Settings" : "synq"}</span>
      </div>
      <div className="flex items-center gap-3">
        <div className="flex items-center gap-1.5 text-[12px] text-mute">
          <span className={`h-1.5 w-1.5 rounded-full transition-colors ${l.dot}`} />
          {l.text}
        </div>
        {!inSettings && (
          <button onClick={onSettings} aria-label="Settings" className="rounded p-1 text-mute hover:bg-raised hover:text-ink focus:outline-none focus-visible:ring-1 focus-visible:ring-accent">
            <svg width="16" height="16" viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="1.8" strokeLinecap="round" strokeLinejoin="round"><circle cx="12" cy="12" r="3" /><path d="M19.4 15a1.7 1.7 0 0 0 .3 1.8l.1.1a2 2 0 1 1-2.8 2.8l-.1-.1a1.7 1.7 0 0 0-1.8-.3 1.7 1.7 0 0 0-1 1.5V21a2 2 0 1 1-4 0v-.1a1.7 1.7 0 0 0-1.1-1.5 1.7 1.7 0 0 0-1.8.3l-.1.1a2 2 0 1 1-2.8-2.8l.1-.1a1.7 1.7 0 0 0 .3-1.8 1.7 1.7 0 0 0-1.5-1H3a2 2 0 1 1 0-4h.1a1.7 1.7 0 0 0 1.5-1.1 1.7 1.7 0 0 0-.3-1.8l-.1-.1a2 2 0 1 1 2.8-2.8l.1.1a1.7 1.7 0 0 0 1.8.3H9a1.7 1.7 0 0 0 1-1.5V3a2 2 0 1 1 4 0v.1a1.7 1.7 0 0 0 1 1.5 1.7 1.7 0 0 0 1.8-.3l.1-.1a2 2 0 1 1 2.8 2.8l-.1.1a1.7 1.7 0 0 0-.3 1.8V9a1.7 1.7 0 0 0 1.5 1H21a2 2 0 1 1 0 4h-.1a1.7 1.7 0 0 0-1.5 1z" /></svg>
          </button>
        )}
      </div>
    </header>
  );
}
