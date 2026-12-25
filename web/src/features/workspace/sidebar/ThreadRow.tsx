import { useNow } from "../../../lib/useNow";
import { AlarmClock, Check, CircleCheck, Clock, GitBranch, Pin, PinOff, X } from "lucide-react";
import { memo, Suspense, lazy, useEffect, useMemo, useRef, useState, type PointerEvent as ReactPointerEvent, type ReactNode } from "react";
import { createPortal } from "react-dom";
import type { EngineStatus, Project, Thread } from "../../../api/types";
import { compactAge } from "../../../lib/format";
import { isUnmanaged, unmanagedReason } from "../../../product/engines/unmanaged";
import { runStateLabels } from "../../../product/runs/stateLabels";
import { routeHref } from "../../../product/state/route";
import { engineById, useWorkspace } from "../../../product/state/workspace";
import { ProjectBadge } from "../../../product/ui/badges";
import { ProviderLogo } from "../../../product/ui/ProviderLogo";
import type { DropVerb, SidebarSection } from "./groups";
import { createLongPress } from "./longPress";
import { createSwipeReveal } from "./swipeReveal";
import { threadRunState } from "./RunState";
import { getBotSessionFocusStore, resolveConfiguredBotAvatarSafe, useCrewProfilesSafe, useCrewShell, type CrewShell } from "../crewShell";
import { deriveChiefState, mapThreadToBotState, type DelegatedBotSummary } from "./threadBots";
import { useThreadWaiting } from "../../../product/state/waitingThreads";
import { warmThread } from "../../../product/state/threadLogs";

const LazyIssueMark = lazy(() => import("../../issues").then((module) => ({ default: module.IssueMark })));

const HOVER_DELAY_MS = 150;
const EMPTY_BOTS: readonly DelegatedBotSummary[] = [];
const BOT_STATE_PRIORITY: readonly string[] = ["waiting", "failed", "working", "compacting", "thinking", "idle"];

/** Compact Line 2 subtitle shown only for active Crew delegation or a non-default specialist teammate. */
function delegatedSubtitle(bots: readonly DelegatedBotSummary[], skillProfile: string | null): string | null {
  const active = bots.filter((bot) => bot.state !== "idle" || bot.statusLabel === "Queued");
  if (active.length > 0) {
    const ordered = [...active].sort(
      (a, b) => BOT_STATE_PRIORITY.indexOf(a.state) - BOT_STATE_PRIORITY.indexOf(b.state),
    );
    const primary = ordered[0]!;
    const suffix = ordered.length > 1 ? ` +${ordered.length - 1}` : "";
    return primary.statusLabel ? `${primary.name} · ${primary.statusLabel}${suffix}` : `${primary.name}${suffix}`;
  }
  const specialist = skillProfile?.trim() ?? "";
  return specialist && !/^(?:default|chief|chief[_\s-]of[_\s-]staff)$/i.test(specialist) ? specialist : null;
}


const VERB_BADGE: Record<DropVerb, { label: string; icon: ReactNode }> = {
  pin: { label: "Pin", icon: <Pin size={12} aria-hidden /> },
  unpin: { label: "Unpin", icon: <PinOff size={12} aria-hidden /> },
  settle: { label: "Settle", icon: <CircleCheck size={12} aria-hidden /> },
  unsettle: { label: "Un-settle", icon: <CircleCheck size={12} aria-hidden /> },
  wake: { label: "Wake", icon: <Clock size={12} aria-hidden /> },
};

interface RowStatus {
  /** Trailing text: a short status word, dot, or the relative age. */
  text: ReactNode;
  /** Why the person is needed, for lists that show only that: lower case, or null. */
  reason: "approval" | "question" | "limit" | "terminal" | null;
  running: boolean;
}

function LimitStatus({ reset }: { reset?: string | null }) {
  const at = reset ? Date.parse(reset) : Number.NaN;
  const now = useNow(Number.isFinite(at) && Date.now() <= at + 1000);
  const label = !Number.isFinite(at) ? "Limited" : at <= now ? "Ready to retry" : `Limited until ${new Date(at).toLocaleString()}`;
  return <><span className="status-dot" title={label} aria-hidden /><span className="sr-only">{label}</span></>;
}

