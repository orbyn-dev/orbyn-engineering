import {
  useCallback, useEffect, useId, useLayoutEffect, useMemo, useRef, useState,
  type KeyboardEvent, type ReactNode,
} from "react";
import type { CrewGoal } from "../../../../generated/CrewGoal";
import type { DelegatedBotSummary } from "../../../../generated/DelegatedBotSummary";
import { routeHref } from "../../../../product/state/route";
import { BotFace } from "../../bot-faces";
import { resolveConfiguredBotAvatar, useCrewProfiles } from "../crewProfileStore";
import { goalRows, goalTime } from "../goalRows";
import {
  projectGoalToBoardColumns, projectWorkerStrip,
  type BoardColumn, type BoardTaskCard, type WorkerStripCard,
} from "./liveBoardModel";
import { useNarrowBoardReset } from "./useNarrowBoardReset";
import { WorkerStrip } from "./WorkerStrip";
import { useWorkerPreviewBindings } from "./workerPreviewClient";
import "./liveBoard.css";

export interface LeadChatMessage {
  id: string;
  author: string;
  text: string;
  timestamp?: string;
}

export interface LiveCrewBoardProps {
  goal: CrewGoal;
  threadId: string;
  bots?: readonly DelegatedBotSummary[];
  stale?: boolean;
  lastUpdatedAt?: string | null;
  remote?: boolean;
  saving?: boolean;
  selectedStepId?: string | null;
  onSelectStep?: (stepId: string) => void;
  onSelectWorker?: (worker: WorkerStripCard) => void;
  onStopNewWork?: () => void | Promise<void>;
  onPauseWorkerInput?: (botId: string) => void | Promise<void>;
  onCancelRun?: () => void;
  leadMessages?: readonly LeadChatMessage[];
  inspectorContent?: ReactNode;
  defaultLeadOpen?: boolean;
}

const CARD_INTERACTIVE_SELECTOR = "a, button, input, select, textarea, [role='link'], [role='button'], [contenteditable]:not([contenteditable='false']), [tabindex]:not([tabindex='-1'])";

function faceStateForCard(card: BoardTaskCard): "working" | "waiting" | "idle" {
  if (card.stale) return "idle";
  if (card.evidenceState === "executing") return "working";
  if (card.evidenceState === "waiting" || card.evidenceState === "failed") return "waiting";
  return "idle";
}

function initialLeadDrawerOpen(override?: boolean): boolean {
  if (typeof override === "boolean") return override;
  if (typeof window === "undefined") return false;
  return window.innerWidth >= 1024;
}

