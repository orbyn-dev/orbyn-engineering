import { ChevronRight } from "lucide-react";
import type { ModelUsage } from "../../api/types";
import type { ReactNode } from "react";
import { cacheHit, costPerMillion, engineShares, formatPercent, formatUsd } from "./usageModel";

export function Segment<T extends string | number>({
  label,
  value,
  options,
  onChange,
}: {
  label: string;
  value: T;
  options: readonly { value: NoInfer<T>; label: string }[];
  onChange(value: NoInfer<T>): void;
}) {
  return (
    <div className="segment" role="radiogroup" aria-label={label}>
      {options.map((option) => (
        <button
          key={String(option.value)}
          type="button"
          role="radio"
          aria-checked={option.value === value}
          onClick={() => onChange(option.value)}
        >
          {option.label}
        </button>
      ))}
    </div>
  );
}

export function Stat({ label, value, note }: { label: string; value: string; note?: string }) {
  return (
    <div className="usage-stat">
      <span>{label}</span>
      <strong>{value}</strong>
      {note ? <small>{note}</small> : null}
    </div>
  );
}

export type ReadingTone = "measured" | "estimated" | "reported" | "unknown" | "unavailable";

export function ReadingTag({ tone, children }: { tone: ReadingTone; children: ReactNode }) {
  return <span className={`usage-tag usage-tag-${tone}`}>{children}</span>;
}

export function ReadingCard({ label, value, note, action }: { label: string; value: string; note: string; action?: ReactNode }) {
  return (
    <div className="usage-reading-card">
      <small>{label}</small>
      <b>{value}</b>
      <span>{note}</span>
      {action}
    </div>
  );
}

export function UsageDisclosure({
  summary,
  meta,
  defaultOpen,
  children,
}: {
  summary: string;
  meta?: string;
  defaultOpen?: boolean;
  children: ReactNode;
}) {
  return (
    <details className="usage-disclosure" open={defaultOpen}>
      <summary>
        <ChevronRight size={14} strokeWidth={1.75} className="usage-disclosure-chevron" aria-hidden />
        <span>{summary}</span>
        {meta ? <small>{meta}</small> : null}
      </summary>
      <div className="usage-disclosure-body">{children}</div>
    </details>
  );
}

/** A model's daily tokens across the period, scaled to its own busiest day. */
export function Sparkline({ values, label }: { values: readonly number[]; label: string }) {
  const width = 72;
  const height = 18;
  const max = Math.max(1, ...values);
  const step = values.length > 1 ? width / (values.length - 1) : 0;
  const points = values.map((value, at) => `${(at * step).toFixed(1)},${(height - 1 - (value / max) * (height - 2)).toFixed(1)}`);
  return (
    <svg className="usage-spark" width={width} height={height} role="img" aria-label={label}>
      <polyline points={points.join(" ")} fill="none" stroke="currentColor" strokeWidth={1.25} />
    </svg>
  );
}

export const perMillion = (model: ModelUsage) => {
  const rate = costPerMillion(model);
  return rate === null ? "—" : `${formatUsd(rate)}/M`;
};

export const hitText = (model: ModelUsage) => {
  const hit = cacheHit(model);
  return hit === null ? "—" : formatPercent(hit);
};

/** Each provider's part of the period, in one bar. */
export function ShareBar({
  engines,
  metric,
  colorOf,
  nameOf,
}: {
  engines: Parameters<typeof engineShares>[0];
  metric: "cost" | "tokens";
  colorOf(engine: string): string;
  nameOf(engine: string): string;
}) {
  const shares = engineShares(engines, metric);
  if (shares.length === 0) return null;
  const label = metric === "cost" ? "Share of priced cost" : "Share of tokens";
  return (
    <div className="usage-sharebar" role="group" aria-label={label}>
      {shares.map((entry) => (
        <span
          key={entry.engine}
          title={`${nameOf(entry.engine)} ${formatPercent(entry.share)}`}
          aria-label={`${nameOf(entry.engine)} ${formatPercent(entry.share)}`}
          style={{ width: `${entry.share * 100}%`, background: colorOf(entry.engine) }}
        />
      ))}
    </div>
  );
}
