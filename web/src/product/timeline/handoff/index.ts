import type { JsonValue } from "../../../api/types";
import type { ContextHandoffIncludedItem, ContextHandoffTimelineItem } from "../types";

function record(value: JsonValue | undefined): { [key in string]?: JsonValue } | null {
  if (value === undefined) return null;
  return typeof value === "object" && value !== null && !Array.isArray(value) ? value : null;
}

function str(body: { [key in string]?: JsonValue }, key: string): string | null {
  const value = body[key];
  return typeof value === "string" && value.trim().length > 0 ? value.trim() : null;
}

function nonNegInt(body: { [key in string]?: JsonValue }, key: string): number | null {
  const value = body[key];
  return typeof value === "number" && Number.isFinite(value) && value >= 0
    ? Math.trunc(value)
    : null;
}

function parseIncludedItems(raw: JsonValue | undefined): ContextHandoffIncludedItem[] {
  if (!Array.isArray(raw)) return [];
  const items: ContextHandoffIncludedItem[] = [];
  for (let i = 0; i < raw.length; i += 1) {
    const entry = record(raw[i]);
    if (!entry) continue;
    const id = str(entry, "id") ?? `item-${i}`;
    const kind = str(entry, "kind") ?? "item";
    const role = str(entry, "role");
    const seq = typeof entry.seq === "number" && Number.isFinite(entry.seq) ? entry.seq : null;
    const ts = str(entry, "ts");
    const text = typeof entry.text === "string" ? entry.text : "";
    const status = str(entry, "status");
    const truncated = entry.truncated === true;
    items.push({ id, kind, role, seq, ts, text, status, truncated });
  }
  return items;
}

function parseOmittedIds(raw: JsonValue | undefined): string[] {
  if (!Array.isArray(raw)) return [];
  return raw.filter((entry): entry is string => typeof entry === "string" && entry.trim().length > 0);
}

/** Defensively parses a `context.handoff` custom event payload into a `ContextHandoffTimelineItem`. */
export function readContextHandoff(
  value: JsonValue | undefined,
  base: { seq: number; ts: string; runId: string | null },
): ContextHandoffTimelineItem | null {
  const body = record(value);
  if (!body) return null;
  const handoffId = str(body, "id") ?? `seq-${base.seq}`;
  const strategy = str(body, "strategy") ?? "full_thread_summary";
  const includedItems = parseIncludedItems(body.included_items);
  const omittedItemIds = parseOmittedIds(body.omitted_item_ids);
  const includedCount = nonNegInt(body, "included_count") ?? includedItems.length;
  const omittedCount = nonNegInt(body, "omitted_count") ?? omittedItemIds.length;
  const estimatedTokens = nonNegInt(body, "estimated_tokens") ?? 0;
  const tokenBudget = nonNegInt(body, "token_budget") ?? 0;
  const summaryText = str(body, "summary_text");
  return {
    ...base,
    key: `handoff:${handoffId}:${base.seq}`,
    kind: "context_handoff",
    handoffId,
    strategy,
    sourceEngine: str(body, "source_engine"),
    targetEngine: str(body, "target_engine"),
    includedCount,
    omittedCount,
    estimatedTokens,
    tokenBudget,
    includedItems,
    omittedItemIds,
    ...(summaryText ? { summaryText } : {}),
  };
}

const ENGINE_LABELS: Readonly<Record<string, string>> = {
  claude: "Claude",
  codex: "Codex",
  deepseek: "DeepSeek",
  gemini: "Gemini",
  pi: "Pi",
  cursor: "Cursor",
  opencode: "OpenCode",
  kiro: "Kiro",
  fx: "Fx",
};

/** Human-readable label for a wire engine id (handles `engine:variant` suffixes gracefully). */
export function handoffEngineLabel(engine: string): string {
  const trimmed = engine.trim();
  if (!trimmed) return trimmed;
  const base = trimmed.split(":")[0] ?? trimmed;
  const lower = base.toLowerCase();
  if (Object.hasOwn(ENGINE_LABELS, lower)) return ENGINE_LABELS[lower]!;
  return base.slice(0, 1).toUpperCase() + base.slice(1);
}

const STRATEGY_LABELS: Readonly<Record<string, string>> = {
  full_thread_summary: "Full summary",
  delta_since_target_last_seen: "Delta",
  fork_delta_summary: "Fork delta",
  side_chat_context: "Side chat",
  overflow_rotation: "Overflow rotation",
  crew_handoff: "Crew handoff",
};

export function handoffStrategyLabel(strategy: string): string {
  const key = strategy.trim().toLowerCase();
  if (Object.hasOwn(STRATEGY_LABELS, key)) return STRATEGY_LABELS[key]!;
  return strategy.replace(/[_-]+/g, " ").replace(/^\w/, (ch) => ch.toUpperCase());
}

/** Formats token counts compactly for the collapsed divider (e.g. `9400` -> `9.4K tokens`). */
export function formatHandoffTokens(tokens: number): string {
  if (!Number.isFinite(tokens) || tokens <= 0) return "0 tokens";
  if (tokens >= 1000) {
    const thousands = tokens / 1000;
    const formatted = Number.isInteger(thousands)
      ? String(thousands)
      : thousands.toFixed(1).replace(/\.0$/, "");
    return `${formatted}K tokens`;
  }
  return `${Math.round(tokens)} tokens`;
}

/** Builds the collapsed divider summary, e.g. `Context handoff · Codex → DeepSeek · 14 items carried · 6 omitted · 9.4K tokens`. */
export function formatHandoffSummary(item: ContextHandoffTimelineItem): string {
  const parts: string[] = ["Context handoff"];
  const source = item.sourceEngine ? handoffEngineLabel(item.sourceEngine) : null;
  const target = item.targetEngine ? handoffEngineLabel(item.targetEngine) : null;
  if (source && target) {
    parts.push(source === target ? `${target} (new session)` : `${source} → ${target}`);
  } else if (target) {
    parts.push(`→ ${target}`);
  } else if (source) {
    parts.push(`from ${source}`);
  }
  parts.push(`${item.includedCount} ${item.includedCount === 1 ? "item" : "items"} carried`);
  if (item.omittedCount > 0) parts.push(`${item.omittedCount} omitted`);
  parts.push(formatHandoffTokens(item.estimatedTokens));
  return parts.join(" · ");
}
