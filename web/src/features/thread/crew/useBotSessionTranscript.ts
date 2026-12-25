import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import { followThread, type StreamStatus } from "../../../api/sse";
import type { Thread, WireThreadEvent } from "../../../api/types";
import type { DelegatedBotSummary } from "../../../generated/DelegatedBotSummary";
import { isAbortError, toFailure } from "../../../lib/useAsync";
import { useWorkspace } from "../../../product/state/workspace";
import { applyEvents, emptyLog } from "../../../product/timeline/projection";
import { arrangeTimeline, runningTools, type TimelineEntry } from "../../../product/timeline/timeline";
import type { MessageItem, PlanStep, RunSpan, ThreadItem, ThreadLog, ToolHeartbeat, ToolItem } from "../../../product/timeline/types";
import { refreshNeedsYou } from "../../crew";
import { api } from "../api";
import { latestLivePlan } from "./todos/livePlan";
import { parseWorkerPrompt } from "./drawer/workerPromptFormat";
import {
  isBotActiveState,
  type BotToolCallItem,
} from "./botSessionTypes";

const refreshesApprovals = (event: WireThreadEvent): boolean =>
  event.event.type === "RUN_STARTED"
  || event.event.type === "RUN_FINISHED"
  || event.event.type === "RUN_ERROR"
  || (event.event.type === "ACTIVITY_SNAPSHOT" && event.event.activityType === "approval");

interface OptimisticMessage {
  id: string;
  text: string;
}

export interface BotSessionTranscriptState {
  entries: TimelineEntry[];
  runs: Readonly<Record<string, RunSpan>>;
  runningTools: ToolItem[];
  toolHeartbeat: ToolHeartbeat | null;
  live: boolean;
  loading: boolean;
  fallbackToolCalls: BotToolCallItem[];
  fallbackSummary: string | null;
  fallbackError: string | null;
  streamStatus: StreamStatus | "idle";
  threadMeta: Thread | null;
  threadMetaError: string | null;
  addOptimisticMessage: (text: string) => void;
  /** The worker's latest reported local plan, in source order; empty when none was reported. */
  planSteps: readonly PlanStep[];
  /** The newest assistant text, for an explicit "Quote to Chief" citation. */
  lastAssistantText: string | null;
  /** Distinct runs recorded in this worker's own transcript. */
  turnCount: number;
  /** The transcript's projected items, for outline, tool groups and search. */
  items: readonly ThreadItem[];
  /** Service-attested context and compaction events seen on this worker's thread. */
  evidenceEvents: readonly WireThreadEvent[];
  /** Raw worker prompts keyed by timeline item key, for opt-in "Inspect prompt" disclosure. */
  rawPrompts: Readonly<Record<string, string>>;
}

/** Custom events that explain execution (context assembly and compaction checkpoints). */
const EVIDENCE_EVENTS: ReadonlySet<string> = new Set([
  "crew.wake_suppressed",
  "context.injection",
  "context.compacting",
  "context.compacted",
  "context.compaction_failed",
  "context.compaction_stopped",
  "skill.loaded",
  "skill.partial",
  "skill.unavailable",
  "skill.inventory",
]);
const MAX_EVIDENCE_EVENTS = 240;

export function isEvidenceEvent(wire: WireThreadEvent): boolean {
  const type = wire.event.type;
  if (type === "RUN_STARTED" || type === "RUN_FINISHED" || type === "RUN_ERROR") return true;
  return type === "CUSTOM" && EVIDENCE_EVENTS.has(wire.event.name);
}

const MAX_TRANSCRIPT_CACHE_ENTRIES = 32;
const transcriptCache = new Map<string, ThreadLog>();
const evidenceCache = new Map<string, WireThreadEvent[]>();

function getCachedEvidence(workerThreadId: string): WireThreadEvent[] | undefined {
  const cached = evidenceCache.get(workerThreadId);
  if (cached) {
    evidenceCache.delete(workerThreadId);
    evidenceCache.set(workerThreadId, cached);
  }
  return cached;
}

