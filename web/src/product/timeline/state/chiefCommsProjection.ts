import type { JsonValue, WireThreadEvent } from "../../../api/types";
import type { ChiefCommsDowngradeReason } from "../../../generated/ChiefCommsDowngradeReason";
import type { ChiefCommsMode } from "../../../generated/ChiefCommsMode";
import type { ChiefMessageKind } from "../../../generated/ChiefMessageKind";
import type { ChiefInternalTextItem, ChiefMessageMeta, TimelineEntry } from "../types";
import { mutableInternalWork, mutableRuns, patch, put, type Fold } from "./projectionState";

const COMMS_MODES = new Set<string>(["standard", "tool_only"]);
const MESSAGE_KINDS = new Set<string>(["update", "question", "final", "fallback"]);
const DOWNGRADE_REASONS = new Set<string>(["engine_without_mcp", "mcp_bridge_unavailable", "not_team_chief_thread"]);
const DEFAULT_EMPTY_NOTICE = "Chief finished without posting an update. Open Activity to inspect.";

const record = (value: JsonValue | undefined): { [key in string]?: JsonValue } | null =>
  typeof value === "object" && value !== null && !Array.isArray(value) ? value : null;

const nonEmpty = (value: JsonValue | undefined): string | null =>
  typeof value === "string" && value.trim().length > 0 ? value.trim() : null;

const stringList = (value: JsonValue | undefined): string[] =>
  Array.isArray(value) ? value.flatMap((entry) => { const s = nonEmpty(entry); return s ? [s] : []; }) : [];

function readChiefMessage(value: JsonValue | undefined): { messageId: string; runId: string | null; meta: ChiefMessageMeta } | null {
  const body = record(value);
  const messageId = nonEmpty(body?.messageId);
  const kind = nonEmpty(body?.kind);
  if (!body || !messageId || !kind || !MESSAGE_KINDS.has(kind)) return null;
  const headline = nonEmpty(body.headline) ?? undefined;
  const fallbackReason = nonEmpty(body.fallbackReason) ?? undefined;
  const callIndex = typeof body.callIndex === "number" && Number.isFinite(body.callIndex) && body.callIndex >= 0
    ? Math.floor(body.callIndex) : 0;
  return {
    messageId,
    runId: nonEmpty(body.runId),
    meta: {
      kind: kind as ChiefMessageKind,
      ...(headline ? { headline } : {}),
      workerRefs: stringList(body.workerRefs),
      ...(fallbackReason ? { fallbackReason } : {}),
      callIndex,
    },
  };
}

type LogTimeline = (label: string, detail: string | null, tone?: TimelineEntry["tone"], call?: string) => void;

/**
 * Handles all 5 service-attested Quiet Chief custom events (`crew.chief_comms_mode`,
 * `crew.chief_message`, `chief.internal_text`, `crew.chief_silent_handoff`,
 * `crew.chief_empty_notice`). Returns true when the custom event name was handled.
 */