export function LiveCrewBoard({
  goal, threadId, bots = [], stale = false, lastUpdatedAt, remote = false, saving = false,
  selectedStepId, onSelectStep, onSelectWorker, onStopNewWork, onPauseWorkerInput, onCancelRun,
  leadMessages = [], inspectorContent, defaultLeadOpen,
}: LiveCrewBoardProps) {
  const [leadOpen, setLeadOpen] = useState<boolean>(() => initialLeadDrawerOpen(defaultLeadOpen));
  const [pauseMenuOpen, setPauseMenuOpen] = useState(false);
  const shellRef = useRef<HTMLDivElement>(null);
  const [narrowStageFilter, setNarrowStageFilter] = useNarrowBoardReset(shellRef);
  const [detailSheetOpen, setDetailSheetOpen] = useState(false);
  const [inspectorFocusSeq, setInspectorFocusSeq] = useState(0);
  const [selectedBotId, setSelectedBotId] = useState<string | null>(null);
  const [pausingBotId, setPausingBotId] = useState<string | null>(null);
  const [nowMs, setNowMs] = useState<number>(() => Date.now());
  const [docHidden, setDocHidden] = useState<boolean>(() =>
    typeof document !== "undefined" ? document.hidden : false,
  );
  const globalProfile = useCrewProfiles((state) => state.global);
  const chiefAvatar = resolveConfiguredBotAvatar(globalProfile, undefined, "chief_of_staff", "chief");

  const leadDrawerId = useId();
  const inspectorId = useId();
  const pauseMenuRef = useRef<HTMLDivElement>(null);
  const pauseTriggerRef = useRef<HTMLButtonElement>(null);
  const pauseMenuListRef = useRef<HTMLDivElement>(null);
  const pendingPauseFocusRef = useRef(false);
  const boardScrollRef = useRef<HTMLDivElement>(null);
  const scrollPosRef = useRef<{ top: number; left: number }>({ top: 0, left: 0 });
  const inspectorRef = useRef<HTMLElement>(null);
  const cardRefs = useRef<Map<string, HTMLElement>>(new Map());
  const focusOriginStepIdRef = useRef<string | null>(null);

  const rows = useMemo(() => goalRows(goal, stale), [goal, stale]);
  const live =
    !stale &&
    (goal.state === "active" || goal.state === "paused") &&
    rows.some((row) => ["queued", "running", "recovering"].includes(row.state));

  useEffect(() => {
    if (typeof document === "undefined") return;
    const onVisibilityChange = () => setDocHidden(document.hidden);
    document.addEventListener("visibilitychange", onVisibilityChange);
    return () => document.removeEventListener("visibilitychange", onVisibilityChange);
  }, []);

  useEffect(() => {
    if (!live) return;
    setNowMs(Date.now());
    const timer = window.setInterval(() => {
      if (typeof document !== "undefined" && document.hidden) return;
      setNowMs(Date.now());
    }, 5000);
    return () => window.clearInterval(timer);
  }, [live]);

  const columns: BoardColumn[] = useMemo(
    () => projectGoalToBoardColumns(goal, rows, bots, { nowMs, stale }),
    [goal, rows, bots, nowMs, stale],
  );

  const workers: WorkerStripCard[] = useMemo(
    () => projectWorkerStrip(goal, rows, bots, { stale }),
    [goal, rows, bots, stale],
  );
  const workerPreviews = useWorkerPreviewBindings(threadId, workers, stale);

  const allCards = useMemo(() => columns.flatMap((col) => col.cards), [columns]);
  const activeCard = useMemo(
    () => allCards.find((card) => card.stepId === selectedStepId) ?? allCards[0] ?? null,
    [allCards, selectedStepId],
  );

  const visibleColumns = useMemo(
    () => (narrowStageFilter === "all" ? columns : columns.filter((col) => col.stage === narrowStageFilter)),
    [columns, narrowStageFilter],
  );
  const visibleCards = useMemo(() => visibleColumns.flatMap((col) => col.cards), [visibleColumns]);

  // Preserve board scroll position across live updates so events never jump the viewport.
  useLayoutEffect(() => {
    const el = boardScrollRef.current;
    if (!el) return;
    if (el.scrollTop !== scrollPosRef.current.top) el.scrollTop = scrollPosRef.current.top;
    if (el.scrollLeft !== scrollPosRef.current.left) el.scrollLeft = scrollPosRef.current.left;
  }, [goal, bots]);

  useEffect(() => {
    if (!detailSheetOpen || inspectorFocusSeq === 0) return;
    inspectorRef.current?.focus();
  }, [detailSheetOpen, inspectorFocusSeq]);

  useLayoutEffect(() => {
    if (!pendingPauseFocusRef.current || pauseMenuOpen) return;
    pendingPauseFocusRef.current = false;
    if (document.activeElement === null || document.activeElement === document.body) pauseTriggerRef.current?.focus({ preventScroll: true });
  }, [pauseMenuOpen]);
  useEffect(() => {
    if (!pauseMenuOpen) return;
    pauseMenuListRef.current?.querySelector<HTMLButtonElement>('[role="menuitem"]:not(:disabled)')?.focus();
    const onPointerDown = (event: MouseEvent) => {
      if (pauseMenuRef.current && !pauseMenuRef.current.contains(event.target as Node)) setPauseMenuOpen(false);
    };
    const onKeyDown = (event: globalThis.KeyboardEvent) => {
      if (event.key === "Escape") {
        event.preventDefault();
        setPauseMenuOpen(false);
        pauseTriggerRef.current?.focus();
      }
    };
    document.addEventListener("mousedown", onPointerDown);
    document.addEventListener("keydown", onKeyDown);
    return () => {
      document.removeEventListener("mousedown", onPointerDown);
      document.removeEventListener("keydown", onKeyDown);
    };
  }, [pauseMenuOpen]);

  const handlePauseMenuKeyDown = (event: KeyboardEvent<HTMLDivElement>) => {
    const items = Array.from(
      pauseMenuListRef.current?.querySelectorAll<HTMLButtonElement>('[role="menuitem"]:not(:disabled)') ?? [],
    );
    if (items.length === 0) return;
    const current = items.indexOf(document.activeElement as HTMLButtonElement);
    if (event.key === "ArrowDown" || event.key === "ArrowUp") {
      event.preventDefault();
      const delta = event.key === "ArrowDown" ? 1 : -1;
      const next = current < 0 ? 0 : (current + delta + items.length) % items.length;
      items[next]?.focus();
    } else if (event.key === "Home") {
      event.preventDefault();
      items[0]?.focus();
    } else if (event.key === "End") {
      event.preventDefault();
      items.at(-1)?.focus();
    }
  };

  const focusCard = useCallback((stepId: string | null) => {
    if (!stepId) return;
    cardRefs.current.get(stepId)?.focus();
  }, []);

  const openInspectorForCard = useCallback(
    (card: BoardTaskCard) => {
      focusOriginStepIdRef.current = card.stepId;
      onSelectStep?.(card.stepId);
      if (card.workerId) setSelectedBotId(card.workerId);
      setDetailSheetOpen(true);
      setInspectorFocusSeq((n) => n + 1);
    },
    [onSelectStep],
  );

  const closeDetailAndReturnFocus = useCallback(() => {
    setDetailSheetOpen(false);
    const originId = focusOriginStepIdRef.current ?? activeCard?.stepId ?? null;
    focusCard(originId);
  }, [activeCard?.stepId, focusCard]);

  const handleCardKeyDown = (event: KeyboardEvent<HTMLElement>, visibleColIndex: number, cardIndex: number, card: BoardTaskCard) => {
    const interactive = event.target instanceof Element ? event.target.closest(CARD_INTERACTIVE_SELECTOR) : null;
    if (interactive && interactive !== event.currentTarget && event.currentTarget.contains(interactive)) return;
    if (event.key === "Enter" || event.key === " ") {
      event.preventDefault();
      openInspectorForCard(card);
      return;
    }
    if (event.key === "Home") {
      event.preventDefault();
      const first = visibleCards[0];
      if (first) { onSelectStep?.(first.stepId); focusCard(first.stepId); }
      return;
    }
    if (event.key === "End") {
      event.preventDefault();
      const last = visibleCards.at(-1);
      if (last) { onSelectStep?.(last.stepId); focusCard(last.stepId); }
      return;
    }
    if (event.key === "ArrowDown" || event.key === "ArrowUp") {
      event.preventDefault();
      const colCards = visibleColumns[visibleColIndex]?.cards ?? [];
      if (colCards.length === 0) return;
      const delta = event.key === "ArrowDown" ? 1 : -1;
      const next = colCards[(cardIndex + delta + colCards.length) % colCards.length];
      if (next) { onSelectStep?.(next.stepId); focusCard(next.stepId); }
      return;
    }
    if (event.key === "ArrowRight" || event.key === "ArrowLeft") {
      event.preventDefault();
      const nonEmpty = visibleColumns
        .map((col, idx) => ({ col, idx }))
        .filter(({ col }) => col.cards.length > 0);
      if (nonEmpty.length === 0) return;
      const pos = nonEmpty.findIndex(({ idx }) => idx === visibleColIndex);
      const delta = event.key === "ArrowRight" ? 1 : -1;
      const targetCol = nonEmpty[(pos + delta + nonEmpty.length) % nonEmpty.length]!.col;
      const next = targetCol.cards[Math.min(cardIndex, targetCol.cards.length - 1)]!;
      onSelectStep?.(next.stepId);
      focusCard(next.stepId);
    }
  };

  const handleSelectWorker = useCallback(
    (worker: WorkerStripCard) => {
      setSelectedBotId(worker.botId);
      if (worker.stepId) {
        focusOriginStepIdRef.current = worker.stepId;
        onSelectStep?.(worker.stepId);
      }
      onSelectWorker?.(worker);
      setDetailSheetOpen(true);
      setInspectorFocusSeq((n) => n + 1);
    },
    [onSelectStep, onSelectWorker],
  );

  const handlePauseWorker = useCallback(
    async (botId: string) => {
      if (!onPauseWorkerInput) return;
      setPausingBotId(botId);
      try {
        await onPauseWorkerInput(botId);
      } finally {
        setPausingBotId(null);
      }
    },
    [onPauseWorkerInput],
  );

  const activeWorkerCount = workers.filter(
    (w) => w.state === "executing" && !w.stale && !w.paused,
  ).length;
  const paused = goal.state === "paused";
  const open = goal.state === "active" || paused;
  const canCancel = (open || goal.state === "planning") && !remote;
  const runningBotIds = useMemo(
    () =>
      new Set(
        bots
          .filter((b) => b.state === "executing" || b.state === "acquiring" || b.state === "compacting")
          .map((b) => b.bot_id),
      ),
    [bots],
  );
  const targetWorkerId =
    (selectedBotId && runningBotIds.has(selectedBotId) ? selectedBotId : null) ??
    (activeCard?.workerId && runningBotIds.has(activeCard.workerId) ? activeCard.workerId : null) ??
    bots.find((b) => runningBotIds.has(b.bot_id))?.bot_id ??
    null;
  const targetWorker = workers.find((w) => w.botId === targetWorkerId) ?? null;
  const canPauseWorker =
    !remote && !stale && !saving && Boolean(targetWorkerId) && Boolean(onPauseWorkerInput) && !targetWorker?.paused;

  const staleStamp = lastUpdatedAt ?? goal.updated_at;

  return (
    <div
      ref={shellRef}
      className="lcb-shell"
      data-live-board="true"
      data-connection-state={stale ? "stale" : "live"}
    >
      <header className="lcb-topbar" role="region" aria-label="Live Crew goal header">
        <div className="lcb-row">
          <strong className="lcb-title">{goal.plan.objective}</strong>
          {stale ? (
            <span className="lcb-pill unknown" data-stale-indicator="static">
              Disconnected · last update {goalTime(staleStamp)}
            </span>
          ) : (
            <span
              className="lcb-pill"
              data-evidence-state={activeWorkerCount > 0 ? "executing" : paused ? "waiting" : "queued"}
            >
              {activeWorkerCount} active · {goal.plan.steps.length} steps
            </span>
          )}
        </div>

        <div className="lcb-row">
          <button
            type="button"
            className="lcb-btn"
            data-lead-chat-toggle="true"
            aria-expanded={leadOpen}
            aria-controls={leadOpen ? leadDrawerId : undefined}
            onClick={() => setLeadOpen((prev) => !prev)}
          >
            <BotFace role="chief_of_staff" faceStyle={chiefAvatar.faceStyle} shape={chiefAvatar.silhouetteShape} color={chiefAvatar.color} sunglasses={chiefAvatar.sunglasses} state="idle" size={16} animated={false} label="Chief of Staff" />
            <span>{leadOpen ? "Hide lead chat" : "Show lead chat"}</span>
          </button>

          {!remote && (open || canCancel) && (
            <div className="lcb-pause-menu" ref={pauseMenuRef} data-pause-menu="single">
              <button
                ref={pauseTriggerRef}
                type="button"
                className="lcb-btn"
                aria-haspopup="menu"
                aria-expanded={pauseMenuOpen}
                disabled={saving}
                onClick={() => setPauseMenuOpen((prev) => !prev)}
              >
                Pause
              </button>
              {pauseMenuOpen && (
                <div
                  ref={pauseMenuListRef}
                  className="lcb-pause-popover"
                  role="menu"
                  aria-label="Pause crew run"
                  onKeyDown={handlePauseMenuKeyDown}
                >
                  <button
                    type="button"
                    className="lcb-pause-item"
                    role="menuitem"
                    data-pause-action="stop-new-work"
                    disabled={stale || !open || !onStopNewWork}
                    onClick={() => { pendingPauseFocusRef.current = true; setPauseMenuOpen(false); void onStopNewWork?.(); }}
                  >
                    <b>{paused ? "Resume new work" : "Stop new work"}</b>
                    <small>{paused ? "Allow queued steps to start again" : "Finish active steps; do not start queued tasks"}</small>
                  </button>
                  <button
                    type="button"
                    className="lcb-pause-item"
                    role="menuitem"
                    data-pause-action="stop-worker"
                    disabled={!canPauseWorker}
                    onClick={() => { pendingPauseFocusRef.current = true; setPauseMenuOpen(false); if (targetWorkerId) void handlePauseWorker(targetWorkerId); }}
                  >
                    <b>Stop worker (pauses goal)</b>
                    <small>
                      {targetWorker
                        ? `Stops ${targetWorker.botName} and pauses new goal work for review`
                        : "Select an active worker to stop"}
                    </small>
                  </button>
                  <button
                    type="button"
                    className="lcb-pause-item danger"
                    role="menuitem"
                    data-pause-action="cancel-run"
                    disabled={!canCancel || !onCancelRun}
                    onClick={() => { pendingPauseFocusRef.current = true; setPauseMenuOpen(false); onCancelRun?.(); }}
                  >
                    <b>Cancel run</b>
                    <small>End active workers and keep recorded receipts</small>
                  </button>
                </div>
              )}
            </div>
          )}
        </div>
      </header>

      {stale && (
        <div className="lcb-banner lcb-banner-stale" role="status" data-stale-banner="true">
          <span>
            Live stream disconnected. Showing last recorded state from{" "}
            <time dateTime={staleStamp}>{goalTime(staleStamp)}</time>.
          </span>
        </div>
      )}

      {paused && (
        <div className="lcb-banner lcb-banner-paused" role="status" data-paused-banner="true">
          <span>New assignments are paused. Already assigned work can finish.</span>
        </div>
      )}

      <nav className="lcb-narrow-stages" aria-label="Board stage filter">
        <button type="button" className="lcb-stage-pill" aria-pressed={narrowStageFilter === "all"} onClick={() => setNarrowStageFilter("all")}>
          All <span>{allCards.length}</span>
        </button>
        {columns.map((col) => (
          <button key={col.stage} type="button" className="lcb-stage-pill" aria-pressed={narrowStageFilter === col.stage} onClick={() => setNarrowStageFilter(col.stage)}>
            {col.label} <span>{col.cards.length}</span>
          </button>
        ))}
      </nav>

      <div className="lcb-workspace">
        {leadOpen && (
          <aside id={leadDrawerId} className="lcb-lead-drawer" aria-label="Lead discussion">
            <div className="lcb-head">
              <span className="lcb-row">
                <BotFace role="chief_of_staff" faceStyle={chiefAvatar.faceStyle} shape={chiefAvatar.silhouetteShape} color={chiefAvatar.color} sunglasses={chiefAvatar.sunglasses} state="idle" size={24} animated={false} label="Chief of Staff" />
                <b>Chief of Staff</b>
              </span>
              <span className="lcb-muted">Lead chat</span>
            </div>
            {leadMessages.length > 0 ? (
              <div className="lcb-lead-list">
                {leadMessages.map((msg) => (
                  <div key={msg.id} className="lcb-lead-msg">
                    <b>{msg.author}</b>
                    <p className="lcb-muted">{msg.text}</p>
                  </div>
                ))}
              </div>
            ) : (
              <div className="lcb-lead-msg">
                <p className="lcb-muted">Steer the goal or ask the Chief of Staff in the thread conversation.</p>
                <a className="lcb-link" href={routeHref({ name: "thread", id: threadId })}>Open lead thread</a>
              </div>
            )}
          </aside>
        )}

        <div className="lcb-main">
          {goal.plan.steps.length === 0 ? (
            <div className="lcb-empty" role="status" data-board-empty="true">
              <p>No planned tasks yet. Tasks appear on the board once the lead publishes a plan.</p>
            </div>
          ) : (
            <div
              ref={boardScrollRef}
              className="lcb-board-scroll"
              onScroll={(event) => {
                scrollPosRef.current = { top: event.currentTarget.scrollTop, left: event.currentTarget.scrollLeft };
              }}
            >
              <div className="lcb-board" role="region" aria-label="Live Crew board columns">
                {visibleColumns.map((col, visibleColIndex) => (
                    <section key={col.stage} className="lcb-col" aria-label={`${col.label} stage`} data-stage={col.stage}>
                      <header className="lcb-col-head">
                        <span>{col.label}</span>
                        <span className="lcb-col-count">{col.cards.length}</span>
                      </header>
                      {col.cards.length === 0 ? (
                        <p className="lcb-col-empty">No tasks</p>
                      ) : (
                        <div className="lcb-col-cards" role="list" aria-label={`${col.label} tasks`}>
                          {col.cards.map((card, cardIndex) => {
                            const isSelected = activeCard?.stepId === card.stepId;
                            const animateFace = !stale && !docHidden && !card.stale && card.evidenceState === "executing";
                            const cardAvatar = resolveConfiguredBotAvatar(globalProfile, undefined, card.workerRole, card.workerId ?? undefined, { botName: card.workerName });
                            return (
                              <article
                                key={card.stepId}
                                ref={(el) => {
                                  if (el) cardRefs.current.set(card.stepId, el);
                                  else cardRefs.current.delete(card.stepId);
                                }}
                                role="listitem"
                                tabIndex={0}
                                aria-current={isSelected ? "true" : undefined}
                                className={isSelected ? "lcb-task selected" : "lcb-task"}
                                data-task-id={card.stepId}
                                data-evidence-state={card.evidenceState}
                                onClick={() => openInspectorForCard(card)}
                                onKeyDown={(event) => handleCardKeyDown(event, visibleColIndex, cardIndex, card)}
                              >
                                <div className="lcb-head">
                                  <span className="lcb-task-title">{card.title}</span>
                                  <span className="lcb-mono lcb-elapsed">{card.elapsedLabel}</span>
                                </div>
                                <div className="lcb-head">
                                  <span className="lcb-worker-id" data-face-animated={animateFace ? "true" : "false"}>
                                    <BotFace role={card.workerRole} faceStyle={cardAvatar.faceStyle} shape={cardAvatar.silhouetteShape} color={cardAvatar.color} sunglasses={cardAvatar.sunglasses} state={faceStateForCard(card)} size={24} animated={animateFace} label={card.workerName} />
                                    <span>{card.workerName}</span>
                                  </span>
                                  <span className="lcb-pill" data-evidence-state={card.evidenceState}>{card.evidenceLabel}</span>
                                </div>
                                {(card.dependencyChip || card.workspaceLabel) && (
                                  <div className="lcb-row">
                                    {card.dependencyChip && <span className="lcb-dep-chip" data-dependency-chip="true">{card.dependencyChip}</span>}
                                    {card.workspaceLabel && <span className="lcb-pill lease">{card.workspaceLabel}</span>}
                                  </div>
                                )}
                                {card.deepLinks.length > 0 && (
                                  <div className="lcb-row lcb-links">
                                    {card.deepLinks.map((link) => (
                                      <a
                                        key={link.href}
                                        className="lcb-deep-link"
                                        data-deep-link={link.kind}
                                        href={link.href}
                                        target="_blank"
                                        rel="noopener noreferrer"
                                        onClick={(event) => event.stopPropagation()}
                                      >
                                        {link.label}
                                      </a>
                                    ))}
                                  </div>
                                )}
                              </article>
                            );
                          })}
                        </div>
                      )}
                    </section>
                ))}
              </div>
            </div>
          )}

          <WorkerStrip
            threadId={threadId}
            workers={workers}
            selectedBotId={selectedBotId}
            stale={stale}
            remote={remote}
            saving={saving}
            pausingBotId={pausingBotId}
            previews={workerPreviews}
            onSelectWorker={handleSelectWorker}
            onPauseWorker={onPauseWorkerInput ? handlePauseWorker : undefined}
          />
        </div>

        {inspectorContent && (
          <aside
            id={inspectorId}
            ref={inspectorRef}
            tabIndex={-1}
            className={detailSheetOpen ? "lcb-inspector open" : "lcb-inspector"}
            role="region"
            aria-label="Task evidence"
            data-inspector-pane="4412"
            onKeyDown={(event) => {
              if (event.key === "Escape") { event.preventDefault(); event.stopPropagation(); closeDetailAndReturnFocus(); }
            }}
          >
            <div className="lcb-inspector-head">
              <strong>Inspector</strong>
              <button type="button" className="lcb-btn-subtle" onClick={closeDetailAndReturnFocus}>Back to board</button>
            </div>
            <div className="lcb-inspector-body">{inspectorContent}</div>
          </aside>
        )}
      </div>
    </div>
  );
}