function setCachedEvidence(workerThreadId: string, events: WireThreadEvent[]): void {
  evidenceCache.delete(workerThreadId);
  evidenceCache.set(workerThreadId, events);
  while (evidenceCache.size > MAX_TRANSCRIPT_CACHE_ENTRIES) {
    const oldest = evidenceCache.keys().next().value;
    if (oldest === undefined) break;
    evidenceCache.delete(oldest);
  }
}

const NO_TOOLS: ToolItem[] = [];
const NO_FALLBACK_TOOLS: BotToolCallItem[] = [];

function getCachedTranscript(workerThreadId: string): ThreadLog | undefined {
  const cached = transcriptCache.get(workerThreadId);
  if (!cached) return undefined;
  transcriptCache.delete(workerThreadId);
  transcriptCache.set(workerThreadId, cached);
  return cached;
}

function setCachedTranscript(workerThreadId: string, log: ThreadLog): void {
  transcriptCache.delete(workerThreadId);
  transcriptCache.set(workerThreadId, log);
  while (transcriptCache.size > MAX_TRANSCRIPT_CACHE_ENTRIES) {
    const oldest = transcriptCache.keys().next().value;
    if (oldest === undefined) break;
    transcriptCache.delete(oldest);
  }
}

/** Clears the module-level bot transcript cache; for unit tests. */
export function clearBotTranscriptCacheForTest(): void {
  transcriptCache.clear();
  evidenceCache.clear();
}

const BOILERPLATE_SUMMARY_RE = /^(?:user:\s*|You are Crew bot\b|<crew-worker-brief\b)/i;

function isGenuineAssistantSummary(
  summary: string,
  items: readonly ThreadItem[],
  hasError: boolean,
): boolean {
  if (BOILERPLATE_SUMMARY_RE.test(summary)) return false;
  const cleaned = parseWorkerPrompt(summary).task;
  if (!cleaned) return false;
  const hasAssistantReply = items.some(
    (item) => item.kind === "message" && item.role !== "user" && item.text.trim().length > 0,
  );
  if (hasError && !hasAssistantReply) {
    const echoesUser = items.some(
      (item) =>
        item.kind === "message" &&
        item.role === "user" &&
        (item.text.trim() === summary || item.text.trim() === cleaned),
    );
    if (echoesUser) return false;
  }
  return true;
}

function normalizeUserText(text: string, botId: string, botName: string): string {
  const trimmed = text.trim();
  const lower = trimmed.toLowerCase();
  for (const token of [botId, botName]) {
    const clean = token.trim().toLowerCase();
    if (!clean) continue;
    const prefix = `@${clean} `;
    if (lower.startsWith(prefix)) {
      return trimmed.slice(prefix.length).trim();
    }
  }
  return trimmed;
}

/**
 * Follows a delegated bot's `worker_thread_id` transcript via `api.thread` + `followThread`
 * with a bounded stale-while-revalidate LRU cache, arranges `TimelineEntry[]` via
 * `arrangeTimeline`, and exposes fallback tool calls, summary, and error telemetry.
 */
