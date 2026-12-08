import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import { api } from "../../../api/client";
import { followThread, type StreamStatus } from "../../../api/sse";
import type { ApprovalState, Thread, WireThreadEvent } from "../../../api/types";
import { applyEvents, emptyLog } from "../../../product/timeline/projection";
import type { ThreadItem, ThreadLog, ToolItem } from "../../../product/timeline/types";
import type {
  BotToolCallItem,
  BotTranscriptEntry,
  DelegatedBotSummaryExt,
} from "./botSessionTypes";

interface OptimisticMessage {
  id: string;
  text: string;
}

export interface BotSessionTranscriptState {
  entries: BotTranscriptEntry[];
  streamStatus: StreamStatus | "idle";
  threadMeta: Thread | null;
  addOptimisticMessage: (text: string) => void;
  decideApproval: (approvalId: string, allow: boolean) => Promise<void>;
  decidingApprovalIds: Record<string, boolean>;
  approvalErrors: Record<string, string>;
}

function classifyToolKind(name: string): "read" | "edit" | "run" {
  const lower = name.toLowerCase();
  if (
    lower.includes("edit") ||
    lower.includes("write") ||
    lower.includes("patch") ||
    lower.includes("replace") ||
    lower.includes("create")
  ) {
    return "edit";
  }
  if (
    lower.includes("read") ||
    lower.includes("view") ||
    lower.includes("grep") ||
    lower.includes("glob") ||
    lower.includes("search") ||
    lower.includes("list") ||
    lower.includes("find")
  ) {
    return "read";
  }
  return "run";
}

function formatToolLabel(item: ToolItem): string {
  const kind = classifyToolKind(item.name);
  const verb = kind === "edit" ? "Edit" : kind === "read" ? "Read" : "Run";
  let target = "";
  if (item.args.trim().length > 0) {
    try {
      const parsed = JSON.parse(item.args) as Record<string, unknown>;
      const candidate =
        parsed.path ??
        parsed.file_path ??
        parsed.file ??
        parsed.command ??
        parsed.cmd ??
        parsed.pattern ??
        parsed.query;
      if (typeof candidate === "string" && candidate.trim().length > 0) {
        target = candidate.trim();
      }
    } catch {
      // Partial streaming JSON args; fall back to tool name.
    }
  }
  if (target.length > 0) {
    const compact = target.length > 72 ? `${target.slice(0, 69)}…` : target;
    return `${verb} ${compact}`;
  }
  return item.name || verb;
}

const DELEGATION_PREAMBLE_RE = /^You are Crew bot\b[\s\S]*?\n\s*Task:\s*\n/i;
const BOILERPLATE_SUMMARY_RE = /^(?:user:\s*|You are Crew bot\b)/i;

/** Strips internal Crew delegation boilerplate so user messages show only the delegated task text. */
export function stripDelegationPreamble(text: string): string {
  return text.replace(DELEGATION_PREAMBLE_RE, "").trim();
}

function isGenuineAssistantSummary(
  summary: string,
  entries: readonly BotTranscriptEntry[],
  hasError: boolean,
): boolean {
  if (BOILERPLATE_SUMMARY_RE.test(summary)) return false;
  const cleaned = stripDelegationPreamble(summary);
  if (!cleaned) return false;
  const hasAssistantReply = entries.some(
    (entry) => entry.kind === "message" && entry.role === "assistant" && entry.text.trim().length > 0,
  );
  if (hasError && !hasAssistantReply) {
    const echoesUser = entries.some(
      (entry) =>
        entry.kind === "message" &&
        entry.role === "user" &&
        (entry.text.trim() === summary || entry.text.trim() === cleaned),
    );
    if (echoesUser) return false;
  }
  return true;
}

