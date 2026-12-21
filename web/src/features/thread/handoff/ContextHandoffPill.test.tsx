import { render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, describe, expect, it, vi } from "vitest";
import type { AgUiEvent, WireThreadEvent } from "../../../api/types";
import { applyEvents, emptyLog } from "../../../product/timeline/projection";
import { OpenStateScope } from "../../../ui/openState";
import { ThreadItemView } from "../timeline/items";
import { TimelineThread } from "../timeline/timelineThread";

const wire = (seq: number, event: AgUiEvent): WireThreadEvent => ({
  seq,
  thread_id: "t-handoff",
  run_id: "r-1",
  ts: "2026-11-01T00:00:00Z",
  event,
});

function buildHandoffItem(value: Record<string, unknown>) {
  const log = applyEvents("t-handoff", emptyLog, [
    wire(1, { type: "CUSTOM", name: "context.handoff", value: value as AgUiEvent extends { value: infer V } ? V : never }),
  ]);
  const item = log.items.find((entry) => entry.kind === "context_handoff");
  if (!item) throw new Error("Expected projected context_handoff item");
  return item;
}

function renderPill(item: ReturnType<typeof buildHandoffItem>) {
  return render(
    <OpenStateScope value="t-handoff">
      <TimelineThread value="t-handoff">
        <ThreadItemView item={item} live={false} />
      </TimelineThread>
    </OpenStateScope>,
  );
}

afterEach(() => {
  vi.restoreAllMocks();
});

describe("ContextHandoffPill", () => {
  it("renders a compact collapsed summary and expands on click to show strategy, budget, carried, and omitted items", async () => {
    const user = userEvent.setup();
    const item = buildHandoffItem({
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
          id: "u1",
          kind: "pinned_constraint",
          role: "user",
          seq: 1,
          ts: "2026-11-01T00:00:00Z",
          text: "Never drop migration checks.",
          truncated: false,
        },
        {
          id: "a1",
          kind: "assistant_message",
          role: "assistant",
          seq: 2,
          ts: "2026-11-01T00:00:01Z",
          text: "Updated schema validation.",
          truncated: true,
        },
      ],
      omitted_item_ids: ["item-omit-1", "item-omit-2"],
    });

    renderPill(item);

    const toggle = screen.getByRole("button", {
      name: "Context handoff · Codex → DeepSeek · 14 items carried · 6 omitted · 9.4K tokens",
    });
    expect(toggle).toHaveAttribute("aria-expanded", "false");
    expect(screen.queryByRole("region", { name: "Context handoff inspection" })).toBeNull();

    await user.click(toggle);

    expect(toggle).toHaveAttribute("aria-expanded", "true");
    const panel = screen.getByRole("region", { name: "Context handoff inspection" });
    expect(within(panel).getByText("Delta")).toBeVisible();
    expect(within(panel).getByText("9,400 / 16,000 tokens")).toBeVisible();

    const carriedList = within(panel).getByRole("list", { name: "Carried items" });
    expect(within(carriedList).getByText("Never drop migration checks.")).toBeVisible();
    expect(within(carriedList).getByText("Updated schema validation.")).toBeVisible();
    expect(within(carriedList).getByText("Truncated")).toBeVisible();

    const omittedList = within(panel).getByRole("list", { name: "Omitted item IDs" });
    expect(within(omittedList).getByText("item-omit-1")).toBeVisible();
    expect(within(omittedList).getByText("item-omit-2")).toBeVisible();
  });

  it("handles same-engine overflow rotation gracefully", async () => {
    const user = userEvent.setup();
    const item = buildHandoffItem({
      id: "h-rot",
      strategy: "overflow_rotation",
      source_engine: "codex",
      target_engine: "codex",
      included_count: 3,
      omitted_count: 0,
      estimated_tokens: 16000,
      token_budget: 16000,
      included_items: [],
      omitted_item_ids: [],
    });

    renderPill(item);

    const toggle = screen.getByRole("button", {
      name: "Context handoff · Codex (new session) · 3 items carried · 16K tokens",
    });
    await user.click(toggle);
    expect(screen.getByText("Overflow rotation")).toBeVisible();
    expect(screen.getByText("None omitted.")).toBeVisible();
  });

  it("renders singular item phrasing when counts are 1", async () => {
    const user = userEvent.setup();
    const item = buildHandoffItem({
      id: "h-singular",
      strategy: "full_thread_summary",
      source_engine: "claude",
      target_engine: "codex",
      included_count: 1,
      omitted_count: 1,
      estimated_tokens: 1200,
      token_budget: 16000,
      included_items: [],
      omitted_item_ids: [],
    });

    renderPill(item);
    await user.click(screen.getByRole("button", { name: /Context handoff/ }));
    expect(screen.getByText("1 item carried in this handoff.")).toBeVisible();
    expect(screen.getByText("1 item omitted.")).toBeVisible();
  });

  it("submits 'Pin constraint for handoffs' to POST /api/threads/{id}/handoff-pin with success and error feedback", async () => {
    const user = userEvent.setup();
    const fetchSpy = vi.spyOn(globalThis, "fetch");
    fetchSpy.mockResolvedValueOnce(
      new Response(JSON.stringify({ code: "invalid_input", message: "Service rejected pin." }), {
        status: 400,
        headers: { "Content-Type": "application/json" },
      }),
    );
    fetchSpy.mockResolvedValueOnce(
      new Response(
        JSON.stringify({
          seq: 42,
          thread_id: "t-handoff",
          run_id: null,
          ts: "2026-11-01T00:01:00Z",
          event: { type: "CUSTOM", name: "context.pin", value: { text: "Keep SQLite WAL mode.", pinned_at: "2026-11-01T00:01:00Z" } },
        }),
        { status: 201, headers: { "Content-Type": "application/json" } },
      ),
    );

    const item = buildHandoffItem({
      id: "h-pin",
      strategy: "full_thread_summary",
      source_engine: "claude",
      target_engine: "codex",
      included_count: 2,
      omitted_count: 0,
      estimated_tokens: 2000,
      token_budget: 16000,
      included_items: [],
      omitted_item_ids: [],
    });

    renderPill(item);
    await user.click(screen.getByRole("button", { name: /Context handoff/ }));

    const input = screen.getByRole("textbox", { name: "Pin constraint for handoffs" });
    expect(input).toHaveAttribute("maxLength", "4000");
    const submit = screen.getByRole("button", { name: "Pin constraint" });
    expect(submit).toBeDisabled();

    await user.type(input, "Keep SQLite WAL mode.");
    expect(submit).toBeEnabled();

    await user.click(submit);
    expect(await screen.findByRole("alert")).toHaveTextContent("Service rejected pin.");
    expect(input).toHaveValue("Keep SQLite WAL mode.");

    await user.click(submit);
    await waitFor(() => expect(screen.getByRole("status")).toHaveTextContent("Pinned constraint for future handoffs."));
    expect(input).toHaveValue("");

    expect(fetchSpy).toHaveBeenCalledTimes(2);
    expect(fetchSpy.mock.calls[1]?.[0]).toBe("/api/threads/t-handoff/handoff-pin");
    expect(fetchSpy.mock.calls[1]?.[1]).toMatchObject({
      method: "POST",
      body: JSON.stringify({ text: "Keep SQLite WAL mode." }),
    });
  });
});