export function useBotSessionTranscript(
  bot: DelegatedBotSummary,
  propToolCalls?: readonly BotToolCallItem[],
): BotSessionTranscriptState {
  const workerThreadId = bot.worker_thread_id ?? null;
  const activeState = isBotActiveState(bot.state) ? bot.state : null;
  const activeTaskId = bot.active_task_id ?? null;
  const [log, setLog] = useState<ThreadLog>(() =>
    workerThreadId ? (getCachedTranscript(workerThreadId) ?? emptyLog) : emptyLog,
  );
  const [loading, setLoading] = useState<boolean>(() =>
    Boolean(workerThreadId && !transcriptCache.has(workerThreadId)),
  );
  const [streamStatus, setStreamStatus] = useState<StreamStatus | "idle">("idle");
  const [threadMeta, setThreadMeta] = useState<Thread | null>(null);
  const [threadMetaError, setThreadMetaError] = useState<string | null>(null);
  const [optimistic, setOptimistic] = useState<OptimisticMessage[]>([]);
  const [evidence, setEvidence] = useState<WireThreadEvent[]>(() =>
    workerThreadId ? (getCachedEvidence(workerThreadId) ?? []) : [],
  );
  const evidenceRef = useRef<WireThreadEvent[]>(evidence);
  evidenceRef.current = evidence;
  const lastEvidenceSeqRef = useRef(evidence[evidence.length - 1]?.seq ?? 0);
  const lastSeqRef = useRef(
    workerThreadId ? (transcriptCache.get(workerThreadId)?.lastSeq ?? 0) : 0,
  );
  const metaFetchRef = useRef<{
    workerThreadId: string | null;
    activeState: string | null;
    activeTaskId: string | null;
  }>({ workerThreadId: null, activeState: null, activeTaskId: null });
  const metaAbortRef = useRef<AbortController | null>(null);
  const optimisticCounterRef = useRef(0);

  useEffect(() => {
    setOptimistic([]);
  }, [bot.bot_id]);

  useEffect(() => {
    return () => {
      metaAbortRef.current?.abort();
      metaAbortRef.current = null;
    };
  }, [workerThreadId]);

  useEffect(() => {
    if (!workerThreadId) {
      metaAbortRef.current?.abort();
      metaAbortRef.current = null;
      metaFetchRef.current = { workerThreadId: null, activeState: null, activeTaskId: null };
      setThreadMeta(null);
      setThreadMetaError(null);
      return;
    }

    const prev = metaFetchRef.current;
    const workerChanged = prev.workerThreadId !== workerThreadId;
    const enteredActive = activeState !== null && activeState !== prev.activeState;
    const taskChanged = activeTaskId !== null && activeTaskId !== prev.activeTaskId;
    metaFetchRef.current = { workerThreadId, activeState, activeTaskId };

    if (!workerChanged && !enteredActive && !taskChanged) return;
    if (workerChanged) setThreadMeta(null);
    setThreadMetaError(null);

    metaAbortRef.current?.abort();
    const abort = new AbortController();
    metaAbortRef.current = abort;
    void api
      .thread(workerThreadId, abort.signal)
      .then((thread) => {
        if (!abort.signal.aborted) {
          setThreadMeta(thread);
          setThreadMetaError(null);
        }
      })
      .catch((error: unknown) => {
        if (abort.signal.aborted || isAbortError(error)) return;
        metaFetchRef.current = { workerThreadId: null, activeState: null, activeTaskId: null };
        setThreadMetaError(toFailure(error).message);
      });
  }, [workerThreadId, activeState, activeTaskId]);

  useEffect(() => {
    if (!workerThreadId) {
      lastSeqRef.current = 0;
      lastEvidenceSeqRef.current = 0;
      evidenceRef.current = [];
      setEvidence([]);
      setLog(emptyLog);
      setStreamStatus("idle");
      setLoading(false);
      return;
    }

    const cached = getCachedTranscript(workerThreadId);
    if (cached) {
      lastSeqRef.current = cached.lastSeq;
      setLog(cached);
      setLoading(false);
    } else {
      lastSeqRef.current = 0;
      setLog(emptyLog);
      setLoading(true);
    }
    const cachedEvidence = getCachedEvidence(workerThreadId) ?? [];
    evidenceRef.current = cachedEvidence;
    lastEvidenceSeqRef.current = cachedEvidence[cachedEvidence.length - 1]?.seq ?? 0;
    setEvidence(cachedEvidence);

    const abort = new AbortController();
    let pendingResync = false;

    const stop = followThread(workerThreadId, {
      lastSeq: () => lastSeqRef.current,
      onEvents: (events: WireThreadEvent[]) => {
        if (abort.signal.aborted || events.length === 0) return;
        const previousSeq = lastSeqRef.current;
        const fresh = events.filter((event) => event.seq > previousSeq);
        setLoading(false);
        const replaceFromEmpty = pendingResync;
        pendingResync = false;
        const freshEvidence = events.filter((wire) =>
          wire.thread_id === workerThreadId && isEvidenceEvent(wire) && (!replaceFromEmpty ? wire.seq > lastEvidenceSeqRef.current : true));
        if (freshEvidence.length > 0 || replaceFromEmpty) {
          const baseEvidence = replaceFromEmpty ? [] : evidenceRef.current;
          if (replaceFromEmpty) lastEvidenceSeqRef.current = 0;
          const merged = [...baseEvidence, ...freshEvidence.filter((wire) => wire.seq > lastEvidenceSeqRef.current)]
            .sort((a, b) => a.seq - b.seq)
            .slice(-MAX_EVIDENCE_EVENTS);
          lastEvidenceSeqRef.current = merged[merged.length - 1]?.seq ?? 0;
          evidenceRef.current = merged;
          setCachedEvidence(workerThreadId, merged);
          setEvidence(merged);
        }
        setLog((prev) => {
          const base = replaceFromEmpty ? emptyLog : prev;
          const next = applyEvents(workerThreadId, base, events, null);
          lastSeqRef.current = next.lastSeq;
          setCachedTranscript(workerThreadId, next);
          return next;
        });
        if (fresh.some(refreshesApprovals)) {
          void useWorkspace.getState().refreshApprovals();
          if (
            fresh.some(
              (event) =>
                event.event.type === "ACTIVITY_SNAPSHOT" && event.event.activityType === "approval",
            )
          ) {
            refreshNeedsYou();
          }
        }
      },
      onResync: () => {
        if (abort.signal.aborted) return;
        pendingResync = true;
        lastSeqRef.current = 0;
        lastEvidenceSeqRef.current = 0;
      },
      onStatus: (status) => {
        if (abort.signal.aborted) return;
        setStreamStatus(status);
        if (status === "live" || status === "failed") {
          setLoading(false);
        }
      },
    });

    return () => {
      abort.abort();
      stop();
    };
  }, [workerThreadId]);

  const addOptimisticMessage = useCallback((text: string) => {
    const trimmed = text.trim();
    if (!trimmed) return;
    optimisticCounterRef.current += 1;
    const id = `optimistic-${optimisticCounterRef.current}`;
    setOptimistic((prev) => [...prev, { id, text: trimmed }]);
  }, []);

  const { timelineItems, rawPrompts } = useMemo(() => {
    const out: ThreadItem[] = [];
    const prompts: Record<string, string> = {};
    for (const item of log.items) {
      if (item.kind === "message") {
        if (item.role === "user") {
          const parsed = parseWorkerPrompt(item.text);
          const cleaned = parsed.task || (parsed.rawPrompt ? "Delegated task" : "");
          if (!cleaned && item.done) continue;
          if (parsed.rawPrompt) prompts[item.key] = parsed.rawPrompt;
          out.push(cleaned === item.text ? item : { ...item, text: cleaned });
        } else {
          if (!item.text.trim() && item.done) continue;
          out.push(item);
        }
      } else if (item.kind === "reasoning") {
        if (!item.text.trim()) continue;
        out.push(item);
      } else {
        out.push(item);
      }
    }

    // Deduplicate optimistic user messages using a multiset so repeat identical prompts stay visible until echoed.
    const echoedCounts = new Map<string, number>();
    for (const item of out) {
      if (item.kind === "message" && item.role === "user") {
        const key = normalizeUserText(item.text, bot.bot_id, bot.bot_name);
        echoedCounts.set(key, (echoedCounts.get(key) ?? 0) + 1);
      }
    }
    for (const msg of optimistic) {
      const key = normalizeUserText(msg.text, bot.bot_id, bot.bot_name);
      const remaining = echoedCounts.get(key) ?? 0;
      if (remaining > 0) {
        echoedCounts.set(key, remaining - 1);
      } else {
        const optimisticItem: MessageItem = {
          kind: "message",
          key: msg.id,
          seq: 0,
          ts: "",
          runId: null,
          role: "user",
          text: msg.text,
          done: true,
        };
        out.push(optimisticItem);
      }
    }
    return { timelineItems: out, rawPrompts: prompts };
  }, [log.items, optimistic, bot.bot_id, bot.bot_name]);

  const rawActiveRunId = threadMeta?.active_run?.id ?? null;
  const activeRunId = useMemo(() => {
    if (rawActiveRunId && log.runs[rawActiveRunId]?.endedAt == null) return rawActiveRunId;
    const openRuns = Object.entries(log.runs).filter(([, span]) => span.endedAt === null);
    if (openRuns.length > 0) {
      openRuns.sort(
        (a, b) => (Date.parse(b[1].startedAt) || 0) - (Date.parse(a[1].startedAt) || 0),
      );
      return openRuns[0]![0];
    }
    return null;
  }, [log.runs, rawActiveRunId]);
  const entries = useMemo(
    () => arrangeTimeline(timelineItems, log.runs, activeRunId),
    [timelineItems, log.runs, activeRunId],
  );
  const live = isBotActiveState(bot.state) || activeRunId !== null;
  const activeTools = useMemo(
    () => (live ? runningTools(timelineItems) : NO_TOOLS),
    [live, timelineItems],
  );

  const hasWorkerTools = useMemo(
    () => log.items.some((item) => item.kind === "tool"),
    [log.items],
  );

  const fallbackToolCalls = useMemo(() => {
    if (hasWorkerTools) return NO_FALLBACK_TOOLS;
    if (propToolCalls && propToolCalls.length > 0) return [...propToolCalls];
    if (bot.active_tool_calls && bot.active_tool_calls.length > 0) return [...bot.active_tool_calls];
    return NO_FALLBACK_TOOLS;
  }, [hasWorkerTools, propToolCalls, bot.active_tool_calls]);

  const fallbackSummary = useMemo(() => {
    const summary = bot.last_summary?.trim();
    const lastError = bot.last_error?.trim();
    if (!summary || !isGenuineAssistantSummary(summary, timelineItems, Boolean(lastError))) {
      return null;
    }
    const lastAssistant = [...timelineItems]
      .reverse()
      .find((item): item is MessageItem => item.kind === "message" && item.role !== "user");
    if (lastAssistant && lastAssistant.text.trim() === summary) return null;
    return summary;
  }, [bot.last_summary, bot.last_error, timelineItems]);

  const fallbackError = useMemo(() => {
    const lastError = bot.last_error?.trim();
    if (!lastError) return null;
    const hasSameError = timelineItems.some(
      (item) => item.kind === "notice" && item.tone === "error" && item.text.trim() === lastError,
    );
    return hasSameError ? null : lastError;
  }, [bot.last_error, timelineItems]);

  // The latest reported worker plan is this bot's own to-do list; it is never merged with the
  // Chief's plan or the shared task board. A completed snapshot clears on the next turn.
  const planSteps = useMemo<readonly PlanStep[]>(() => latestLivePlan(log.items), [log.items]);

  const lastAssistantText = useMemo(() => {
    for (let index = timelineItems.length - 1; index >= 0; index -= 1) {
      const item = timelineItems[index];
      if (item?.kind === "message" && item.role !== "user" && item.text.trim().length > 0) {
        return item.text.trim();
      }
    }
    return null;
  }, [timelineItems]);

  const turnCount = useMemo(() => Object.keys(log.runs).length, [log.runs]);

  return {
    entries,
    items: timelineItems,
    evidenceEvents: evidence,
    runs: log.runs,
    runningTools: activeTools,
    toolHeartbeat: live ? log.toolHeartbeat : null,
    live,
    loading,
    fallbackToolCalls,
    fallbackSummary,
    fallbackError,
    streamStatus,
    threadMeta,
    threadMetaError,
    addOptimisticMessage,
    planSteps,
    lastAssistantText,
    turnCount,
    rawPrompts,
  };
}
