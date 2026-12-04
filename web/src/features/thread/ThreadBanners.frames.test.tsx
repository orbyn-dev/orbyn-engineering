import { render, screen, waitFor, within } from "@testing-library/react";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import { api } from "../../api/client";
import type { AgUiEvent, JsonValue, Thread, WireThreadEvent } from "../../api/types";
import { useThreadLogs } from "../../product/state/threadLogs";
import { applyEvents, emptyLog } from "../../product/timeline/projection";
import { ContextFullBanner, LimitBanner, ThreadErrorBanner } from "./ThreadBanners";

const id = "frame-banners-thread";
const wire = (seq: number, event: AgUiEvent): WireThreadEvent => ({ seq, thread_id: id, run_id: "r", ts: "2026-11-01T00:00:00Z", event });
const base: Thread = {
  id, project_id: "p", title: "Fix login redirect", engine: "claude", model: null, cwd: "/fixture", worktree: null,
  skill_profile: null, scratch: false, active_run: null, last_run_state: "failed", created_at: "", updated_at: "",
  lifecycle: { pinned_at: null, archived_at: null, settled_at: null, snoozed_until: null, unread: false, auto_settle: null,
    position: 0, parent_thread_id: null, relation: null, permission_mode: "supervised", limit: undefined },
};

beforeEach(() => useThreadLogs.setState({ logs: {}, streams: {}, prompts: {} }));
afterEach(() => vi.restoreAllMocks());

it("banners: draws the limit in amber with its actions, a failure with Retry and Dismiss, and the context-full line with Compact now", async () => {
  // Limit: the app words it "Rate limited" with the engine's message, and offers Resume actions (the frame draws Wait and Use Sonnet 5.5).
  const limited: Thread = { ...base, lifecycle: { ...base.lifecycle!, limit: { message: "Claude Code reached its usage limit.", stopped_at: "2026-11-01T00:00:00Z", resets_at: "2100-01-01T00:00:00Z", resume_at: null } } };
  const limit = render(<LimitBanner thread={limited} />);
  const group = screen.getByRole("group", { name: "Limited" });
  expect(within(group).getByRole("status")).toHaveTextContent("Rate limited Claude Code reached its usage limit.");
  expect(within(group).getAllByRole("button").map((button) => button.textContent)).toEqual(["Resume", "Resume at reset", "Snooze until reset"]);
  limit.unmount();

  // Failure: the engine's words, Retry, and a Dismiss icon button.
  useThreadLogs.setState({
    logs: {
      [id]: applyEvents(id, emptyLog, [
        wire(1, { type: "TEXT_MESSAGE_START", messageId: "u1", role: "user" }),
        wire(2, { type: "TEXT_MESSAGE_CONTENT", messageId: "u1", delta: "Find out why login sends people back to /home." }),
        wire(3, { type: "TEXT_MESSAGE_END", messageId: "u1" }),
        wire(9, { type: "RUN_ERROR", message: "Claude Code exited with code 1", code: "engine_failed" }),
      ]),
    },
  });
  const failure = render(<ThreadErrorBanner thread={base} />);
  expect(screen.getByText("Claude Code exited with code 1")).toBeVisible();
  expect(screen.getByRole("button", { name: "Retry" })).toBeEnabled();
  expect(screen.getByRole("button", { name: "Dismiss error" })).toBeEnabled();
  failure.unmount();

  // Context nearly full: the percentage, the sentence and Compact now.
  vi.spyOn(api, "commands").mockResolvedValue([{ name: "compact", description: "Compact the conversation", source: "orbyn" }]);
  const usage: JsonValue = { total_tokens: 9200, context_window: 10000 };
  useThreadLogs.setState({ logs: { [id]: { ...emptyLog, usage } } });
  render(<ContextFullBanner thread={{ ...base, last_run_state: null }} />);
  const banner = await screen.findByRole("status");
  expect(banner).toHaveTextContent("Context is 92% full. Compact to free up space.");
  await waitFor(() => expect(within(banner).getByRole("button", { name: "Compact now" })).toBeVisible());
});
