import type { ReactNode } from "react";

export function Switch({ checked, onChange, disabled, label }: { checked: boolean; onChange: (v: boolean) => void; disabled?: boolean; label: string }) {
  return (
    <button
      type="button"
      role="switch"
      aria-checked={checked}
      aria-label={label}
      disabled={disabled}
      onClick={() => onChange(!checked)}
      className={`relative h-[18px] w-[32px] shrink-0 rounded-full border transition-colors duration-150 focus:outline-none focus-visible:ring-1 focus-visible:ring-accent disabled:opacity-40 ${
        checked ? "border-accent bg-accent/90" : "border-line bg-raised"
      }`}
    >
      <span className={`absolute top-[2px] h-[12px] w-[12px] rounded-full bg-white transition-transform duration-150 ${checked ? "translate-x-[16px]" : "translate-x-[2px]"}`} />
    </button>
  );
}

export function Row({ title, hint, children }: { title: string; hint?: string; children: ReactNode }) {
  return (
    <div className="flex items-center justify-between gap-4 border-b border-line/70 py-2.5 last:border-b-0">
      <div className="min-w-0">
        <div className="text-ink">{title}</div>
        {hint && <div className="mt-0.5 text-[11.5px] leading-snug text-mute">{hint}</div>}
      </div>
      {children}
    </div>
  );
}

export function Banner({ tone, children }: { tone: "warn" | "bad"; children: ReactNode }) {
  const c = tone === "bad" ? "border-bad/40 bg-bad/10 text-bad" : "border-warn/40 bg-warn/10 text-warn";
  return <div className={`rounded-md border px-3 py-2 text-[12px] leading-snug select-text ${c}`}>{children}</div>;
}

export function Button({ children, onClick, disabled, primary }: { children: ReactNode; onClick?: () => void; disabled?: boolean; primary?: boolean }) {
  return (
    <button
      type="button"
      onClick={onClick}
      disabled={disabled}
      className={`rounded-md border px-3 py-1.5 transition-colors duration-150 focus:outline-none focus-visible:ring-1 focus-visible:ring-accent disabled:opacity-40 ${
        primary ? "border-accent bg-accent text-bg hover:bg-accent/90" : "border-line bg-raised text-ink hover:bg-line/60"
      }`}
    >
      {children}
    </button>
  );
}
