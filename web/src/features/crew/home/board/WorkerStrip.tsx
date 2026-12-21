import { useMemo, useState } from "react";
import { BotFace } from "../../bot-faces";
import type { WorkerStripCard, WorkerSurfaceMode } from "./liveBoardModel";

export interface WorkerStripProps {
  workers: readonly WorkerStripCard[];
  selectedBotId?: string | null;
  stale?: boolean;
  remote?: boolean;
  pausingBotId?: string | null;
  onSelectWorker?: (worker: WorkerStripCard) => void;
  onPauseWorker?: (botId: string) => void | Promise<void>;
}

const MODE_LABELS: Readonly<Record<WorkerSurfaceMode, string>> = {
  code: "Code",
  browser: "Browser",
  guest_desktop: "Desktop",
};

function faceStateForWorker(worker: WorkerStripCard): "working" | "waiting" | "idle" {
  if (worker.stale || worker.paused) return "idle";
  if (worker.state === "executing") return "working";
  if (worker.state === "waiting" || worker.state === "failed") return "waiting";
  return "idle";
}

function leaseLabel(worker: WorkerStripCard): string | null {
  if (worker.generation === null) return null;
  const prefix =
    worker.mode === "browser"
      ? "browser"
      : worker.mode === "guest_desktop"
        ? "desktop"
        : "code";
  return `${prefix} · gen ${worker.generation}`;
}

