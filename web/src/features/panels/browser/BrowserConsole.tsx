import { AlertTriangle, ChevronDown, CircleAlert, Copy, MessageSquare, SquareTerminal, Trash2 } from "lucide-react";
import { useRef, useState, type RefObject } from "react";
import { flushSync } from "react-dom";
import type { PreviewConsoleEntry, PreviewTab } from "../../../api/types";
import { chipId } from "../../../product/composer/composerContext";
import { useComposerChips } from "../../../product/state/composerChipStore";
import { useUi } from "../../../product/state/ui";
import { Button, IconButton } from "../../../ui/controls";
import "./BrowserConsole.css";

export type ConsoleFilter = "all" | "error" | "warn" | "info";

/** Entries visible after a local clear watermark, before or regardless of backend clear. */
export function visibleConsoleEntries(
  entries: readonly PreviewConsoleEntry[] | undefined,
  clearedThroughId: number,
): PreviewConsoleEntry[] {
  if (!entries || entries.length === 0) return [];
  return entries.filter((entry) => entry.id > clearedThroughId);
}

/** Formats epoch milliseconds as `HH:MM:SS` in local time. */
export function formatConsoleTime(tsMs: number): string {
  const date = new Date(tsMs);
  if (Number.isNaN(date.getTime())) return "--:--:--";
  const pad = (n: number) => String(n).padStart(2, "0");
  return `${pad(date.getHours())}:${pad(date.getMinutes())}:${pad(date.getSeconds())}`;
}

export function formatConsoleLine(entry: PreviewConsoleEntry): string {
  const source = entry.source ? ` (${entry.source})` : "";
  return `${formatConsoleTime(entry.ts_ms)} [${entry.level}] ${entry.text}${source}`;
}

function matchesFilter(entry: PreviewConsoleEntry, filter: ConsoleFilter): boolean {
  if (filter === "all") return true;
  if (filter === "info") return entry.level === "info" || entry.level === "log";
  return entry.level === filter;
}

function emptyLabel(filter: ConsoleFilter): string {
  switch (filter) {
    case "error":
      return "No console errors.";
    case "warn":
      return "No console warnings.";
    case "info":
      return "No info messages.";
    case "all":
      return "No console messages.";
  }
}

/** Toolbar toggle for the preview browser console, carrying the tab's error count badge. */
export function ConsoleToggle({
  open,
  errorCount,
  onToggle,
  buttonRef,
}: {
  open: boolean;
  errorCount: number;
  onToggle(): void;
  buttonRef?: RefObject<HTMLButtonElement | null>;
}) {
  const label = errorCount > 0
    ? `Browser console (${errorCount} ${errorCount === 1 ? "error" : "errors"})`
    : "Browser console";
  return (
    <button
      ref={buttonRef}
      type="button"
      className="browser-console-toggle"
      aria-label={label}
      aria-pressed={open}
      title={label}
      onClick={onToggle}
    >
      <SquareTerminal size={14} aria-hidden />
      {errorCount > 0 ? <span className="browser-console-badge" aria-hidden>{errorCount}</span> : null}
    </button>
  );
}

