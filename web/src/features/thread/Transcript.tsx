import { useClearSelectionOnLeave } from "../../lib/clearSelection";
import { useCrewFlag } from "../crew";
import { G11ReplyFooter, delegatedWorkOf, replyFooterTargetOf } from "./crew/completion/delegatedWork";
import { useThreadSessionView } from "./crew/session/useThreadSessionView";
import { ArrowDown } from "lucide-react";
import { Fragment, memo, useCallback, useEffect, useLayoutEffect, useMemo, useRef, useState, type ReactNode } from "react";
import { useThreadLogs, type LocalPrompt } from "../../product/state/threadLogs";
import { useUi } from "../../product/state/ui";
import { useSteerMarks, withSteerMarks } from "../../product/state/steerMarks";
import { Button } from "../../ui/controls";
import { Empty, ErrorState, Loading } from "../../product/ui/states";
import { ChatSourceLinks } from "./messages/ChatSourceLinks";
import { ApprovalQueue } from "./prompts/ApprovalQueue";
import { TimelineRow } from "./timeline/items";
import { PlanCorrectionProvider } from "./plan-review/PlanCorrectionAction";
import { TurnSkills, useTurnSkills } from "./messages/TurnSkills";
import { TimelineThread } from "./timeline/timelineThread";
import { Minimap, type MinimapItem } from "./view/Minimap";
import type { MessageItem, ThreadItem, ToolItem } from "../../product/timeline/types";
import { createTranscriptRows } from "./timeline/transcriptRows";
import { rowWhere } from "./view/threadSearch";
import { liveRunTools } from "../../product/timeline/liveRunTools";
import { entryForMessage, firstUnread, type TimelineEntry } from "../../product/timeline/timeline";
import { registerTranscript } from "./timeline/transcriptRegistry";
import { registerTimelineScroll, runIdOf } from "../codemode";
import { OpenStateScope } from "../../ui/openState";
import { isBareCompactPrompt } from "../../product/timeline/compaction";
import { isChiefEligibleThread } from "./crew/chiefComms/chiefWorkLogModel";
import { isCrewWakePrompt } from "./prompts/runFailures";
import { isUnmanaged } from "../../product/engines/unmanaged";
import { engineById, useWorkspace } from "../../product/state/workspace";
import { UnmanagedFirstAction } from "./banners/UnmanagedFirstAction";
import { useAnnounce } from "./timeline/useAnnounce";
import { ReturningWorkerCall, useWorkerReturn } from "./background/workerReturn";
import { revealToolRow, TRANSCRIPT_REVEAL_SCROLL_EVENT } from "./trail/toolRowScroll";
import { useHeldRows } from "./timeline/useHeldRows";
import { NEAR_BOTTOM, useRowWindow, type Anchor } from "./timeline/useRowWindow";

function entryHasTool(entry: TimelineEntry): boolean {
  if (entry.kind === "work") return entry.items.some((item) => item.kind === "tool");
  if (entry.kind === "fold") return entry.entries.some(entryHasTool);
  return false;
}

/** Farther than this many viewports from the end, a scroll has left it, whatever was last seen. */
const FAR_FROM_END = 2;
const NO_RUNS = {};
const NO_ITEMS: readonly ThreadItem[] = [];
const NO_TOOLS: ToolItem[] = [];
const NO_PROMPTS: readonly LocalPrompt[] = [];
const NO_MARKS: readonly import("../../product/state/steerMarks").SteerMark[] = [];
const REVEAL_MS = 2000;
/** Where each thread was left scrolled up, as a row and its distance from the top of the view. */
const scrollMemory = new Map<string, Anchor>();
const Row = memo(TimelineRow);

const turnPromptsCache = new WeakMap<ReadonlyMap<string, number>, MinimapItem[]>();

function isOmittedInternalPrompt(item: ThreadItem): boolean {
  if (item.kind !== "message" || item.role !== "user") return false;
  return (
    isBareCompactPrompt(item.text, item.attachments?.length ?? 0)
    || isCrewWakePrompt(item.text)
  );
}