export function WorkerStrip({
  workers,
  selectedBotId,
  stale = false,
  remote = false,
  pausingBotId = null,
  onSelectWorker,
  onPauseWorker,
}: WorkerStripProps) {
  const [compareOpen, setCompareOpen] = useState(false);
  const [pinnedIds, setPinnedIds] = useState<string[]>([]);

  const effectivePinned = useMemo(() => {
    const valid = pinnedIds.filter((id) => workers.some((w) => w.botId === id)).slice(0, 2);
    if (valid.length > 0) return valid;
    return workers.slice(0, 2).map((w) => w.botId);
  }, [pinnedIds, workers]);

  const comparedWorkers = useMemo(
    () =>
      effectivePinned
        .map((id) => workers.find((w) => w.botId === id))
        .filter((w): w is WorkerStripCard => Boolean(w)),
    [effectivePinned, workers],
  );

  const togglePin = (botId: string) => {
    setPinnedIds((prev) => {
      if (prev.includes(botId)) return prev.filter((id) => id !== botId);
      if (prev.length >= 2) return [prev[1]!, botId];
      return [...prev, botId];
    });
  };

  const activeCount = workers.filter((w) => w.state === "executing" && !w.stale && !w.paused).length;
  const summaryLabel =
    workers.length === 0
      ? "Workers · none active"
      : stale
        ? `Workers (${workers.length}) · stale`
        : activeCount > 0
          ? `Workers (${workers.length}) · ${activeCount} executing`
          : `Workers (${workers.length})`;

  return (
    <details className="lcb-worker-strip" open data-worker-strip="true">
      <summary className="lcb-worker-strip-summary">
        <span>{summaryLabel}</span>
        <span className="lcb-row">
          <button
            type="button"
            className="lcb-btn"
            data-pin-compare="true"
            aria-pressed={compareOpen}
            disabled={workers.length < 2}
            onClick={(event) => {
              event.preventDefault();
              event.stopPropagation();
              setCompareOpen((open) => !open);
            }}
          >
            Pin 2 for comparison
          </button>
        </span>
      </summary>

      {workers.length === 0 ? (
        <p className="lcb-muted lcb-strip-empty" role="status">
          No delegated workers recorded for this goal yet.
        </p>
      ) : (
        <div className="lcb-worker-grid" role="list" aria-label="Active workers">
          {workers.map((worker) => {
            const isSelected = selectedBotId === worker.botId;
            const lease = leaseLabel(worker);
            const isPinned = effectivePinned.includes(worker.botId);
            const animateFace = !stale && !worker.stale && !worker.paused && worker.state === "executing";
            const surfaceAttr = worker.mode === "browser" ? "isolated-browser" : "code";

            return (
              <section
                key={worker.botId}
                role="listitem"
                className={isSelected ? "lcb-worker-card selected" : "lcb-worker-card"}
                data-worker-card={worker.botId}
                data-worker-mode={worker.mode}
                data-worker-surface={surfaceAttr}
                data-evidence-state={worker.state}
              >
                <div className="lcb-head">
                  <button
                    type="button"
                    className="lcb-worker-select"
                    aria-pressed={isSelected}
                    onClick={() => onSelectWorker?.(worker)}
                  >
                    <BotFace
                      role={worker.role}
                      state={faceStateForWorker(worker)}
                      size={24}
                      animated={animateFace}
                      label={worker.botName}
                    />
                    <span className="lcb-worker-name">{worker.botName}</span>
                    <span className="lcb-pill mode" data-mode-badge={worker.mode}>
                      {MODE_LABELS[worker.mode]}
                    </span>
                  </button>
                  <div className="lcb-row">
                    {lease && (
                      <span className="lcb-pill lease" data-workspace-lease={lease}>
                        {lease}
                      </span>
                    )}
                    <span className="lcb-pill" data-evidence-state={worker.state}>
                      {worker.paused ? "Paused" : worker.evidenceLabel}
                    </span>
                  </div>
                </div>

                {worker.mode === "code" ? (
                  <div className="lcb-code-split" data-code-summary="true">
                    {worker.diffSummary || worker.terminalSnippet ? (
                      <>
                        <div className="lcb-snippet" aria-label="Code worker diff summary">
                          {worker.diffSummary ?? "No recorded diff summary."}
                        </div>
                        <pre className="lcb-snippet" aria-label="Code worker terminal summary">
                          {worker.terminalSnippet ?? "No terminal output recorded."}
                        </pre>
                      </>
                    ) : (
                      <p className="lcb-muted">No diff or terminal output recorded yet.</p>
                    )}
                  </div>
                ) : (
                  <div
                    className="lcb-browser-slot"
                    data-preview-slot="browser"
                    data-preview-tab-id={worker.previewTabId ?? undefined}
                  >
                    <div className="lcb-browser-chrome">
                      <span>Isolated {MODE_LABELS[worker.mode]}</span>
                      <span className="lcb-mono">
                        {worker.previewTabId ? `tab ${worker.previewTabId}` : "Preview slot ready"}
                      </span>
                    </div>
                    <p className="lcb-muted">
                      {worker.previewTabId
                        ? "Live preview stream bound to isolated workspace lease."
                        : "Waiting for isolated preview tab binding."}
                    </p>
                  </div>
                )}

                {compareOpen && workers.length >= 2 && (
                  <div className="lcb-worker-foot">
                    <button
                      type="button"
                      className="lcb-btn-subtle"
                      aria-pressed={isPinned}
                      onClick={() => togglePin(worker.botId)}
                    >
                      {isPinned ? "Pinned for comparison" : "Pin to compare"}
                    </button>
                  </div>
                )}
              </section>
            );
          })}
        </div>
      )}

      {compareOpen && comparedWorkers.length === 2 && (
        <section
          className="lcb-compare-panel"
          aria-label="Worker comparison"
          data-worker-comparison="true"
        >
          <div className="lcb-head">
            <strong>Side-by-side worker comparison</strong>
            <button
              type="button"
              className="lcb-btn-subtle"
              onClick={() => setCompareOpen(false)}
            >
              Close comparison
            </button>
          </div>
          <div className="lcb-compare-grid">
            {comparedWorkers.map((worker) => {
              const lease = leaseLabel(worker);
              const canPause = !remote && !stale && !worker.stale && !worker.paused && Boolean(onPauseWorker);
              return (
                <div
                  key={worker.botId}
                  className="lcb-compare-col"
                  data-compared-worker={worker.botId}
                >
                  <div className="lcb-head">
                    <strong>{worker.botName}</strong>
                    <span className="lcb-pill" data-evidence-state={worker.state}>
                      {worker.paused ? "Paused" : worker.evidenceLabel}
                    </span>
                  </div>
                  <dl className="lcb-compare-dl">
                    <dt>Workspace lease</dt>
                    <dd className="lcb-mono">
                      {lease ?? "None"}
                      {worker.workspaceId ? ` (${worker.workspaceId})` : ""}
                      {worker.checkout ? ` · ${worker.checkout}` : ""}
                    </dd>
                    <dt>Write scope</dt>
                    <dd className="lcb-mono">
                      {worker.ownedPaths.length > 0 ? worker.ownedPaths.join(", ") : "Not recorded"}
                    </dd>
                    <dt>Overlap window</dt>
                    <dd className="lcb-mono">{worker.overlapWindow ?? "Not recorded"}</dd>
                    <dt>Latest evidence</dt>
                    <dd>
                      {worker.diffSummary ??
                        worker.terminalSnippet ??
                        (worker.previewTabId ? `Preview tab ${worker.previewTabId}` : "No recorded evidence")}
                    </dd>
                  </dl>
                  <div className="lcb-compare-actions">
                    <button
                      type="button"
                      className="lcb-btn"
                      data-pause-worker={worker.botId}
                      disabled={!canPause || pausingBotId === worker.botId}
                      onClick={() => void onPauseWorker?.(worker.botId)}
                    >
                      {pausingBotId === worker.botId ? "Pausing…" : `Pause ${worker.botName}`}
                    </button>
                  </div>
                </div>
              );
            })}
          </div>
        </section>
      )}
    </details>
  );
}
