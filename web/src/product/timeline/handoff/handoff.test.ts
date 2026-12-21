import { describe, expect, it } from "vitest";
import type { AgUiEvent, WireThreadEvent } from "../../../api/types";
import { applyEvents, emptyLog } from "../projection";
import { arrangeTimeline } from "../timeline";

const ev = (seq: number, event: AgUiEvent): WireThreadEvent => ({
  seq,
  thread_id: "t",
  run_id: "r",
  ts: "2026-10-31T10:00:00Z",
  event,
});

describe("context.handoff", () => {
  it("projects CUSTOM context.handoff into a ContextHandoffTimelineItem kept visible across finished turns", () => {
    const log = applyEvents("t", emptyLog, [
      ev(1, { type: "RUN_STARTED", threadId: "t", runId: "r" }),
      ev(2, {
        type: "CUSTOM",
        name: "context.handoff",
        value: {
          id: "h-1",
          strategy: "delta_since_target_last_seen",
          source_engine: "codex",
          target_engine: "deepseek",
          included_count: 14,
          omitted_count: 6,
          estimated_tokens: 9400,
          token_budget: 16000,
          included_items: [
            {
              id: "item-1",
              kind: "pinned_constraint",
              role: "user",
              thread_id: "t",
              run_id: "r",
              seq: 1,
              ts: "2026-10-31T09:59:00Z",
              text: "Keep SQLite migrations forward-only.",
              status: null,
              truncated: false,
            },
          ],
          omitted_item_ids: ["item-2", "item-3"],
        },
      }),
      ev(3, { type: "RUN_FINISHED", threadId: "t", runId: "r", outcome: { type: "success" } }),
    ]);

    const item = log.items.find((entry) => entry.kind === "context_handoff");
    expect(item).toEqual({
      key: "handoff:h-1:2",
      seq: 2,
      ts: "2026-10-31T10:00:00Z",
      runId: "r",
      kind: "context_handoff",
      handoffId: "h-1",
      strategy: "delta_since_target_last_seen",
      sourceEngine: "codex",
      targetEngine: "deepseek",
      includedCount: 14,
      omittedCount: 6,
      estimatedTokens: 9400,
      tokenBudget: 16000,
      includedItems: [
        {
          id: "item-1",
          kind: "pinned_constraint",
          role: "user",
          seq: 1,
          ts: "2026-10-31T09:59:00Z",
          text: "Keep SQLite migrations forward-only.",
          status: null,
          truncated: false,
        },
      ],
      omittedItemIds: ["item-2", "item-3"],
    });
    expect(log.timeline).toContainEqual({
      seq: 2,
      ts: "2026-10-31T10:00:00Z",
      label: "Context handoff",
      detail: "Context handoff · Codex → DeepSeek · 14 items carried · 6 omitted · 9.4K tokens",
      tone: "neutral",
    });

    const entries = arrangeTimeline(log.items, log.runs, null);
    expect(entries.map((entry) => entry.kind)).toContain("context_handoff");
  });

  it("handles same-engine overflow rotation and missing source_engine defensively", () => {
    const log = applyEvents("t", emptyLog, [
      ev(1, {
        type: "CUSTOM",
        name: "context.handoff",
        value: {
          id: "h-rotate",
          strategy: "overflow_rotation",
          source_engine: "codex",
          target_engine: "codex",
          included_count: 1,
          omitted_count: 0,
          estimated_tokens: 16000,
          token_budget: 16000,
          included_items: [],
          omitted_item_ids: [],
        },
      }),
      ev(2, {
        type: "CUSTOM",
        name: "context.handoff",
        value: {
          id: "h-nosrc",
          strategy: "full_thread_summary",
          source_engine: null,
          target_engine: "claude",
          included_items: [{ id: "u1", kind: "user_message", text: "Hello" }],
          omitted_item_ids: ["old-1"],
          estimated_tokens: 512,
          token_budget: 8000,
        },
      }),
    ]);

    expect(log.timeline.map((entry) => entry.detail)).toEqual([
      "Context handoff · Codex (new session) · 1 item carried · 16K tokens",
      "Context handoff · → Claude · 1 item carried · 1 omitted · 512 tokens",
    ]);
  });
});