function useRowStatus(thread: Thread): RowStatus {
  const active = thread.active_run;
  const approvals = useWorkspace((state) => state.approvals.data);
  const terminalWaits = useThreadWaiting(thread.id);
  if (terminalWaits && active?.state !== "awaiting_approval") {
    // An engine console in a terminal of this thread waits for the person (docs/cli-agent-attention.md).
    return {
      text: (
        <>
          <span className="status-dot tone-warn" title="Terminal" aria-hidden />
          <span className="sr-only">Terminal</span>
        </>
      ),
      reason: "terminal",
      running: false,
    };
  }
  if (active) {
    if (active.state === "awaiting_approval") {
      const asking = approvals && !approvals.some((approval) => approval.thread_id === thread.id);
      const word = asking ? "Question" : "Approval";
      return {
        text: (
          <>
            <span className="status-dot tone-warn" title={word} aria-hidden />
            <span className="sr-only">{word}</span>
          </>
        ),
        reason: asking ? "question" : "approval",
        running: false,
      };
    }
    const label = active.state === "admitted" ? "Queued" : thread.goal ? "Goal" : "Working";
    return {
      text: (
        <>
          <span className="status-dot tone-ink" title={label} aria-hidden />
          <span className="sr-only">{label}</span>
        </>
      ),
      reason: null,
      running: true,
    };
  }
  if (thread.lifecycle?.limit) {
    return {
      text: <LimitStatus reset={thread.lifecycle.limit.resets_at} />,
      reason: null,
      running: false,
    };
  }
  if (thread.last_run_state === "failed") {
    return {
      text: (
        <>
          <span className="status-dot tone-danger" title="Failed" aria-hidden />
          <span className="sr-only">Failed</span>
        </>
      ),
      reason: null,
      running: false,
    };
  }
  return {
    text: (
      <time className="row-age" dateTime={thread.updated_at}>
        {compactAge(thread.updated_at)}
      </time>
    ),
    reason: null,
    running: false,
  };
}

/** Details for a row, beside it, after a short delay. Pointer only. */
function ThreadHoverCard({
  thread,
  projectName,
  project,
  branch,
  engine,
  engineName,
  anchor,
}: {
  thread: Thread;
  projectName: string;
  project?: Project;
  branch: string | null;
  engine?: EngineStatus | null;
  engineName: string;
  anchor: DOMRect;
}) {
  const state = threadRunState(thread);
  return createPortal(
    <div className="hover-card" role="tooltip" style={{ left: anchor.right + 4, top: anchor.top }}>
      <p className="hover-card-title">{thread.title}</p>
      <div className="hover-card-rows">
        <div>
          <ProjectBadge name={projectName} project={thread.scratch ? undefined : project} />
          <span>{projectName}</span>
        </div>
        {branch ? (
          <div>
            <GitBranch size={12} aria-hidden />
            <span>{branch}</span>
          </div>
        ) : null}
        <div>
          <ProviderLogo engine={engine ?? { id: thread.engine, name: engineName }} size={14} decorative />
          <span>{thread.model ? `${engineName}, ${thread.model}` : engineName}</span>
        </div>
        {state ? (
          <div>
            <Clock size={12} aria-hidden />
            <span>
              {runStateLabels[state]}, {compactAge(thread.updated_at)}
            </span>
          </div>
        ) : null}
      </div>
    </div>,
    document.body,
  );
}

export interface RowActions {
  onClick(event: React.MouseEvent, thread: Thread): void;
  onPressStart(event: ReactPointerEvent, thread: Thread, section: SidebarSection): void;
  onActionPress(event: ReactPointerEvent, thread: Thread, section: SidebarSection): void;
  onMenu(event: { clientX: number; clientY: number }, thread: Thread): void;
  onSettle(thread: Thread): void;
  onUnsettle(thread: Thread): void;
  onSnooze(event: { clientX: number; clientY: number }, thread: Thread): void;
  onWake(thread: Thread): void;
  onUnpin(thread: Thread): void;
  onRowFocus(id: string): void;
  onFiles(thread: Thread, files: File[]): void;
  onDismissWoke(thread: Thread): void;
}

