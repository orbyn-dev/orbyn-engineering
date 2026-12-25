import { render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, describe, expect, it, vi } from "vitest";
import { api, ApiFailure } from "../../../../api/client";
import * as sse from "../../../../api/sse";
import type { DelegatedBotSummary } from "../../../../generated/DelegatedBotSummary";
import { BotSessionPanel } from "../BotSessionPanel";
import { clearBotTranscriptCacheForTest } from "../useBotSessionTranscript";

const ACTIVE_BOT: DelegatedBotSummary = {
  thread_id: "thread-main",
  bot_id: "builder",
  bot_name: "Builder",
  role: "builder",
  face_shape: "hex",
  face_color: "blue",
  state: "executing",
  status_label: "Building app",
  active_task_id: "task-build-1",
  queue_depth: 1,
  worker_thread_id: "worker-t-meta",
};

describe("useBotSessionTranscript metadata error handling", () => {
  afterEach(() => {
    clearBotTranscriptCacheForTest();
    vi.restoreAllMocks();
  });

  it("surfaces worker thread metadata fetch failures and retries on the next task change", async () => {
    const user = userEvent.setup();
    vi.spyOn(sse, "followThread").mockImplementation((_id, handlers) => {
      handlers.onStatus("live");
      return () => undefined;
    });
    const threadSpy = vi
      .spyOn(api, "thread")
      .mockRejectedValueOnce(new ApiFailure("unavailable", "Worker thread unavailable", 503))
      .mockResolvedValueOnce({
        id: "worker-t-meta",
        project_id: "proj-1",
        title: "Builder worker",
        engine: "claude",
        model: "claude-opus-4-6",
        cwd: "/repo",
        worktree: null,
        skill_profile: null,
        scratch: false,
        active_run: null,
        last_run_state: null,
        created_at: "2026-12-23T10:00:00Z",
        updated_at: "2026-12-23T10:00:00Z",
      });

    const { rerender } = render(<BotSessionPanel bot={ACTIVE_BOT} threadId="thread-main" projectId="proj-1" />);
    const panel = screen.getByRole("region", { name: "Builder bot session" });
    await user.click(within(panel).getByRole("button", { name: "Details" }));

    await waitFor(() => {
      expect(panel.querySelector('[data-thread-meta-error="true"]')).toHaveTextContent("Worker thread unavailable");
    });
    expect(threadSpy).toHaveBeenCalledTimes(1);

    rerender(
      <BotSessionPanel
        bot={{ ...ACTIVE_BOT, active_task_id: "task-build-2" }}
        threadId="thread-main"
        projectId="proj-1"
      />,
    );
    await waitFor(() => {
      expect(threadSpy).toHaveBeenCalledTimes(2);
      expect(panel.querySelector('[data-thread-meta-error="true"]')).toBeNull();
    });
  });
});
