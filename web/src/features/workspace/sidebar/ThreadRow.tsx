import { useNow } from "../../../lib/useNow";
import { AlarmClock, Check, CircleCheck, Clock, GitBranch, Pin, PinOff, Users, X } from "lucide-react";
import { memo, Suspense, lazy, useEffect, useLayoutEffect, useMemo, useRef, useState, type PointerEvent as ReactPointerEvent, type ReactNode } from "react";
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
import { threadRunState } from "./groups";
import { getBotSessionFocusStore, resolveConfiguredBotAvatarSafe, useCrewProfilesSafe, useCrewShell, type CrewShell } from "../crewShell";
import { delegatedSubtitle, deriveChiefState, mapThreadToBotState, type DelegatedBotSummary } from "./threadBots";
import { useThreadWaiting } from "../../../product/state/waitingThreads";
import { warmThread } from "../../../product/state/threadLogs";

const LazyIssueMark = lazy(() => import("../../issues").then((module) => ({ default: module.IssueMark })));

const HOVER_DELAY_MS = 150;
const EMPTY_BOTS: readonly DelegatedBotSummary[] = [];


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
  /** True when the trailing slot shows an active/error/attention dot rather than idle relative age. */
  hasIndicator: boolean;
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
      hasIndicator: true,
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
        hasIndicator: true,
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
      hasIndicator: true,
    };
  }
  if (thread.lifecycle?.limit) {
    return {
      text: <LimitStatus reset={thread.lifecycle.limit.resets_at} />,
      reason: null,
      running: false,
      hasIndicator: true,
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
      hasIndicator: true,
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
    hasIndicator: false,
  };
}

/** Keep the thread hover card inside the viewport on both axes, falling back below/above the row on narrow screens. */
export function placeHoverCard(
  anchor: Pick<DOMRect, "left" | "right" | "top" | "bottom">,
  viewport: { width: number; height: number },
  size?: { width: number; height: number },
): { left: number; top: number } {
  const edge = 8, gap = 4;
  if (viewport.width <= 0 || viewport.height <= 0) return { left: anchor.right + gap, top: anchor.top };
  const cardWidth = Math.min(size?.width || 320, Math.max(0, viewport.width - edge * 2));
  const cardHeight = Math.min(size?.height || 160, Math.max(0, viewport.height - edge * 2));
  const maxLeft = Math.max(edge, viewport.width - cardWidth - edge);
  const maxTop = Math.max(edge, viewport.height - cardHeight - edge);
  const clamp = (value: number, min: number, max: number) => Math.min(Math.max(value, min), max);
  const besideLeft = anchor.right + gap;
  if (besideLeft >= edge && besideLeft + cardWidth <= viewport.width - edge) {
    return { left: besideLeft, top: clamp(anchor.top, edge, maxTop) };
  }
  const belowTop = anchor.bottom + gap;
  const aboveTop = anchor.top - gap - cardHeight;
  const top = belowTop + cardHeight <= viewport.height - edge ? belowTop : aboveTop >= edge ? aboveTop : clamp(belowTop, edge, maxTop);
  return { left: clamp(anchor.left, edge, maxLeft), top };
}

