import { useEffect, useId, useLayoutEffect, useMemo, useRef, useState } from "react";
import { BotFace } from "../../bot-faces";
import { resolveConfiguredBotAvatar, useCrewProfiles } from "../crewProfileStore";
import {
  WorkerPreviewTile,
  type WorkerPreviewCadence,
  type WorkerPreviewSubscribeParams,
} from "../../../../ui/workerPreview/WorkerPreviewTile";
import type {
  WorkerPointerEvent,
  WorkerPreviewFrame,
} from "../../../../ui/workerPreview/coordinateTransform";
import { isClickableCrewPath, openCrewPathInCode } from "../../runpage/link";
import type { WorkerStripCard, WorkerSurfaceMode } from "./liveBoardModel";

export interface WorkerPreviewBinding {
  frame: WorkerPreviewFrame | null;
  pointer?: WorkerPointerEvent | null;
  actionLabel?: string;
  subscribe?: (params: WorkerPreviewSubscribeParams) => (() => void) | void;
  onVisibilityChange?: (active: boolean, cadence: WorkerPreviewCadence) => void;
}

export interface WorkerStripProps {
  threadId?: string;
  workers: readonly WorkerStripCard[];
  selectedBotId?: string | null;
  stale?: boolean;
  remote?: boolean;
  saving?: boolean;
  pausingBotId?: string | null;
  previews?: Readonly<Record<string, WorkerPreviewBinding>>;
  onSelectWorker?: (worker: WorkerStripCard) => void;
  onPauseWorker?: (botId: string) => void | Promise<void>;
}

const MODE_LABELS: Readonly<Record<WorkerSurfaceMode, string>> = {
  code: "Code",
  browser: "Browser",
  guest_desktop: "Desktop",
};