function mapThreadItems(items: readonly ThreadItem[]): BotTranscriptEntry[] {
  const out: BotTranscriptEntry[] = [];
  for (const item of items) {
    if (item.kind === "message") {
      const isUser = item.role === "user";
      const displayText = isUser ? stripDelegationPreamble(item.text) : item.text;
      const text = displayText.trim();
      if (!text && item.done) continue;
      out.push({
        kind: "message",
        id: item.key,
        role: isUser ? "user" : "assistant",
        text: displayText,
        done: item.done,
      });
    } else if (item.kind === "reasoning") {
      if (!item.text.trim()) continue;
      out.push({
        kind: "reasoning",
        id: item.key,
        text: item.text,
        done: item.done,
      });
    } else if (item.kind === "tool") {
      out.push({
        kind: "tool",
        id: item.callId || item.key,
        toolKind: classifyToolKind(item.name),
        label: formatToolLabel(item),
        running: !item.done,
      });
    } else if (item.kind === "approval") {
      out.push({
        kind: "approval",
        id: item.approval.id,
        approval: item.approval,
      });
    } else if (item.kind === "notice" && item.tone === "error") {
      out.push({
        kind: "error",
        id: item.key,
        text: item.text,
      });
    }
  }
  return out;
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
 * and merges live `active_tool_calls`, `last_summary`, `last_error`, and optimistic direct messages.
 */
export function useBotSessionTranscript(
  bot: DelegatedBotSummaryExt,
  propToolCalls?: readonly BotToolCallItem[],
): BotSessionTranscriptState {
  const workerThreadId = bot.worker_thread_id ?? null;
  const [log, setLog] = useState<ThreadLog>(emptyLog);
  const [streamStatus, setStreamStatus] = useState<StreamStatus | "idle">("idle");
  const [threadMeta, setThreadMeta] = useState<Thread | null>(null);
  const [optimistic, setOptimistic] = useState<OptimisticMessage[]>([]);
  const [decidingApprovalIds, setDecidingApprovalIds] = useState<Record<string, boolean>>({});
  const [decidedApprovals, setDecidedApprovals] = useState<Record<string, ApprovalState>>({});
  const [approvalErrors, setApprovalErrors] = useState<Record<string, string>>({});
  const lastSeqRef = useRef(0);
  const optimisticCounterRef = useRef(0);

  useEffect(() => {
    setOptimistic([]);
    setDecidingApprovalIds({});
    setDecidedApprovals({});
    setApprovalErrors({});
  }, [bot.bot_id]);

  useEffect(() => {
    lastSeqRef.current = 0;
    setLog(emptyLog);
    setThreadMeta(null);

    if (!workerThreadId) {
      setStreamStatus("idle");
      return;
    }

    const abort = new AbortController();
    void api
      .thread(workerThreadId, abort.signal)
      .then((thread) => {
        if (!abort.signal.aborted) setThreadMeta(thread);
      })
      .catch(() => undefined);

    const stop = followThread(workerThreadId, {
      lastSeq: () => lastSeqRef.current,
      onEvents: (events: WireThreadEvent[]) => {
        if (abort.signal.aborted || events.length === 0) return;
        setLog((prev) => {
          const next = applyEvents(workerThreadId, prev, events, null);
          lastSeqRef.current = next.lastSeq;
          return next;
        });
      },
      onResync: () => {
        if (abort.signal.aborted) return;
        lastSeqRef.current = 0;
        setLog(emptyLog);
      },
      onStatus: (status) => {
        if (!abort.signal.aborted) setStreamStatus(status);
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

  const decideApproval = useCallback(async (approvalId: string, allow: boolean) => {
    setDecidingApprovalIds((prev) => ({ ...prev, [approvalId]: true }));
    setApprovalErrors((prev) => {
      if (!(approvalId in prev)) return prev;
      const next = { ...prev };
      delete next[approvalId];
      return next;
    });
    try {
      const receipt = await api.decideApproval(approvalId, allow, false);
      const nextState: ApprovalState = receipt?.state ?? (allow ? "allowed" : "denied");
      setDecidedApprovals((prev) => ({ ...prev, [approvalId]: nextState }));
    } catch (caught) {
      const message =
        caught instanceof Error && caught.message.trim().length > 0
          ? caught.message
          : "Could not record approval decision.";
      setApprovalErrors((prev) => ({ ...prev, [approvalId]: message }));
    } finally {
      setDecidingApprovalIds((prev) => {
        const next = { ...prev };
        delete next[approvalId];
        return next;
      });
    }
  }, []);

  const entries = useMemo(() => {
    const mapped = mapThreadItems(log.items).map((entry) => {
      if (entry.kind === "approval" && entry.approval.state === "pending") {
        const decidedState = decidedApprovals[entry.approval.id];
        if (decidedState) {
          return {
            ...entry,
            approval: { ...entry.approval, state: decidedState },
          };
        }
      }
      return entry;
    });

    // Deduplicate optimistic user messages using a multiset so repeat identical prompts stay visible until echoed.
    const echoedCounts = new Map<string, number>();
    for (const entry of mapped) {
      if (entry.kind === "message" && entry.role === "user") {
        const key = normalizeUserText(entry.text, bot.bot_id, bot.bot_name);
        echoedCounts.set(key, (echoedCounts.get(key) ?? 0) + 1);
      }
    }
    for (const msg of optimistic) {
      const key = normalizeUserText(msg.text, bot.bot_id, bot.bot_name);
      const remaining = echoedCounts.get(key) ?? 0;
      if (remaining > 0) {
        echoedCounts.set(key, remaining - 1);
      } else {
        mapped.push({
          kind: "message",
          id: msg.id,
          role: "user",
          text: msg.text,
          done: true,
          optimistic: true,
        });
      }
    }

    // Merge active tool calls from props or additive bot summary telemetry.
    const extraCalls =
      propToolCalls && propToolCalls.length > 0
        ? propToolCalls
        : bot.active_tool_calls && bot.active_tool_calls.length > 0
          ? bot.active_tool_calls
          : [];
    const seenToolIds = new Set(
      mapped
        .filter((entry): entry is Extract<BotTranscriptEntry, { kind: "tool" }> => entry.kind === "tool")
        .map((entry) => entry.id),
    );
    for (const call of extraCalls) {
      if (!seenToolIds.has(call.id)) {
        mapped.push({
          kind: "tool",
          id: call.id,
          toolKind: call.kind,
          label: call.label,
          running: Boolean(call.running),
        });
      }
    }

    // Include last_summary only when it contains genuine assistant output (not user boilerplate)
    // and is not already shown as the latest assistant message.
    const summary = bot.last_summary?.trim();
    const lastError = bot.last_error?.trim();
    if (summary && isGenuineAssistantSummary(summary, mapped, Boolean(lastError))) {
      const lastAssistant = [...mapped]
        .reverse()
        .find(
          (entry): entry is Extract<BotTranscriptEntry, { kind: "message" }> =>
            entry.kind === "message" && entry.role === "assistant",
        );
      if (!lastAssistant || lastAssistant.text.trim() !== summary) {
        mapped.push({
          kind: "summary",
          id: `summary-${bot.bot_id}`,
          text: summary,
        });
      }
    }

    // Include last_error when present and not already shown as the latest error notice.
    if (lastError) {
      const hasSameError = mapped.some(
        (entry) => entry.kind === "error" && entry.text.trim() === lastError,
      );
      if (!hasSameError) {
        mapped.push({
          kind: "error",
          id: `error-${bot.bot_id}`,
          text: lastError,
        });
      }
    }

    return mapped;
  }, [
    log.items,
    decidedApprovals,
    optimistic,
    propToolCalls,
    bot.active_tool_calls,
    bot.last_summary,
    bot.last_error,
    bot.bot_id,
    bot.bot_name,
  ]);

  return {
    entries,
    streamStatus,
    threadMeta,
    addOptimisticMessage,
    decideApproval,
    decidingApprovalIds,
    approvalErrors,
  };
}