/** Details for a row, beside it, after a short delay. Pointer only. */
function ThreadHoverCard({
  thread, projectName, project, branch, engine, engineName, subtitle, anchor,
}: {
  thread: Thread; projectName: string; project?: Project; branch: string | null;
  engine?: EngineStatus | null; engineName: string; subtitle?: string | null; anchor: DOMRect;
}) {
  const state = threadRunState(thread);
  const cardRef = useRef<HTMLDivElement>(null);
  const viewport = () => ({ width: window.innerWidth, height: window.innerHeight });
  const [pos, setPos] = useState(() => placeHoverCard(anchor, viewport()));
  useLayoutEffect(() => {
    const el = cardRef.current;
    const next = placeHoverCard(
      anchor,
      viewport(),
      el && el.offsetWidth > 0 && el.offsetHeight > 0 ? { width: el.offsetWidth, height: el.offsetHeight } : undefined,
    );
    setPos((prev) => (prev.left === next.left && prev.top === next.top ? prev : next));
  }, [anchor]);
  return createPortal(
    <div ref={cardRef} className="hover-card" role="tooltip" style={{ left: pos.left, top: pos.top }}>
      <p className="hover-card-title">{thread.title}</p>
      <div className="hover-card-rows">
        <div><ProjectBadge name={projectName} project={thread.scratch ? undefined : project} /><span>{projectName}</span></div>
        {branch ? <div><GitBranch size={12} aria-hidden /><span>{branch}</span></div> : null}
        <div><ProviderLogo engine={engine ?? { id: thread.engine, name: engineName }} size={14} decorative /><span>{thread.model ? `${engineName}, ${thread.model}` : engineName}</span></div>
        {subtitle ? <div><Users size={12} aria-hidden /><span>{subtitle}</span></div> : null}
        {state ? <div><Clock size={12} aria-hidden /><span>{runStateLabels[state]}, {compactAge(thread.updated_at)}</span></div> : null}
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
  disambiguator = null,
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
  /** Inline timestamp disambiguator when multiple visible threads in the same group share a title. */
  disambiguator?: string | null;
  thread: Thread;
  section: SidebarSection;
  selected: boolean;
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
  const subtitle = delegatedSubtitle(bots, thread.skill_profile);
  const details = [
    projectName,
    branch,
    thread.model ? `${engineName}, ${thread.model}` : engineName,
    subtitle,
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
            ) : ledger ? (
              status.reason ? <span className="row-status tone-warn">{status.reason}</span> : null
            ) : disambiguator && !status.hasIndicator ? null : (
              status.text
            )}
          </span>
          <span className="row-actions">
            {section === "snoozed" ? (
              <button
                type="button"
                className="row-action"
                aria-label={`Wake chat now: ${thread.title}`}
                title="Wake chat now"
                onPointerDown={(event) => actions.onActionPress(event, thread, section)}
                onClick={(event) => {
                  event.preventDefault();
                  event.stopPropagation();
                  actions.onWake(thread);
                }}
              >
                <Clock size={14} aria-hidden />
              </button>
            ) : section === "settled" ? (
              <button
                type="button"
                className="row-action"
                aria-label={`Un-settle chat: ${thread.title}`}
                title="Un-settle chat"
                onPointerDown={(event) => actions.onActionPress(event, thread, section)}
                onClick={(event) => {
                  event.preventDefault();
                  event.stopPropagation();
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
                  aria-label={`Snooze chat: ${thread.title}`}
                  title="Snooze"
                  onClick={(event) => {
                    event.preventDefault();
                    event.stopPropagation();
                    actions.onSnooze(event, thread);
                  }}
                >
                  <Clock size={14} aria-hidden />
                </button>
                <button
                  type="button"
                  className="row-action"
                  aria-label={`Settle chat: ${thread.title}`}
                  title="Settle"
                  onPointerDown={(event) => actions.onActionPress(event, thread, section)}
                  onClick={(event) => {
                    event.preventDefault();
                    event.stopPropagation();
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
      aria-label={`Woke, dismiss for ${thread.title}`}
      title="This chat woke early. Dismiss"
      onClick={(event) => {
        event.preventDefault();
        event.stopPropagation();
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
      aria-label={`Unpin chat: ${thread.title}`}
      title="Unpin chat"
      onClick={(event) => {
        event.preventDefault();
        event.stopPropagation();
        actions.onUnpin(thread);
      }}
    >
      <Pin size={12} aria-hidden />
    </button>
  ) : null;

  const title = <span className="thread-row-title">{thread.title}</span>;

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
          {disambiguator ? <span className="thread-row-disambig">{disambiguator}</span> : null}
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
          subtitle={subtitle}
          anchor={hover}
        />
      ) : null}
    </li>
  );
});
