import { useEffect, useRef, useState, type CSSProperties } from "react";
import { elapsedShare, paceCopy, paceOfShares, paceRemainingPercent, paceShortLabel } from "./usageLimitsModel";

interface PaceBarProps {
  name: string;
  percent: number;
  usedPercent?: number;
  windowMinutes: number | bigint | null;
  resetsAt: string | null;
  now?: number;
}

/** Quota usage bar with an elapsed-time pace tick, neutral ink below 90%, amber at >= 90%, red at 100%, and explanatory tooltip. */
export function PaceBar({ name, percent, usedPercent, windowMinutes, resetsAt, now = Date.now() }: PaceBarProps) {
  const barRef = useRef<HTMLSpanElement | null>(null);
  const [barWidth, setBarWidth] = useState<number | null>(null);

  useEffect(() => {
    const el = barRef.current;
    if (!el || typeof ResizeObserver === "undefined") return;
    const observer = new ResizeObserver((entries) => {
      const width = entries[0]?.contentRect.width;
      if (typeof width === "number") setBarWidth(width);
    });
    observer.observe(el);
    return () => observer.disconnect();
  }, []);

  const displayPercent = Math.min(100, Math.max(0, Math.round(percent)));
  const limitTone = displayPercent >= 100 ? "danger" : displayPercent >= 90 ? "warn" : undefined;
  const exactUsed = Math.min(100, Math.max(0, usedPercent ?? percent));
  const elapsed = elapsedShare({ window_minutes: windowMinutes, resets_at: resetsAt }, now);
  const pace = elapsed === null ? null : paceOfShares(exactUsed, elapsed);
  const timeLeft = paceRemainingPercent({ window_minutes: windowMinutes, resets_at: resetsAt }, now);
  const tooNarrow = barWidth !== null && barWidth > 0 && barWidth < 6;
  const showTick = elapsed !== null && pace !== null && !tooNarrow;

  const elapsedPercent = elapsed === null ? 0 : Math.round(elapsed * 100);
  const leftPos = `clamp(3px, ${elapsedPercent}%, calc(100% - 3px))`;
  const leftGap = `calc(${leftPos} - 3px)`;
  const rightGap = `calc(${leftPos} + 3px)`;
  const gapStyle: CSSProperties | undefined = showTick
    ? {
        clipPath: `polygon(evenodd, 0% 0%, 100% 0%, 100% 100%, 0% 100%, 0% 0%, ${leftGap} 0%, ${rightGap} 0%, ${rightGap} 100%, ${leftGap} 100%, ${leftGap} 0%)`,
      }
    : undefined;

  const tooltip =
    elapsed !== null && pace !== null && timeLeft !== null
      ? `${displayPercent}% used · ${timeLeft}% of window left\nThe line is where even spending would be.\n${paceCopy(pace)}`
      : undefined;

  return (
    <div className="limit-used" title={tooltip}>
      <div className="limit-bar-stack">
        <span
          ref={barRef}
          className="limit-bar"
          data-limit-tone={limitTone}
          role="meter"
          aria-label={name}
          aria-valuemin={0}
          aria-valuemax={100}
          aria-valuenow={displayPercent}
          aria-valuetext={`${displayPercent}% used`}
        >
          <span className="limit-bar-track" style={gapStyle}>
            <i style={{ width: `${displayPercent}%` }} />
          </span>
          {showTick && pace ? (
            <span className="limit-pace-tick" data-pace={pace} style={{ left: leftPos }} aria-hidden />
          ) : null}
        </span>
        {showTick && pace ? (
          <span className="limit-pace-tag" data-pace={pace}>
            {paceShortLabel(pace)}
          </span>
        ) : null}
      </div>
      <span className="limit-pct">{displayPercent}% used</span>
    </div>
  );
}
