import { render, screen, waitFor, within } from "@testing-library/react";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import type { Thread } from "../../../api/types";
import { emptyLog } from "../../../product/timeline/projection";
import { useThreadLogs } from "../../../product/state/threadLogs";
import { useWorkspace } from "../../../product/state/workspace";
import { api } from "../api";
import { CompactOffer, ContextMeter } from "./ComposerExtras";

const ID = "ctx-frame-thread";
const thread: Thread = {
  id: ID, project_id: "ctx-frame-project", title: "Fix login redirect", engine: "claude", model: null, cwd: "/repo", worktree: null,
  skill_profile: null, active_run: null, last_run_state: null, created_at: "", updated_at: "", scratch: false,
};
const compact = { name: "compact", description: "Compact the conversation", source: "orbyn" };

beforeEach(() => {
  useWorkspace.setState({ threads: { [ID]: thread } });
  useThreadLogs.setState({
    logs: { [ID]: { ...emptyLog, usage: { total_tokens: 172_000, context_window: 200_000 } } },
    streams: {},
    prompts: {},
  });
  vi.spyOn(api, "commands").mockResolvedValue([compact]);
  vi.spyOn(api, "threadUsage").mockResolvedValue(null);
  vi.spyOn(api, "thread").mockResolvedValue(thread);
});
afterEach(() => {
  vi.restoreAllMocks();
  useThreadLogs.setState({ logs: {}, streams: {}, prompts: {} });
});

it("x-chat-context: the composer ring names 86% used and offers /compact, beside the expired-cache Compact offer", async () => {
  const old = [{ ts: new Date(Date.now() - 10 * 60_000).toISOString() }];
  render(
    <>
      <CompactOffer threadId={ID} engine="claude" active={false} items={old} />
      <ContextMeter threadId={ID} disabled={false} />
    </>,
  );
  const status = await screen.findByRole("status");
  expect(status).toHaveTextContent("This thread's prompt cache has expired. Compact it before the next turn?");
  expect(within(status).getByRole("button", { name: "Compact" })).toBeEnabled();
  expect(within(status).getByRole("button", { name: "Dismiss compact offer" })).toBeEnabled();

  const ring = await screen.findByRole("button", { name: /Context 86% used, 172k of 200k tokens/ });
  expect(ring).toHaveTextContent("86%");
  expect(ring).toBeEnabled();
  await waitFor(() => expect(api.commands).toHaveBeenCalled());
  // The app draws no threshold line, "Compact now" or "Not now" for a nearly full window.
  expect(screen.queryByRole("button", { name: "Compact now" })).toBeNull();
  expect(screen.queryByRole("button", { name: "Not now" })).toBeNull();
});