// The row index survives only a pure assistant-tail edit. Prompt text, failures and decisions stay unchanged.
function cachedTurnPrompts(items: readonly ThreadItem[], index: ReadonlyMap<string, number>): MinimapItem[] {
  const cached = turnPromptsCache.get(index);
  if (cached) return cached;
  const out: MinimapItem[] = [];
  for (const item of items) {
    if (item.kind === "message" && item.role === "user") {
      if (!isOmittedInternalPrompt(item)) {
        out.push({ key: item.key, text: item.text, kind: "you" });
      }
    } else if (item.kind === "notice" && item.tone === "error") out.push({ key: item.key, text: item.text, kind: "failed" });
    else if (item.kind === "approval" && item.approval.state === "pending") {
      out.push({ key: item.key, text: item.approval.summary, kind: "ask" });
    }
  }
  turnPromptsCache.set(index, out);
  return out;
}

/** Shows accepted prompts the log hasn't echoed, at the start of their run. Bare `/compact` prompts are omitted. */
export function withLocalPrompts(
  items: readonly ThreadItem[],
  prompts: readonly LocalPrompt[],
): readonly ThreadItem[] {
  const hasOmitted = items.some(isOmittedInternalPrompt);
  let merged = hasOmitted ? items.filter((item) => !isOmittedInternalPrompt(item)) : items;
  if (prompts.length === 0) return merged;
  for (const prompt of prompts) {
    if (isBareCompactPrompt(prompt.text) || isCrewWakePrompt(prompt.text)) continue;
    const echoed = merged.some(
      (item) => item.kind === "message" && item.role === "user" && item.runId === prompt.runId,
    );
    if (echoed) continue;
    const local: MessageItem = {
      kind: "message",
      key: `local:${prompt.runId}`,
      seq: 0,
      ts: "",
      runId: prompt.runId,
      role: "user",
      text: prompt.text,
      done: true,
    };
    const at = merged.findIndex((item) => item.runId === prompt.runId);
    merged =
      at === -1 ? [...merged, local] : [...merged.slice(0, at), local, ...merged.slice(at)];
  }
  return merged;
}

