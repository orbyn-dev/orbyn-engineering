import { useState } from "react";
import { formatCount, shortClock, workerGroupLabel } from "./sessionFormat";
import type { WorkerRow } from "./sessionRows";

const GROUP_TONE: Record<string, string> = {
  attention: "wait",
  running: "info",
  waiting: "muted",
  settled: "good",
};

function rowDetail(row: WorkerRow): string {
  const parts = [row.activity];
  if (row.taskTitle) parts.push(row.taskTitle);
  if (row.elapsed) parts.push(row.elapsed);
  if (row.modeLabel) parts.push(row.modeLabel);
  return parts.join(" · ");
}

/** Worker rows: attention, then running, waiting and settled; hover or focus shows mode, elapsed and attributable usage. */
export function WorkerSection({
  rows,
  onOpenBot,
}: {
  rows: readonly WorkerRow[];
  onOpenBot: (botId: string) => void;
}) {
  const [focusedId, setFocusedId] = useState<string | null>(null);
  const focused = rows.find((row) => row.worker.bot_id === focusedId) ?? null;
  return (
    <>
      <div className="crew-sp-rows" role="list" aria-label="Workers">
        {rows.map((row) => {
          const id = row.worker.bot_id;
          return (
            <div key={id} role="listitem">
              <button
                type="button"
                className={"crew-sp-row" + (focusedId === id ? " focus" : "")}
                aria-label={row.name + " · " + rowDetail(row)}
                onClick={() => onOpenBot(id)}
                onMouseEnter={() => setFocusedId(id)}
                onMouseLeave={() => setFocusedId((current) => (current === id ? null : current))}
                onFocus={() => setFocusedId(id)}
                onBlur={() => setFocusedId((current) => (current === id ? null : current))}
              >
                <span className={"crew-sp-dot " + (GROUP_TONE[row.group] ?? "muted")} aria-hidden="true" />
                <span className="crew-sp-main">
                  <b>{row.name}</b>
                  <small>{rowDetail(row)}</small>
                </span>
                <span className="crew-sp-meta">
                  <span className={"crew-sp-pill " + (GROUP_TONE[row.group] ?? "muted")}>{workerGroupLabel(row.group)}</span>
                </span>
              </button>
            </div>
          );
        })}
      </div>
      {focused ? (
        <div className="crew-sp-detail-card" role="note" aria-label={"Details for " + focused.name}>
          <b>{focused.name}</b>
          <small>
            Permission mode: {focused.modeLabel ?? "Unknown"} · Elapsed: {focused.elapsed ?? "Unknown"} · Activity: {focused.activity}
          </small>
          <small>
            Attributable usage: {focused.tokens !== null ? formatCount(focused.tokens) + " tokens" : "Unknown"} · Context: {focused.contextPercent !== null ? focused.contextPercent + "%" : "Unknown"}
          </small>
          <small>
            {focused.lastActivityAt ? "Last activity " + (shortClock(focused.lastActivityAt) ?? "Unknown") : "Last activity Unknown"}
            {focused.taskTitle ? " · Task: " + focused.taskTitle : " · No shared task linked"}
          </small>
          <small>
            Session cumulative tokens are the worker session's total, never the cost of one attempt. Other workers' usage stays Unknown.
          </small>
        </div>
      ) : null}
    </>
  );
}