function surfaceForMode(mode: WorkerSurfaceMode): "code" | "isolated-browser" | "guest-desktop" {
  if (mode === "browser") return "isolated-browser";
  if (mode === "guest_desktop") return "guest-desktop";
  return "code";
}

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
  threadId,
  workers,
  selectedBotId,
  stale = false,
  remote = false,
  saving = false,
  pausingBotId = null,
  previews,
  onSelectWorker,
  onPauseWorker,
}: WorkerStripProps) {
  const [stripOpen, setStripOpen] = useState(true);
  const [compareOpen, setCompareOpen] = useState(false);
  const [pinnedIds, setPinnedIds] = useState<string[] | null>(null);
  const [docHidden, setDocHidden] = useState<boolean>(() =>
    typeof document !== "undefined" ? document.hidden : false,
  );
  const globalProfile = useCrewProfiles((state) => state.global);
  const stripBodyId = useId();
  const pinCompareBtnRef = useRef<HTMLButtonElement>(null);
  const pendingCompareCloseFocusRef = useRef(false);

  useLayoutEffect(() => {
    if (!pendingCompareCloseFocusRef.current || compareOpen) return;
    pendingCompareCloseFocusRef.current = false;
    const active = document.activeElement;
    if (active === null || active === document.body) {
      pinCompareBtnRef.current?.focus({ preventScroll: true });
    }
  }, [compareOpen]);

  useEffect(() => {
    if (typeof document === "undefined") return;
    const onVisibilityChange = () => setDocHidden(document.hidden);
    document.addEventListener("visibilitychange", onVisibilityChange);
    return () => document.removeEventListener("visibilitychange", onVisibilityChange);
  }, []);

  const effectivePinned = useMemo(() => {
    if (pinnedIds === null) {
      return workers.slice(0, 2).map((w) => w.botId);
    }
    return pinnedIds.filter((id) => workers.some((w) => w.botId === id)).slice(0, 2);
  }, [pinnedIds, workers]);

  const comparedWorkers = useMemo(
    () =>
      effectivePinned
        .map((id) => workers.find((w) => w.botId === id))
        .filter((w): w is WorkerStripCard => Boolean(w)),
    [effectivePinned, workers],
  );

  const togglePin = (botId: string) => {
    const base = effectivePinned;
    if (base.includes(botId)) {
      setPinnedIds(base.filter((id) => id !== botId));
    } else if (base.length >= 2) {
      setPinnedIds([base[1]!, botId]);
    } else {
      setPinnedIds([...base, botId]);
    }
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
    <section className="lcb-worker-strip" aria-label="Active workers strip" data-worker-strip="true">
      <div className="lcb-worker-strip-head">
        <button
          type="button"
          className="lcb-strip-toggle"
          aria-expanded={stripOpen}
          aria-controls={stripOpen ? stripBodyId : undefined}
          onClick={() => setStripOpen((open) => !open)}
        >
          <span aria-hidden="true">{stripOpen ? "▾" : "▸"}</span>
          <span>{summaryLabel}</span>
        </button>
        <div className="lcb-row">
          <button
            ref={pinCompareBtnRef}
            type="button"
            className="lcb-btn"
            data-pin-compare="true"
            aria-pressed={compareOpen}
            disabled={workers.length < 2}
            onClick={() => {
              setStripOpen(true);
              setCompareOpen((open) => !open);
            }}
          >
            Pin 2 for comparison
          </button>
        </div>
      </div>

      {stripOpen && (
        <div id={stripBodyId} className="lcb-worker-strip-body">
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
                const isStale = stale || worker.stale;
                const animateFace = !isStale && !docHidden && !worker.paused && worker.state === "executing";
                const surfaceAttr = surfaceForMode(worker.mode);
                const workerAvatar = resolveConfiguredBotAvatar(globalProfile, undefined, worker.role, worker.botId, { botName: worker.botName });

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
                        data-face-animated={animateFace ? "true" : "false"}
                        onClick={() => onSelectWorker?.(worker)}
                      >
                        <BotFace
                          role={worker.role}
                          faceStyle={workerAvatar.faceStyle}
                          shape={workerAvatar.silhouetteShape}
                          color={workerAvatar.color}
                          sunglasses={workerAvatar.sunglasses}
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
                        {worker.ownedPaths.length > 0 ? (
                          <div className="lcb-row lcb-file-list" aria-label="Worker files">
                            {worker.ownedPaths.slice(0, 4).map((ownedPath) =>
                              isClickableCrewPath(ownedPath) ? (
                                <button
                                  key={ownedPath}
                                  type="button"
                                  className="lcb-file-link"
                                  title={`Open ${ownedPath} in Code`}
                                  onClick={() => openCrewPathInCode(ownedPath, { threadId, worktreePath: worker.checkout })}
                                >
                                  {ownedPath}
                                </button>
                              ) : (
                                <span key={ownedPath} className="lcb-mono">{ownedPath}</span>
                              ),
                            )}
                          </div>
                        ) : null}
                      </div>
                    ) : (
                      <div
                        className="lcb-browser-slot"
                        data-preview-slot={worker.mode}
                        data-preview-tab-id={worker.previewTabId ?? undefined}
                      >
                        <div className="lcb-browser-chrome">
                          <span>Isolated {MODE_LABELS[worker.mode]}</span>
                          <span className="lcb-mono">
                            {worker.previewTabId ? `tab ${worker.previewTabId}` : "Preview slot ready"}
                          </span>
                        </div>
                        {(() => {
                          const binding =
                            previews?.[worker.botId] ??
                            (worker.previewTabId ? previews?.[worker.previewTabId] : undefined);
                          if (
                            binding &&
                            worker.workspaceId &&
                            worker.generation !== null &&
                            worker.previewTabId
                          ) {
                            return (
                              <WorkerPreviewTile
                                workspaceId={worker.workspaceId}
                                generation={worker.generation}
                                surfaceId={worker.previewTabId}
                                workerName={worker.botName}
                                workspaceMode={worker.mode}
                                mode={isSelected ? "focused" : "thumbnail"}
                                visible={stripOpen && !isStale && !worker.paused}
                                pausedReason={
                                  isStale ? "Preview paused while disconnected." : undefined
                                }
                                frame={binding.frame}
                                pointer={binding.pointer ?? null}
                                actionLabel={binding.actionLabel}
                                subscribe={binding.subscribe}
                                onVisibilityChange={binding.onVisibilityChange}
                              />
                            );
                          }
                          return (
                            <p className="lcb-muted">
                              {isStale
                                ? "Preview paused while disconnected."
                                : worker.previewTabId
                                  ? "Live preview stream bound to isolated workspace lease."
                                  : "Waiting for isolated preview tab binding."}
                            </p>
                          );
                        })()}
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

          {compareOpen && workers.length >= 2 && (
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
                  onClick={() => {
                    pendingCompareCloseFocusRef.current = true;
                    setCompareOpen(false);
                  }}
                >
                  Close comparison
                </button>
              </div>
              {comparedWorkers.length < 2 ? (
                <p className="lcb-muted" role="status">
                  Pin 2 workers above to compare them side by side ({comparedWorkers.length}/2 pinned).
                </p>
              ) : (
                <div className="lcb-compare-grid">
                  {comparedWorkers.map((worker) => {
                    const lease = leaseLabel(worker);
                    const canStop =
                      !remote &&
                      !stale &&
                      !worker.stale &&
                      !worker.paused &&
                      worker.state === "executing" &&
                      Boolean(onPauseWorker);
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
                            {worker.ownedPaths.length > 0
                              ? worker.ownedPaths.map((ownedPath, index) => (
                                  <span key={`${ownedPath}:${index}`}>
                                    {index > 0 ? ", " : null}
                                    {isClickableCrewPath(ownedPath) ? (
                                      <button
                                        type="button"
                                        className="lcb-file-link"
                                        title={`Open ${ownedPath} in Code`}
                                        onClick={() => openCrewPathInCode(ownedPath, { threadId, worktreePath: worker.checkout })}
                                      >
                                        {ownedPath}
                                      </button>
                                    ) : (
                                      ownedPath
                                    )}
                                  </span>
                                ))
                              : "Not recorded"}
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
                            data-stop-worker={worker.botId}
                            disabled={!canStop || saving || pausingBotId === worker.botId}
                            onClick={() => void onPauseWorker?.(worker.botId)}
                          >
                            {pausingBotId === worker.botId ? "Stopping…" : `Stop ${worker.botName}`}
                          </button>
                        </div>
                      </div>
                    );
                  })}
                </div>
              )}
            </section>
          )}
        </div>
      )}
    </section>
  );
}