export function Transcript({
  threadId,
  active,
  activeRunId,
  statusInFooter,
  header,
  footer,
  readUpTo,
  quoteToBot,
  crewRefreshToken,
  onOpenSession,
}: {
  threadId: string;
  /** G11: delegated-bot state token from ThreadView; a change refreshes the Chief completion read. */
  crewRefreshToken?: string;
  active: boolean;
  activeRunId?: string | null;
  /** Rows after this time are new to you, and a line marks where they start. */
  readUpTo?: string | null;
  /** Main Chat draws the run at the live edge. Side chats retain the inline row. */
  statusInFooter?: boolean;
  /** Pinned at the top of the column while the transcript scrolls. */
  header?: ReactNode;
  footer?: ReactNode;
  /** The chosen bot's reply-quote action, passed down as a prop so message rows need no per-row context hook. */
  quoteToBot?: import("./crew/direct/quoteContext").CrewQuoteAction;
  /** Opens the Session panel when the reader clicks Session details on open/unknown delegated work. */
  onOpenSession?: () => void;
}) {
  useClearSelectionOnLeave("transcript");
  const log = useThreadLogs((state) => state.logs[threadId]);
  const stream = useThreadLogs((state) => state.streams[threadId]);
  const prompts = useThreadLogs((state) => state.prompts[threadId]);
  const steerMarks = useSteerMarks((state) => state.marks[threadId]);
  const thread = useWorkspace((state) => state.threads[threadId]);
  const engine = useWorkspace((state) => (thread ? engineById(state.engines.data, thread.engine) : null));
  const logItems = log?.items ?? NO_ITEMS;
  const logRuns = log?.runs ?? NO_RUNS;
  const localItems = useMemo(
    () => withLocalPrompts(logItems, prompts ?? NO_PROMPTS),
    [logItems, prompts],
  );
  const items = useMemo(
    () => withSteerMarks(localItems, steerMarks ?? NO_MARKS),
    [localItems, steerMarks],
  );

  const [buildRows] = useState(createTranscriptRows);
  const hideWorking = Boolean(statusInFooter || thread?.active_run?.state === "awaiting_approval");
  const { entries, indexes: { indexByKey, entryKeys, rowOfItem } } = useMemo(
    () => buildRows(items, logRuns, activeRunId ?? null, hideWorking),
    [buildRows, items, logRuns, activeRunId, hideWorking],
  );
  const skillsByRow = useTurnSkills(threadId, stream?.status === "failed" ? undefined : log?.skillEvents ?? log?.events, entries);
  const firstToolEntryKey = useMemo(() => {
    if (!engine || !isUnmanaged(engine)) return null;
    // Terminal runs emit their own `unmanaged` notice item; never draw a duplicate note.
    if (items.some((item) => item.kind === "notice" && item.key.endsWith(":unmanaged"))) return null;
    return entries.find((entry) => entryHasTool(entry))?.key ?? null;
  }, [engine, items, entries]);
  const run = thread?.id === threadId ? thread.active_run : null;
  // G11: one derived delegated-work status feeds the Chief reply footer; reads the same session
  // record as the Session panel, only on a trusted Chief thread in Crew preview (never a worker/side thread).
  const crewPreview = useCrewFlag();
  const chiefThread = Boolean(crewPreview && isChiefEligibleThread(thread));
  const lastTranscriptMessage = useMemo(() => {
    for (let i = items.length - 1; i >= 0; i -= 1) {
      const item = items[i];
      if (item?.kind === "message") return item;
    }
    return undefined;
  }, [items]);
  const completionToken = useMemo(
    () => [active ? "active" : "idle", activeRunId ?? "", stream?.status ?? "", thread?.active_run?.state ?? "", thread?.lifecycle?.settled_at ?? "", crewRefreshToken ?? "", lastTranscriptMessage?.key ?? "", lastTranscriptMessage?.done === true ? "done" : "pending"].join("|"),
    [active, activeRunId, stream?.status, thread?.active_run?.state, thread?.lifecycle?.settled_at, crewRefreshToken, lastTranscriptMessage?.key, lastTranscriptMessage?.done],
  );
  const completionRead = useThreadSessionView(chiefThread ? threadId : "", completionToken);
  const delegatedWork = useMemo(() => (chiefThread && completionRead.view && completionRead.view.environment?.trusted !== false ? delegatedWorkOf(completionRead.view) : null), [chiefThread, completionRead.view]);
  const chiefRunActive = Boolean(thread?.active_run);
  const lastSilentHandoff = thread?.last_run_silent_handoff === true;
  const replyTarget = useMemo(() => (delegatedWork ? replyFooterTargetOf(items, delegatedWork, chiefRunActive, logRuns, lastSilentHandoff) : null), [items, delegatedWork, chiefRunActive, logRuns, lastSilentHandoff]);
  const replyRowIndex = replyTarget ? rowOfItem.get(replyTarget.itemKey) : undefined;
  const replyEntryKey = replyRowIndex !== undefined ? entries[replyRowIndex]?.key ?? null : null;
  const tools = useMemo(() => (active && run?.id === activeRunId ? liveRunTools(log, run, threadId) : NO_TOOLS), [active, activeRunId, log, run, threadId]);
  const turnPrompts = cachedTurnPrompts(items, indexByKey);

  const [arrivedAt] = useState(() => new Date().toISOString());
  const spoken = useAnnounce(items, arrivedAt);
  const newKey = useMemo(() => firstUnread(items, readUpTo ?? null, arrivedAt), [items, readUpTo, arrivedAt]);
  const newAt = newKey ? rowOfItem.get(newKey) ?? -1 : -1;

  const scroller = useRef<HTMLDivElement>(null);
  const inner = useRef<HTMLDivElement>(null);
  const workerReturn = useWorkerReturn(threadId, scroller);
  const [restore] = useState(() => workerReturn?.anchor ?? scrollMemory.get(threadId) ?? null);
  const pinned = useRef(restore === null);
  const [following, setFollowing] = useState(restore === null);
  const setPinned = useCallback((value: boolean) => {
    pinned.current = value;
    setFollowing(value);
  }, []);
  const unpin = useCallback(() => setPinned(false), [setPinned]);

  const held = useHeldRows(scroller, indexByKey, entryKeys);
  const win = useRowWindow({ threadId, active, entries, scroller, pinned, following, indexByKey, held, restore, onUnpin: unpin });
  const { scrollToIndex, offsetOfRow, onScroll: windowScrolled, restoreAnchor, targeting } = win;

  const revealIntentTargetRef = useRef<HTMLElement | null>(null);
  const wasFollowing = useRef(following);
  useLayoutEffect(() => {
    const jumpMounted = wasFollowing.current && !following;
    wasFollowing.current = following;
    if (!jumpMounted || targeting()) return;
    const element = scroller.current;
    const activeEl = document.activeElement;
    if (element && activeEl instanceof HTMLElement && revealIntentTargetRef.current === activeEl && element.contains(activeEl) && activeEl.matches("button.tcr")) {
      revealToolRow(activeEl);
    }
  }, [following, targeting]);

  const { stickToEnd } = win;
  const entriesNow = useRef(entries);
  const anchorNow = useRef(win.anchor);
  useLayoutEffect(() => {
    entriesNow.current = entries;
    anchorNow.current = win.anchor;
  });
  useEffect(() => {
    scrollMemory.delete(threadId);
    return () => {
      const at = anchorNow.current();
      if (!pinned.current && at) scrollMemory.set(threadId, at);
    };
  }, [threadId]);
  const revealTimer = useRef<ReturnType<typeof setTimeout> | undefined>(undefined);
  const revealedRowRef = useRef<HTMLElement | null>(null);
  const clearRevealed = useCallback(() => {
    clearTimeout(revealTimer.current);
    revealedRowRef.current?.removeAttribute("data-revealed");
    revealedRowRef.current = null;
  }, []);
  const highlightRow = useCallback((row: HTMLElement | null) => {
    clearRevealed();
    if (!row) return;
    row.setAttribute("data-revealed", "true");
    revealedRowRef.current = row;
    revealTimer.current = setTimeout(() => {
      row.removeAttribute("data-revealed");
      if (revealedRowRef.current === row) revealedRowRef.current = null;
    }, REVEAL_MS);
  }, [clearRevealed]);
  useEffect(() => clearRevealed, [clearRevealed]);
  const scrollToMessage = useCallback(
    (messageId: string): boolean => {
      const key = entryForMessage(entriesNow.current, messageId);
      if (!key) return false;
      const at = entriesNow.current.findIndex((entry) => entry.key === key);
      if (at < 0) return false;
      void scrollToIndex(at, "center").then(highlightRow);
      return true;
    },
    [scrollToIndex, highlightRow],
  );
  useEffect(
    () => registerTranscript(threadId, { entries: () => entriesNow.current, root: () => scroller.current, reveal: scrollToIndex, scrollToMessage }),
    [threadId, scrollToIndex, scrollToMessage],
  );
  // "Open the run" asks by the row's place in the list, since a long thread mounts only the rows near the view.
  const scrollToRun = useCallback(
    (runId: string): boolean => {
      const toolAt = rowWhere(entriesNow.current, (item) => item.kind === "tool" && runIdOf(item) === runId);
      const at = toolAt >= 0 ? toolAt : rowWhere(entriesNow.current, (item) => (item.runId ?? item.implicitRunId ?? null) === runId);
      if (at < 0) return false;
      void scrollToIndex(at, "center");
      return true;
    },
    [scrollToIndex],
  );
  useEffect(() => registerTimelineScroll(threadId, scrollToRun), [threadId, scrollToRun]);

  /** Last user toggle of a transcript disclosure (.work-summary / <details>) so ResizeObserver does not jump past its heading. */
  const disclosureToggleAt = useRef(0);

  // Pinned means pinned: expanding content, late fonts and streaming all stay in view, and
  // so does the end when the view itself shrinks, as when the composer grows or a question docks.
  useEffect(() => {
    const element = scroller.current;
    const content = inner.current;
    if (!element || !content || typeof ResizeObserver === "undefined") return;
    const observer = new ResizeObserver(() => {
      layoutChangedAt.current = Date.now();
      if (Date.now() - disclosureToggleAt.current < 400) return;
      if (pinned.current) stickToEnd();
    });
    observer.observe(content);
    observer.observe(element);
    return () => observer.disconnect();
  }, [stickToEnd]);

  // Jumping remounts the last rows. Their actual height may have grown beyond
  // the virtual spacer while the reader was away, even with unchanged items.
  useLayoutEffect(() => {
    if (pinned.current) stickToEnd();
  }, [items, following, stickToEnd]);

  // Only the first block of a newly arrived reply enters. Neither history remounts
  // nor token updates should animate. Skip arrivals while the reader is upthread.
  const seenReply = useRef<string | null>(null);
  useLayoutEffect(() => {
    const latest = items[items.length - 1];
    if (!activeRunId || latest?.kind !== "message" || latest.role !== "assistant"
      || latest.runId !== activeRunId || latest.ts <= arrivedAt || !latest.text || seenReply.current === activeRunId) return;
    seenReply.current = activeRunId;
    if (!pinned.current || document.visibilityState !== "visible") return;
    const replies = inner.current?.querySelectorAll<HTMLElement>(".item-message .msg-assistant");
    const reply = replies?.item(replies.length - 1);
    if (reply?.dataset.messageKey === latest.key) reply.setAttribute("data-enter-reply", "");
  }, [items, activeRunId, arrivedAt]);

  const reveal = useUi((state) => (state.messageReveal?.threadId === threadId ? state.messageReveal : null));
  const clearReveal = useUi((state) => state.clearMessageReveal);
  useEffect(() => {
    if (!reveal || entries.length === 0) return;
    const key = entryForMessage(entries, reveal.messageId);
    const at = key ? indexByKey.get(key) : undefined;
    if (at === undefined) return;
    clearReveal();
    void scrollToIndex(at, "center").then(highlightRow);
  }, [reveal, entries, indexByKey, clearReveal, scrollToIndex, highlightRow]);

  // Only a move up lets go of the end. A scroll event can arrive after the view has shrunk,
  // which leaves the end farther away without anyone having scrolled from it.
  // Rows also change height as they are measured. When the content shrinks under a view that was
  // at the end, the browser clamps the view up by at most that much without anyone having scrolled.
  const lastTop = useRef(0);
  const lastHeight = useRef(0);
  const wasAtEnd = useRef(restore === null);
  /** Last scroll intent (wheel, touch, scroll keys or a scrollbar drag); a layout-caused scroll has none. */
  const userScrollAt = useRef(0);
  /** Last observed resize of the transcript/content (panel/disclosure/composer reflow). */
  const layoutChangedAt = useRef(restore ? Date.now() : 0);
  /** Last click/key action that can change layout (open/close panel, expand a disclosure, Escape). */
  const layoutIntentAt = useRef(restore ? Date.now() : 0);
  const onScroll = () => {
    const element = scroller.current;
    if (!element || !element.clientHeight) return;
    const atEnd = element.scrollHeight - element.scrollTop - element.clientHeight < NEAR_BOTTOM;
    const shrunk = lastHeight.current - element.scrollHeight;
    const clamped = wasAtEnd.current && shrunk > 1 && lastTop.current - element.scrollTop <= shrunk + 1;
    // A jump straight from the end to far above it can arrive as the first scroll event this view has seen, with
    // nothing remembered to compare against; being well away from the end is a move up all the same.
    const farFromEnd = element.scrollHeight - element.scrollTop - element.clientHeight > FAR_FROM_END * element.clientHeight;
    const movedUp = (element.scrollTop < lastTop.current - 1 || farFromEnd) && !clamped;
    const now = Date.now();
    const user = now - userScrollAt.current < 400;
    // Only observed layout activity counts: a plain programmatic scroll (deep link, find,
    // Jump to latest) has no layout change behind it and must behave as before.
    const recentLayout = now - layoutChangedAt.current < 400;
    const clickLayout = now - layoutIntentAt.current < 300;
    const hasAnchor = anchorNow.current() !== null;
    // Opening/closing the side panel, expanding a disclosure or growing the composer can move the
    // virtualized transcript on its own. While the reader is upthread, that move is not a new
    // reading place: keep the recorded row+offset, do not recapture the anchor, and never pin the
    // view just because the reflow landed near the end. A user scroll (wheel/touch/key/pointer) or
    // a deliberate jump away from the end still captures and unpins as before.
    const layoutShift = !pinned.current && !user && !targeting() && hasAnchor && (recentLayout || clickLayout);
    if (layoutShift) {
      restoreAnchor();
      lastTop.current = element.scrollTop;
      lastHeight.current = element.scrollHeight;
      wasAtEnd.current = false;
      windowScrolled();
      return;
    }
    lastTop.current = element.scrollTop;
    lastHeight.current = element.scrollHeight;
    wasAtEnd.current = atEnd;
    if (atEnd) setPinned(true);
    else if (movedUp) setPinned(false);
    windowScrolled();
  };
  const onScrollNow = useRef(onScroll);
  useLayoutEffect(() => {
    onScrollNow.current = onScroll;
  });

  // Real scroll intent: wheel, touch, scroll keys or a scrollbar/track drag (pointerdown on the
  // scroller itself). Clicks elsewhere may change layout (panel, disclosure, bot row), so they mark
  // layout intent instead; a layout reflow then cannot masquerade as a new reading position.
  useEffect(() => {
    const element = scroller.current;
    if (!element) return;
    const markScroll = () => { userScrollAt.current = Date.now(); };
    const markManualScroll = () => { markScroll(); revealIntentTargetRef.current = null; };
    const markLayout = () => { layoutIntentAt.current = Date.now(); };
    const manualScrollKeys = new Set(["PageUp", "PageDown", "Home", "End", " ", "Spacebar"]);
    const arrowKeys = new Set(["ArrowUp", "ArrowDown"]);
    // Controls that open/close a panel or disclosure and reflow the thread; anything outside the
    // transcript column (sidebar, header, side panel) reflows it too. Clicks on ordinary transcript
    // content (a fold, a tool card, a link) are not layout intent and keep the old behaviour.
    const LAYOUT_CONTROL = ".crew-disclosure, .crew-delrow, .crew-g11-reply-action, .crew-bpanel, [aria-label*='Close' i], [aria-label*='Open conversation' i]";
    const isLayoutTarget = (target: EventTarget | null): boolean => {
      if (!(target instanceof Element) || target === element) return false;
      if (target.closest(LAYOUT_CONTROL)) return true;
      return !element.contains(target);
    };
    const onKey = (event: KeyboardEvent) => {
      if (manualScrollKeys.has(event.key)) markManualScroll();
      else if (arrowKeys.has(event.key)) markScroll();
      else if (event.key === "Escape") markLayout();
    };
    const onPointer = (event: Event) => {
      if (event.target === element) markManualScroll();
      else if (isLayoutTarget(event.target)) markLayout();
    };
    const onClick = (event: Event) => {
      if (isLayoutTarget(event.target)) markLayout();
    };
    const DISCLOSURE_TOGGLE = "button.work-summary, details > summary";
    const onDisclosureClick = (event: Event) => {
      const target = event.target;
      if (!(target instanceof Element)) return;
      const trigger = target.closest(DISCLOSURE_TOGGLE);
      if (!trigger) return;
      disclosureToggleAt.current = Date.now();
      const expanding =
        trigger.matches('button.work-summary[aria-expanded="false"]') ||
        (trigger.matches("details > summary") && !trigger.parentElement?.hasAttribute("open"));
      if (expanding && pinned.current) setPinned(false);
    };
    const onFocusIn = (event: FocusEvent) => {
      const target = event.target;
      let visible = false;
      if (target instanceof HTMLElement && target.matches("button.tcr")) {
        try { visible = target.matches(":focus-visible"); } catch { visible = true; }
      }
      revealIntentTargetRef.current = visible ? (target as HTMLElement) : null;
    };
    const onRevealScroll = () => {
      markScroll();
      const activeEl = document.activeElement;
      revealIntentTargetRef.current = activeEl instanceof HTMLElement && element.contains(activeEl) && activeEl.matches("button.tcr") ? activeEl : null;
      onScrollNow.current();
    };
    element.addEventListener("wheel", markManualScroll, { passive: true });
    element.addEventListener("touchstart", markManualScroll, { passive: true });
    element.addEventListener("touchmove", markManualScroll, { passive: true });
    element.addEventListener("focusin", onFocusIn);
    element.addEventListener(TRANSCRIPT_REVEAL_SCROLL_EVENT, onRevealScroll);
    element.addEventListener("click", onDisclosureClick, true);
    document.addEventListener("pointerdown", onPointer, true);
    document.addEventListener("mousedown", onPointer, true);
    document.addEventListener("click", onClick, true);
    document.addEventListener("keydown", onKey, true);
    return () => {
      element.removeEventListener("wheel", markManualScroll);
      element.removeEventListener("touchstart", markManualScroll);
      element.removeEventListener("touchmove", markManualScroll);
      element.removeEventListener("focusin", onFocusIn);
      element.removeEventListener(TRANSCRIPT_REVEAL_SCROLL_EVENT, onRevealScroll);
      element.removeEventListener("click", onDisclosureClick, true);
      document.removeEventListener("pointerdown", onPointer, true);
      document.removeEventListener("mousedown", onPointer, true);
      document.removeEventListener("click", onClick, true);
      document.removeEventListener("keydown", onKey, true);
    };
  }, [setPinned]);

  const jump = () => {
    const element = scroller.current;
    if (!element) return;
    disclosureToggleAt.current = 0;
    revealIntentTargetRef.current = null;
    setPinned(true);
    stickToEnd(true);
  };

  const locate = useCallback(
    (key: string) => {
      const at = rowOfItem.get(key);
      return at === undefined ? null : offsetOfRow(at);
    },
    [rowOfItem, offsetOfRow],
  );
  const goTo = useCallback(
    (key: string) => {
      const at = rowOfItem.get(key);
      if (at !== undefined) void scrollToIndex(at, "start");
    },
    [rowOfItem, scrollToIndex],
  );

  const status = stream?.status ?? "connecting";
  const empty = items.length === 0;

  return (
    <div className="transcript-wrap">
      <div
        ref={scroller}
        className="transcript"
        data-worker-parent={threadId}
        data-following={following ? "true" : "false"}
        onScroll={onScroll}
        tabIndex={0}
        role="log"
        aria-label="Thread messages"
        aria-live="off"
        aria-busy={active || undefined}
      >
        <div ref={inner} className="transcript-inner">
          {header}
          {empty && status === "failed" && stream?.failure ? (
            <ErrorState title="Couldn't load this thread" failure={stream.failure} />
          ) : empty && active ? null : empty && (status === "connecting" || status === "reconnecting") ? (
            <Loading label="Loading messages" rows={3} />
          ) : empty ? (
            <Empty title="No messages yet">
              <p>Describe the task below to start a run.</p>
            </Empty>
          ) : (
            <TimelineThread value={threadId}>
              <ChatSourceLinks threadId={threadId}>
              <ApprovalQueue threadId={threadId} items={items}>
              <PlanCorrectionProvider>
              <OpenStateScope value={threadId}>
              {win.segments.map((segment) => {
                if (segment.kind === "gap") {
                  // Rows out of view: one spacer with the height they would fill.
                  return <div key={`gap:${entries[segment.from]!.key}`} aria-hidden style={{ height: segment.height, flex: "none" }} />;
                }
                const entry = entries[segment.index]!;
                const skills = skillsByRow.get(entry.key);
                return (
                  <Fragment key={entry.key}>
                    {segment.index === newAt ? (
                      <p className="visit-mark" role="separator">
                        New since you were here
                      </p>
                    ) : null}
                    <div ref={win.rowRef} className={`item item-${entry.kind}`} data-entry={entry.key}>
                      {skills?.before && <TurnSkills threadId={threadId} {...skills} />}
                      <ReturningWorkerCall value={!workerReturn?.live && workerReturn?.anchor?.key === entry.key ? workerReturn.callId : null}>
                        <Row entry={entry} live={active} tools={tools} quoteToBot={quoteToBot} />
                      </ReturningWorkerCall>
                      {delegatedWork && replyTarget && entry.key === replyEntryKey ? (
                        <G11ReplyFooter status={delegatedWork} replyKey={replyTarget.itemKey} replyRunId={replyTarget.runId} onOpenSession={onOpenSession} />
                      ) : null}
                      {skills && !skills.before && <TurnSkills threadId={threadId} {...skills} />}
                      {entry.key === firstToolEntryKey && engine ? <UnmanagedFirstAction engine={engine} /> : null}
                    </div>
                  </Fragment>
                );
              })}
              </OpenStateScope>
              </PlanCorrectionProvider>
              </ApprovalQueue>
              </ChatSourceLinks>
            </TimelineThread>
          )}
          {footer}
        </div>
      </div>
      {/* The log above is not live (its rows mount as you scroll); this announces what arrives. */}
      <div className="sr-only" role="status" aria-live="polite" aria-atomic="true">
        {spoken.text ? <span key={spoken.n}>{spoken.text}</span> : null}
      </div>
      <Minimap items={turnPrompts} scroller={scroller} locate={locate} goTo={goTo} revision={win.rev} />
      {!following ? (
        <Button small className="jump" icon={<ArrowDown size={16} aria-hidden />} onClick={jump}>
          Jump to latest
        </Button>
      ) : null}
    </div>
  );
}