export function applyChiefCommsEvent(
  fold: Fold,
  wire: WireThreadEvent,
  effectiveRunId: string | null,
  base: { seq: number; ts: string; runId: string | null; implicitRunId?: string },
  log: LogTimeline,
): boolean {
  if (wire.event.type !== "CUSTOM") return false;
  const { name, value } = wire.event;

  if (name === "crew.chief_comms_mode") {
    const body = record(value);
    const mode = nonEmpty(body?.mode);
    if (!body || !mode || !COMMS_MODES.has(mode)) return true;
    const requestedRaw = nonEmpty(body.requestedMode);
    const requestedMode = (requestedRaw && COMMS_MODES.has(requestedRaw) ? requestedRaw : mode) as ChiefCommsMode;
    const downgradeRaw = nonEmpty(body.downgradeReason);
    const downgradeReason = downgradeRaw && DOWNGRADE_REASONS.has(downgradeRaw)
      ? (downgradeRaw as ChiefCommsDowngradeReason) : undefined;
    const targetRunId = wire.run_id ?? nonEmpty(body.runId) ?? effectiveRunId;
    if (!targetRunId || fold.runs[targetRunId]?.endedAt != null) return true;
    const runs = mutableRuns(fold);
    const prev = runs[targetRunId];
    runs[targetRunId] = {
      ...prev,
      startedAt: prev?.startedAt ?? wire.ts,
      endedAt: prev?.endedAt ?? null,
      outcome: prev?.outcome ?? null,
      chiefCommsMode: mode as ChiefCommsMode,
      chiefCommsRequested: requestedMode,
      ...(downgradeReason ? { chiefCommsDowngradeReason: downgradeReason } : {}),
    };
    log("Chief communication mode", mode === "tool_only" ? "Comms only" : downgradeReason ? "Standard (downgraded)" : "Standard");
    return true;
  }

  if (name === "crew.chief_message") {
    const parsed = readChiefMessage(value);
    if (!parsed) return true;
    const targetRunId = wire.run_id ?? parsed.runId ?? effectiveRunId ?? "";
    const msgKey = `msg:${targetRunId}:${parsed.messageId}`;
    const unattributedKey = `msg::${parsed.messageId}`;
    if (fold.index.has(msgKey)) {
      patch(fold, msgKey, "message", (item) => ({ ...item, chiefMessage: parsed.meta }));
    } else if (effectiveRunId === null && fold.index.has(unattributedKey)) {
      patch(fold, unattributedKey, "message", (item) => ({ ...item, chiefMessage: parsed.meta }));
    } else {
      fold.pendingChiefMessages.set(msgKey, parsed.meta);
      if (effectiveRunId === null && targetRunId !== "") fold.pendingChiefMessages.set(unattributedKey, parsed.meta);
    }
    return true;
  }

  if (name === "chief.internal_text") {
    const body = record(value);
    const internalMessageId = nonEmpty(body?.internalMessageId);
    if (!body || !internalMessageId || typeof body.text !== "string") return true;
    const targetRunId = wire.run_id ?? nonEmpty(body.runId) ?? effectiveRunId;
    const runKey = targetRunId ?? "";
    const work = mutableInternalWork(fold);
    const list: ChiefInternalTextItem[] = work[runKey] ? [...work[runKey]!] : [];
    const at = list.findIndex((entry) => entry.internalMessageId === internalMessageId);
    const done = body.done === true;
    const truncated = body.truncated === true;
    if (at >= 0) {
      const prev = list[at]!;
      list[at] = {
        ...prev,
        text: prev.text + body.text,
        done: prev.done || done,
        ...(prev.truncated || truncated ? { truncated: true } : {}),
      };
    } else {
      list.push({
        key: `internal:${runKey}:${internalMessageId}`,
        seq: wire.seq,
        ts: wire.ts,
        runId: targetRunId,
        internalMessageId,
        text: body.text,
        done,
        ...(truncated ? { truncated: true } : {}),
      });
    }
    work[runKey] = list;
    return true;
  }

  if (name === "crew.chief_silent_handoff") {
    const body = record(value);
    const targetRunId = wire.run_id ?? nonEmpty(body?.runId) ?? effectiveRunId;
    const delegatedBots = stringList(body?.delegatedBots);
    if (targetRunId && fold.runs[targetRunId]?.endedAt == null) {
      const runs = mutableRuns(fold);
      const prev = runs[targetRunId];
      runs[targetRunId] = {
        ...prev,
        startedAt: prev?.startedAt ?? wire.ts,
        endedAt: prev?.endedAt ?? null,
        outcome: prev?.outcome ?? null,
        chiefSilentHandoff: true,
      };
    }
    log("Chief silent handoff", delegatedBots.length > 0 ? delegatedBots.join(", ") : null);
    return true;
  }

  if (name === "crew.chief_empty_notice") {
    const body = record(value);
    const text = nonEmpty(body?.message) ?? DEFAULT_EMPTY_NOTICE;
    const targetRunId = wire.run_id ?? nonEmpty(body?.runId) ?? effectiveRunId;
    put(fold, {
      ...base,
      runId: wire.run_id,
      ...(wire.run_id === null && targetRunId ? { implicitRunId: targetRunId } : {}),
      key: `notice:${wire.seq}`,
      kind: "notice",
      tone: "warn",
      text,
      code: "crew.chief_empty_notice",
    });
    log("Chief finished without posting an update", text, "attention");
    return true;
  }

  return false;
}

/** Consumes any `crew.chief_message` metadata buffered right before `TEXT_MESSAGE_START`. */
export function takePendingChiefMessage(fold: Fold, scopedKey: string, messageId: string): ChiefMessageMeta | undefined {
  const fallbackKey = `msg::${messageId}`;
  const direct = fold.pendingChiefMessages.get(scopedKey);
  if (direct) {
    fold.pendingChiefMessages.delete(scopedKey);
    fold.pendingChiefMessages.delete(fallbackKey);
    return direct;
  }
  const fallback = fold.pendingChiefMessages.get(fallbackKey);
  if (fallback) fold.pendingChiefMessages.delete(fallbackKey);
  return fallback;
}

/** Rebuilds fork `openRunId` and unattached `crew.chief_message` metadata when folding incrementally without `LogMeta`. */
export function seedChiefCommsMeta(fold: Fold, events: readonly WireThreadEvent[]): void {
  let openRunId: string | null = null;
  for (let i = 0; i < events.length; i += 1) {
    const wire = events[i]!;
    const ev = wire.event;
    if (ev.type === "RUN_STARTED") {
      openRunId = wire.run_id === null && ev.runId ? ev.runId : null;
    } else if (ev.type === "RUN_FINISHED" || ev.type === "RUN_ERROR") {
      openRunId = null;
    }
    if (ev.type === "CUSTOM" && ev.name === "crew.chief_message") {
      const parsed = readChiefMessage(ev.value);
      if (!parsed) continue;
      const effectiveRunId = wire.run_id ?? openRunId;
      const targetRunId = wire.run_id ?? parsed.runId ?? effectiveRunId ?? "";
      const msgKey = `msg:${targetRunId}:${parsed.messageId}`;
      const unattributedKey = `msg::${parsed.messageId}`;
      if (!fold.index.has(msgKey) && !(effectiveRunId === null && fold.index.has(unattributedKey))) {
        fold.pendingChiefMessages.set(msgKey, parsed.meta);
        if (effectiveRunId === null && targetRunId !== "") fold.pendingChiefMessages.set(unattributedKey, parsed.meta);
      }
    }
  }
  fold.openRunId = openRunId;
}
