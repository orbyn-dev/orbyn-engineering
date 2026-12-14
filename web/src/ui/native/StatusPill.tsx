import { Check } from "lucide-react";
import type { JSX } from "react";

export type StatusPillTone = "working" | "done" | "waiting" | "failed" | "purple" | "preview" | "idle";

export interface StatusPillProps {
  tone: StatusPillTone;
  label: string;
  className?: string;
}

const DOT_TONES = new Set<StatusPillTone>(["working", "waiting", "failed", "purple"]);

export function StatusPill({ tone, label, className }: StatusPillProps): JSX.Element {
  const classes = className
    ? `native-status-pill native-status-pill-${tone} ${className}`
    : `native-status-pill native-status-pill-${tone}`;

  return (
    <span className={classes} data-tone={tone}>
      {tone === "done" ? (
        <Check size={11} className="native-status-pill-icon" aria-hidden="true" />
      ) : DOT_TONES.has(tone) ? (
        <span className="native-status-pill-dot" aria-hidden="true" />
      ) : null}
      <span className="native-status-pill-label">{label}</span>
    </span>
  );
}