function RowChiefFace({ crew, thread, faceStyle, shape, color, state }: {
  crew: CrewShell; thread: Thread; faceStyle: import("../../crew").BotFaceStyle;
  shape?: import("../../crew").BotFaceShape; color?: string; state: import("../../crew").BotState;
}) {
  const reaction = crew.useBotStateReaction(thread.id, state, {
    lastRunState: thread.last_run_state, activeRunId: thread.active_run?.id ?? null,
  });
  const BotFace = crew.BotFace;
  return <BotFace role="chief_of_staff" faceStyle={faceStyle} shape={shape} color={color} phaseSeed={thread.id} size={24} state={state} reaction={reaction} halo={false} />;
}

export const ThreadRow = memo(function ThreadRow({
  thread,
  section,
  selected,
  compact: _compact,
  multiline,
  multiSelected,
  focusable,
  dragging,
  highlighted,
  nested = false,
  showProject = false,
  ledger = false,
  verb,
  actions,
  jumpHint,
  bots = EMPTY_BOTS,
}: {
  /** A row under its project folder: indented, status at the right. */
  nested?: boolean;
  /** Names the project beside the title, for lists that are not grouped by project. */
  showProject?: boolean;
  /** Ledger's short form: the reason in lower case, a spinner for running, otherwise the project. */
  ledger?: boolean;
  /** Shown while the jump modifier is held. */
  jumpHint?: number | null;
  thread: Thread;
  section: SidebarSection;
  selected: boolean;
  compact: boolean;
  multiline: boolean;
  multiSelected: boolean;
  focusable: boolean;
  dragging: boolean;
  highlighted: boolean;
  /** Set during a drag or a press-drag: what letting go does to this row. */
  verb: DropVerb | null;
  actions: RowActions;
  bots?: readonly DelegatedBotSummary[];
}) {
  const project = useWorkspace((state) => state.projects.data?.find((p) => p.id === thread.project_id));
  const engine = useWorkspace((state) => engineById(state.engines.data, thread.engine));
  const projectBranch = useWorkspace(
    (state) => state.managed.data?.targets.find((t) => t.project_id === thread.project_id)?.branch ?? null,
  );
  const branch = thread.worktree?.branch ?? projectBranch;
  const unmanaged = isUnmanaged(engine);
  const projectName = thread.scratch ? "No project" : (project?.name ?? "Unknown project");
  const engineName = engine?.name ?? thread.engine;
  const [hover, setHover] = useState<DOMRect | null>(null);
  const [fileOver, setFileOver] = useState(false);
  const timer = useRef<ReturnType<typeof setTimeout> | undefined>(undefined);
  useEffect(() => () => clearTimeout(timer.current), []);
  const lifecycle = thread.lifecycle;
  const pinned = Boolean(lifecycle?.pinned_at);
  const unread = lifecycle?.unread === true;
  const status = useRowStatus(thread);
  const globalProfile = useCrewProfilesSafe((state) => state.global);
  const projectProfile = useCrewProfilesSafe((state) => state.projects[thread.project_id]);
  const chiefAvatar = resolveConfiguredBotAvatarSafe(globalProfile, projectProfile, "chief_of_staff");
  const hasBots = bots.length > 0;
  const chiefState = deriveChiefState(thread, bots);
  const crew = useCrewShell();
  const delegatedStatus =
    hasBots && (chiefState === "waiting" || chiefState === "failed") && chiefState !== mapThreadToBotState(thread)
      ? chiefState === "waiting"
        ? "Delegated bot waiting"
        : "Delegated bot failed"
      : null;
  const details = [
    projectName,
    branch,
    thread.model ? `${engineName}, ${thread.model}` : engineName,
    delegatedStatus,
  ]
    .filter(Boolean)
    .join(" · ");
  // Project, branch and engine left the visible row; screen readers and keyboard users get them here.
  const detailsId = `thread-row-details-${thread.id}`;
  const stopHover = () => {
    clearTimeout(timer.current);
    setHover(null);
  };
  // A right-click focuses the row after the menu opens, which would start the card
  // again over the menu. No card starts after a menu was opened from this row, until
  // the pointer comes back or a key is pressed on it. Another row's or surface's menu
  // does not hold this card back.
  const menuFromRow = useRef(false);
  // Touch has no hover, so a long press opens the context menu, which carries the same actions as the row's strip.
  const latest = useRef({ actions, thread });
  latest.current = { actions, thread };
  const longPress = useMemo(() => createLongPress((at) => {
    menuFromRow.current = true;
    latest.current.actions.onMenu(at, latest.current.thread);
  }), []);
  useEffect(() => () => longPress.dispose(), [longPress]);
  // Touch also swipes: left reveals the Snooze and Settle strip, right (or a tap elsewhere) puts it away.
  const rowEl = useRef<HTMLAnchorElement>(null);
  const [revealed, setRevealed] = useState(false);
  const swipe = useMemo(() => createSwipeReveal(setRevealed), []);
  useEffect(() => () => swipe.dispose(), [swipe]);
  useEffect(() => {
    if (!revealed) return;
    const away = (event: PointerEvent) => {
      if (!rowEl.current?.querySelector(".row-actions")?.contains(event.target as Node | null)) swipe.close();
    };
    window.addEventListener("pointerdown", away, true);
    return () => window.removeEventListener("pointerdown", away, true);
  }, [revealed, swipe]);
  const startHover = (rect: DOMRect) => {
    clearTimeout(timer.current);
    timer.current = setTimeout(() => {
      if (menuFromRow.current) return;
      setHover(rect);
    }, HOVER_DELAY_MS);
  };

  const badge = verb ? (
    <span className="row-drop-badge" role="status">
      {VERB_BADGE[verb].icon}
      {VERB_BADGE[verb].label}
    </span>
  ) : null;

  const trailing = (
    <span className="row-trailing">
      {badge ?? (
        <>
          <span className="row-rest">
            {ledger ? null : <Suspense fallback={null}><LazyIssueMark threadId={thread.id} /></Suspense>}
            {section === "snoozed" && lifecycle?.snoozed_until ? (
              <time className="row-age" dateTime={lifecycle.snoozed_until}>
                {compactAge(lifecycle.snoozed_until)}
              </time>
            ) : (
              ledger
                ? status.reason
                  ? <span className="row-status tone-warn">{status.reason}</span>
                  : null
                : status.text
            )}
          </span>
          <span className="row-actions">
            {section === "snoozed" ? (
              <button
                type="button"
                className="row-action"
                aria-label="Wake thread now"
                title="Wake thread now"
                onPointerDown={(event) => actions.onActionPress(event, thread, section)}
                onClick={(event) => {
                  event.preventDefault();
                  actions.onWake(thread);
                }}
              >
                <Clock size={14} aria-hidden />
              </button>
            ) : section === "settled" ? (
              <button
                type="button"
                className="row-action"
                aria-label="Un-settle thread"
                title="Un-settle thread"
                onPointerDown={(event) => actions.onActionPress(event, thread, section)}
                onClick={(event) => {
                  event.preventDefault();
                  actions.onUnsettle(thread);
                }}
              >
                <CircleCheck size={14} aria-hidden />
              </button>
            ) : (
              <>
                <button
                  type="button"
                  className="row-action"
                  aria-label="Snooze thread"
                  title="Snooze"
                  onClick={(event) => {
                    event.preventDefault();
                    actions.onSnooze(event, thread);
                  }}
                >
                  <Clock size={14} aria-hidden />
                </button>
                <button
                  type="button"
                  className="row-action"
                  aria-label="Settle thread"
                  title="Settle"
                  onPointerDown={(event) => actions.onActionPress(event, thread, section)}
                  onClick={(event) => {
                    event.preventDefault();
                    actions.onSettle(thread);
                  }}
                >
                  <Check size={14} aria-hidden />
                </button>
              </>
            )}
          </span>
        </>
      )}
    </span>
  );

  const wokeMark = lifecycle?.woke_at ? (
    <button
      type="button"
      className="row-woke"
      aria-label="Dismiss Woke"
      title="This thread woke early. Dismiss"
      onClick={(event) => {
        event.preventDefault();
        actions.onDismissWoke(thread);
      }}
    >
      <AlarmClock size={10} aria-hidden />
      Woke
      <X size={10} aria-hidden />
    </button>
  ) : null;

  const pinMark = pinned ? (
    <button
      type="button"
      className="row-pin"
      aria-label="Unpin thread"
      title="Unpin thread"
      onClick={(event) => {
        event.preventDefault();
        actions.onUnpin(thread);
      }}
    >
      <Pin size={12} aria-hidden />
    </button>
  ) : null;

  const title = <span className="thread-row-title">{thread.title}</span>;
  const subtitle = delegatedSubtitle(bots, thread.skill_profile);

  return (
    <li
      data-thread-item={thread.id}
      data-section={section}
      data-jump-hint={jumpHint ?? undefined}
      data-dragging={dragging || undefined}
      data-selected={multiSelected || undefined}
      data-highlight={highlighted || undefined}
      data-file-over={fileOver || undefined}
      data-has-bots={hasBots ? "true" : undefined}
      onDragOver={(event) => {
        if (!event.dataTransfer.types.includes("Files")) return;
        event.preventDefault();
        setFileOver(true);
      }}
      onDragLeave={() => setFileOver(false)}
      onDrop={(event) => {
        setFileOver(false);
        if (event.dataTransfer.files.length === 0) return;
        event.preventDefault();
        actions.onFiles(thread, [...event.dataTransfer.files]);
      }}
    >
      <a
        ref={rowEl}
        className="thread-row teammate-row"
        title={details}
        aria-describedby={detailsId}
        data-unread={unread || undefined}
        data-multiline={multiline || undefined}
        data-nested={nested || undefined}
        data-has-subtitle={subtitle ? "true" : undefined}
        href={routeHref({ name: "thread", id: thread.id })}
        aria-current={selected ? "page" : undefined}
        tabIndex={focusable ? 0 : -1}
        draggable={false}
        data-revealed={revealed || undefined}
        onClick={(event) => {
          if (swipe.consumeClick()) {
            // The swipe that moved the strip is not a click on the row.
            event.preventDefault();
            return;
          }
          if (longPress.consumeClick()) {
            // The press that opened the menu is not a click on the row.
            event.preventDefault();
            return;
          }
          if (event.button === 0 && !event.metaKey && !event.ctrlKey && !event.shiftKey && !event.altKey && event.detail < 2) {
            getBotSessionFocusStore().getState().clear();
          }
          actions.onClick(event, thread);
        }}
        onPointerDown={(event) => {
          warmThread(thread.id);
          stopHover();
          longPress.down(event);
          swipe.down(event);
          actions.onPressStart(event, thread, section);
        }}
        onPointerMove={(event) => {
          longPress.move(event);
          swipe.move(event);
        }}
        onPointerUp={() => {
          longPress.end();
          swipe.end();
        }}
        onPointerCancel={() => {
          longPress.end();
          swipe.end();
        }}
        onFocus={(event) => {
          warmThread(thread.id);
          actions.onRowFocus(thread.id);
          if (!event.currentTarget.matches(":focus-visible")) return;
          startHover(event.currentTarget.getBoundingClientRect());
        }}
        onBlur={stopHover}
        onKeyDown={() => {
          menuFromRow.current = false;
        }}
        onPointerEnter={(event) => {
          if (event.pointerType !== "mouse") return;
          warmThread(thread.id);
          menuFromRow.current = false;
          startHover(event.currentTarget.getBoundingClientRect());
        }}
        onPointerLeave={stopHover}
        onContextMenu={(event) => {
          event.preventDefault();
          // A long press already opened the menu (Android also sends a contextmenu event); the keyboard's key is never skipped.
          if (longPress.contextMenu() === "skip") return;
          menuFromRow.current = true;
          stopHover();
          actions.onMenu(event, thread);
        }}
      >
        <span className="sb-bot-face" aria-hidden="true">
          {crew ? <RowChiefFace crew={crew} thread={thread} faceStyle={chiefAvatar.faceStyle} shape={chiefAvatar.silhouetteShape} color={chiefAvatar.colorHex} state={chiefState} /> : null}
        </span>
        <span className="thread-row-body">
          {title}
          {subtitle ? <span className="thread-row-name">{subtitle}</span> : null}
        </span>
        {wokeMark}
        {pinMark}
        {unmanaged ? (
          <span className="thread-row-project" title={unmanagedReason(engine)}>Unmanaged</span>
        ) : thread.scratch || showProject || (ledger && !status.reason && !status.running) ? (
          <span className="thread-row-project">{projectName}</span>
        ) : null}
        {trailing}
      </a>
      <span id={detailsId} className="sr-only">
        {details}
      </span>
      {hover && !dragging ? (
        <ThreadHoverCard
          thread={thread}
          projectName={projectName}
          project={project}
          branch={branch}
          engine={engine}
          engineName={engineName}
          anchor={hover}
        />
      ) : null}
    </li>
  );
});