/** Read-only console drawer under the preview page (x-browser-console). */
export function BrowserConsole({
  threadId,
  tab,
  entries,
  onClear,
  onClose,
}: {
  threadId: string;
  tab: PreviewTab;
  entries: readonly PreviewConsoleEntry[];
  onClear(): void;
  onClose(): void;
}) {
  const [filter, setFilter] = useState<ConsoleFilter>("all");
  const pushToast = useUi((state) => state.pushToast);
  const sectionRef = useRef<HTMLElement>(null);
  const logRef = useRef<HTMLDivElement>(null);

  const handleClear = () => {
    const active = document.activeElement;
    const shouldRestore = !active || active === document.body || Boolean(sectionRef.current?.contains(active));
    flushSync(() => onClear());
    if (shouldRestore) logRef.current?.focus();
  };

  const errorCount = entries.filter((entry) => entry.level === "error").length;
  const warnCount = entries.filter((entry) => entry.level === "warn").length;
  const infoCount = entries.filter((entry) => entry.level === "info" || entry.level === "log").length;
  const filtered = entries.filter((entry) => matchesFilter(entry, filter));
  const latestError = [...entries].reverse().find((entry) => entry.level === "error") ?? null;

  const filters: { id: ConsoleFilter; label: string; count: number }[] = [
    { id: "all", label: "All", count: entries.length },
    { id: "error", label: "Errors", count: errorCount },
    { id: "warn", label: "Warnings", count: warnCount },
    { id: "info", label: "Info", count: infoCount },
  ];

  const copyVisible = async () => {
    const text = filtered.map(formatConsoleLine).join("\n");
    if (!text) return;
    const clipboard = typeof navigator === "undefined" ? undefined : navigator.clipboard;
    if (!clipboard?.writeText) {
      pushToast("Couldn't copy console.");
      return;
    }
    try {
      await clipboard.writeText(text);
      pushToast("Console copied");
    } catch {
      pushToast("Couldn't copy console.");
    }
  };

  const sendErrorToAgent = () => {
    if (!latestError) return;
    const source = latestError.source ? ` (${latestError.source})` : "";
    const output = `[${tab.url}] ${formatConsoleTime(latestError.ts_ms)} ${latestError.text}${source}`;
    useComposerChips.getState().add(threadId, {
      id: chipId(),
      kind: "terminal",
      title: "Browser console",
      output,
      lineStart: null,
      lineEnd: null,
    });
    pushToast("Console error added to your message");
  };

  return (
    <section ref={sectionRef} className="browser-console" aria-label="Browser console">
      <div className="browser-console-head">
        <div className="browser-console-filters" role="group" aria-label="Filter console messages">
          {filters.map((item) => (
            <button
              key={item.id}
              type="button"
              aria-pressed={filter === item.id}
              onClick={() => setFilter(item.id)}
            >
              {item.label} {item.count}
            </button>
          ))}
        </div>
        <div className="browser-console-actions">
          <IconButton label="Clear console" disabled={entries.length === 0} onClick={handleClear}>
            <Trash2 size={14} aria-hidden />
          </IconButton>
          <IconButton label="Close console" onClick={onClose}>
            <ChevronDown size={14} aria-hidden />
          </IconButton>
        </div>
      </div>
      <div ref={logRef} className="browser-console-log" role="log" aria-label="Console output" aria-live="polite" tabIndex={0}>
        {filtered.length === 0 ? (
          <p className="browser-console-empty">{emptyLabel(filter)}</p>
        ) : (
          <ul className="browser-console-list">
            {filtered.map((entry) => (
              <li key={entry.id} className="browser-console-row" data-level={entry.level}>
                <span className="browser-console-time">{formatConsoleTime(entry.ts_ms)}</span>
                {entry.level === "error" ? (
                  <CircleAlert size={12} className="browser-console-icon" aria-label="Error" />
                ) : entry.level === "warn" ? (
                  <AlertTriangle size={12} className="browser-console-icon" aria-label="Warning" />
                ) : null}
                <span className="browser-console-text">{entry.text}</span>
                {entry.source ? <span className="browser-console-source" title={entry.source}>{entry.source}</span> : null}
              </li>
            ))}
          </ul>
        )}
      </div>
      <div className="browser-console-foot">
        <Button small tone="quiet" icon={<Copy size={12} aria-hidden />} disabled={filtered.length === 0} onClick={() => void copyVisible()}>
          Copy
        </Button>
        <Button small tone="quiet" icon={<MessageSquare size={12} aria-hidden />} disabled={!latestError} onClick={sendErrorToAgent}>
          Send error to the agent
        </Button>
      </div>
    </section>
  );
}
