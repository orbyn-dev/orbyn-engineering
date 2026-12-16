import { useId, type JSX, type ReactNode } from "react";

export type UsageMeterTone = "normal" | "warn" | "danger";

export interface UsageMeterProps {
  /** Percentage value in 0–100; out-of-range values are clamped. */
  value: number;
  label?: ReactNode;
  valueLabel?: ReactNode;
  sublabel?: ReactNode;
  ariaLabel?: string;
  className?: string;
}

function clampPercent(value: number): number {
  if (!Number.isFinite(value)) return 0;
  return Math.min(100, Math.max(0, value));
}

function toneForPercent(percent: number): UsageMeterTone {
  if (percent >= 95) return "danger";
  if (percent >= 80) return "warn";
  return "normal";
}

export function UsageMeter({
  value,
  label,
  valueLabel,
  sublabel,
  ariaLabel,
  className,
}: UsageMeterProps): JSX.Element {
  const clamped = clampPercent(value);
  const tone = toneForPercent(clamped);
  const labelId = useId();
  const hasHeader = label !== undefined || valueLabel !== undefined;

  return (
    <div
      className={className ? `native-usage-meter ${className}` : "native-usage-meter"}
      data-tone={tone}
    >
      {hasHeader && (
        <div className="native-usage-meter-head">
          {label !== undefined && (
            <span id={labelId} className="native-usage-meter-label">
              {label}
            </span>
          )}
          {valueLabel !== undefined && (
            <span className="native-usage-meter-value">{valueLabel}</span>
          )}
        </div>
      )}
      <div
        role="progressbar"
        aria-valuenow={clamped}
        aria-valuemin={0}
        aria-valuemax={100}
        aria-labelledby={label !== undefined && !ariaLabel ? labelId : undefined}
        aria-label={ariaLabel ?? (label === undefined ? "Usage" : undefined)}
        className="native-usage-meter-track"
        data-tone={tone}
      >
        <div
          className={`native-usage-meter-fill native-usage-meter-fill-${tone}`}
          style={{ width: `${clamped}%` }}
          data-tone={tone}
        />
      </div>
      {sublabel !== undefined && (
        <div className="native-usage-meter-sublabel">{sublabel}</div>
      )}
    </div>
  );
}
