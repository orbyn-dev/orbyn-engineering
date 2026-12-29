import { render, screen, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, describe, expect, it, vi } from "vitest";
import { api } from "../../../../api/client";
import * as sse from "../../../../api/sse";
import type { Thread } from "../../../../api/types";
import type { DelegatedBotSummary } from "../../../../generated/DelegatedBotSummary";
import * as crewFeature from "../../../crew";
import { BotSessionPanel } from "../BotSessionPanel";
import { clearBotTranscriptCacheForTest } from "../useBotSessionTranscript";

const BOT: DelegatedBotSummary = {
  thread_id: "thread-main", bot_id: "builder", bot_name: "Builder", role: "builder",
  face_shape: "hex", face_color: "blue", state: "executing", status_label: "Building app",
  active_task_id: "task-1", worker_thread_id: "worker-t-1", queue_depth: 0,
};

function stubWorkerMeta(engine: string | null) {
  vi.spyOn(api, "thread").mockResolvedValue({
    id: "worker-t-1", project_id: "proj-1", title: "Builder", engine: engine ?? "", model: null,
    cwd: "/tmp/wt", worktree: null, skill_profile: null, scratch: false, active_run: null,
    last_run_state: null, created_at: "2026-12-16T09:00:00Z", updated_at: "2026-12-16T09:00:00Z",
  } as Thread);
  vi.spyOn(sse, "followThread").mockReturnValue(() => undefined);
}

describe("UX-171 BotSessionPanel configured default vs recorded engine", () => {
  afterEach(() => { clearBotTranscriptCacheForTest(); vi.restoreAllMocks(); });

  it("distinguishes configured default from recorded engine across changed, matching, and unavailable cases", async () => {
    const user = userEvent.setup();
    const prevProjects = crewFeature.useCrewProfiles.getState().projects;
    const role = (provider: "Codex" | "Claude SDK", model: string) => ({
      id: "builder", name: "Builder", role: "build" as const, faceStyle: "mochi" as const,
      responsibility: "Builds", provider, model, effort: "High" as const, isolatedWorktree: true, enabled: true,
    });
    crewFeature.useCrewProfiles.setState((state) => ({
      projects: {
        ...state.projects,
        "proj-changed": { ...state.getProjectProfile("proj-changed"), useGlobalDefaults: false, roles: [role("Codex", "gpt-5.2-codex")] },
        "proj-match": { ...state.getProjectProfile("proj-match"), useGlobalDefaults: false, roles: [role("Claude SDK", crewFeature.DEFAULT_CREW_MODEL)] },
        "proj-unavail": { ...state.getProjectProfile("proj-unavail"), useGlobalDefaults: false, roles: [] },
      },
    }));
    stubWorkerMeta("claude");

    try {
      const { container, rerender } = render(<BotSessionPanel bot={BOT} threadId="thread-main" projectId="proj-changed" />);
      const panel = screen.getByRole("region", { name: "Builder bot session" });
      await screen.findByText(/Recorded engine: claude/);
      expect(container.querySelector(".crew-dmeta-summary")).toHaveTextContent("Configured default: gpt-5.2-codex · Recorded engine: claude");
      await user.click(within(panel).getByRole("button", { name: "Details" }));
      expect(within(panel).getByText("Configured default").parentElement).toHaveTextContent("gpt-5.2-codex · Codex");
      expect(within(panel).getByText("Recorded engine").parentElement).toHaveTextContent("claude");

      rerender(<BotSessionPanel bot={BOT} threadId="thread-main" projectId="proj-match" />);
      expect(container.querySelector(".crew-dmeta-summary")).toHaveTextContent("Configured default: Claude SDK · Recorded engine: claude");
      expect(within(panel).getByText("Configured default").parentElement).toHaveTextContent("Default · Claude SDK");
      expect(within(panel).getByText("Recorded engine").parentElement).toHaveTextContent("claude");

      clearBotTranscriptCacheForTest();
      stubWorkerMeta(null);
      rerender(<BotSessionPanel bot={{ ...BOT, worker_thread_id: undefined }} threadId="thread-main" projectId="proj-unavail" />);
      expect(container.querySelector(".crew-dmeta-summary")).toHaveTextContent("Configured default: Unavailable");
      expect(within(panel).getByText("Configured default").parentElement).toHaveTextContent("Unavailable");
      expect(within(panel).getByText("Recorded engine").parentElement).toHaveTextContent("Unavailable");
    } finally {
      crewFeature.useCrewProfiles.setState({ projects: prevProjects });
    }
  });
});
