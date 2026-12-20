import { readFileSync } from "node:fs";
import { join } from "node:path";
import { act, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { describe, expect, it, vi } from "vitest";
import { api } from "../../api/client";
import type { EngineStatus, Project, Run, Thread } from "../../api/types";
import { useConnection } from "../../product/state/connection";
import { useThreadLogs } from "../../product/state/threadLogs";
import { useUi } from "../../product/state/ui";
import { useWorkspace } from "../../product/state/workspace";
import { emptyLog } from "../../product/timeline/projection";
import { installMockFetch } from "../../test-support";
import { wire } from "../../wire.test-support";
import * as crewFeature from "../crew";
import { ThreadView } from "./ThreadView";

const project: Project = {
  id: "p-site",
  name: "Site",
  path: "/repo/site",
  trusted: true,
  is_git: true,
  created_at: "2026-12-06T10:00:00Z",
  managed: false,
  scratch: false,
};

const claudeEngine = {
  id: "claude",
  name: "Claude Code",
  tier: "managed",
  installed: true,
  auth: "logged_in",
  capabilities: {
    managed: true,
    approvals: true,
    permission_modes: ["supervised", "auto_edits", "auto", "full_access"],
    skill_delivery: [],
    streaming: true,
    resume: true,
    mcp: true,
    sandbox: true,
    goal_control: false,
    decline_feedback: true,
  },
} as unknown as EngineStatus;

function makeThread(patch: Partial<Thread> = {}): Thread {
  return {
    id: "t-empty",
    project_id: "p-site",
    title: "New thread",
    engine: "claude",
    model: null,
    cwd: "/repo/site",
    worktree: null,
    skill_profile: null,
    active_run: null,
    last_run_state: null,
    scratch: false,
    created_at: "2026-12-06T10:00:00Z",
    updated_at: "2026-12-06T10:00:00Z",
    lifecycle: {
      pinned_at: null,
      archived_at: null,
      settled_at: null,
      snoozed_until: null,
      unread: false,
      auto_settle: null,
      position: 0,
      parent_thread_id: null,
      relation: null,
      permission_mode: "supervised",
    },
    ...patch,
  };
}

function setupThreadView(thread: Thread = makeThread()) {
  installMockFetch();
  useThreadLogs.setState({ streams: { [thread.id]: { status: "live", failure: null } } });
  vi.spyOn(api, "thread").mockResolvedValue(thread);
  useWorkspace.setState({
    threads: { [thread.id]: thread },
    projects: { data: [project], loading: false, error: null },
    engines: { data: [claudeEngine], loading: false, error: null },
  });
  return render(<ThreadView id={thread.id} />);
}

describe("x-chat-suggest empty-thread starter prompts", () => {
  it("renders the Suggestions group with all 4 starter prompt chips on an empty live ThreadView", async () => {
    setupThreadView();

    const suggestions = await screen.findByRole("group", { name: "Suggestions" });
    expect(suggestions).toBeVisible();
    expect(within(suggestions).getAllByRole("button").map((button) => button.textContent)).toEqual([
      "Fix a failing test",
      "Review an open pull request",
      "Explain this codebase",
      "Use a skill",
    ]);
  });

  it("populates the draft, focuses the textarea, hides suggestions, and sends nothing when clicking Fix a failing test", async () => {
    const user = userEvent.setup();
    const startRun = vi.spyOn(api, "startRun");
    const enqueue = vi.spyOn(api, "enqueue");
    setupThreadView();

    const suggestions = await screen.findByRole("group", { name: "Suggestions" });
    await user.click(within(suggestions).getByRole("button", { name: "Fix a failing test" }));

    const field = screen.getByRole("textbox", { name: "Message New thread" });
    expect(useUi.getState().drafts["t-empty"]).toBe("Find and fix a failing test.");
    expect(field).toHaveValue("Find and fix a failing test.");
    expect(field).toHaveFocus();
    expect(screen.queryByRole("group", { name: "Suggestions" })).toBeNull();
    expect(startRun).not.toHaveBeenCalled();
    expect(enqueue).not.toHaveBeenCalled();
    expect(wire().filter((call) => call.method === "POST" && (call.path.includes("/runs") || call.path.includes("/queue")))).toEqual([]);
  });

  it("populates '$' and focuses the textarea without sending when clicking Use a skill", async () => {
    const user = userEvent.setup();
    const startRun = vi.spyOn(api, "startRun");
    const enqueue = vi.spyOn(api, "enqueue");
    setupThreadView();

    const suggestions = await screen.findByRole("group", { name: "Suggestions" });
    await user.click(within(suggestions).getByRole("button", { name: "Use a skill" }));

    const field = screen.getByRole("textbox", { name: "Message New thread" });
    expect(useUi.getState().drafts["t-empty"]).toBe("$");
    expect(field).toHaveValue("$");
    expect(field).toHaveFocus();
    expect(screen.queryByRole("group", { name: "Suggestions" })).toBeNull();
    expect(startRun).not.toHaveBeenCalled();
    expect(enqueue).not.toHaveBeenCalled();
  });

  it("hides starter chips while drafting and restores them when the draft is cleared", async () => {
    const user = userEvent.setup();
    setupThreadView();

    await screen.findByRole("group", { name: "Suggestions" });
    const field = screen.getByRole("textbox", { name: "Message New thread" });

    await user.type(field, "Investigate flaky test");
    expect(screen.queryByRole("group", { name: "Suggestions" })).toBeNull();

    await user.clear(field);
    expect(await screen.findByRole("group", { name: "Suggestions" })).toBeVisible();

    act(() => useUi.getState().setDraft("t-empty", "Another draft"));
    expect(screen.queryByRole("group", { name: "Suggestions" })).toBeNull();

    act(() => useUi.getState().setDraft("t-empty", ""));
    expect(await screen.findByRole("group", { name: "Suggestions" })).toBeVisible();
  });

  it("does not render starter chips when the thread has timeline content", async () => {
    useThreadLogs.setState({
      logs: {
        "t-empty": {
          ...emptyLog,
          items: [
            {
              kind: "message",
              key: "m1",
              seq: 1,
              ts: "2026-12-06T10:00:00Z",
              runId: "r1",
              role: "user",
              text: "Hello",
              done: true,
            },
          ],
        },
      },
    });
    setupThreadView();

    await waitFor(() => expect(screen.getByRole("textbox", { name: "Message New thread" })).toBeVisible());
    expect(screen.queryByRole("group", { name: "Suggestions" })).toBeNull();
  });

  it("does not render starter chips when the thread has an active run", async () => {
    const activeRun: Run = {
      id: "r1",
      thread_id: "t-active",
      state: "running",
      error: null,
      started_at: "2026-12-06T10:00:00Z",
      ended_at: null,
    };
    setupThreadView(
      makeThread({
        id: "t-active",
        title: "Active run",
        active_run: activeRun,
        last_run_state: "running",
      }),
    );

    await waitFor(() => expect(screen.getByRole("textbox", { name: "Message Active run" })).toBeVisible());
    expect(screen.queryByRole("group", { name: "Suggestions" })).toBeNull();
  });

  it("does not render starter chips when the thread has a completed run", async () => {
    setupThreadView(
      makeThread({
        id: "t-done",
        title: "Completed run",
        active_run: null,
        last_run_state: "completed",
      }),
    );

    await waitFor(() => expect(screen.getByRole("textbox", { name: "Message Completed run" })).toBeVisible());
    expect(screen.queryByRole("group", { name: "Suggestions" })).toBeNull();
  });

  it("wraps and constrains starter prompt chips inside .hero on narrow widths", () => {
    const starterCss = readFileSync(join(process.cwd(), "src/product/ui/starterPrompts.css"), "utf8");
    const composerCss = readFileSync(join(process.cwd(), "src/styles/composer.css"), "utf8");

    expect(starterCss).toMatch(/\.draft-suggestions\s*\{[^}]*flex-wrap:\s*wrap;[^}]*justify-content:\s*center;[^}]*min-width:\s*0;[^}]*max-width:\s*100%;/s);
    expect(composerCss).toMatch(/\.hero\s*\{[^}]*min-width:\s*0;[^}]*max-width:\s*100%;/s);
  });

  it("exits DraftHero and shows a single delegated run when crewChannel has bots (direct @Bot from DraftView)", async () => {
    useConnection.setState({ crewPreview: true });
    vi.spyOn(crewFeature, "getThreadBots").mockResolvedValue({
      thread_id: "t-direct-bot",
      state: "dispatched",
      bots: [
        {
          thread_id: "t-direct-bot",
          bot_id: "build",
          bot_name: "Builder",
          role: "builder",
          face_shape: "hex",
          face_color: "blue",
          state: "paused",
          status_label: "Waiting on you",
          active_task_id: "task-build-1",
          queue_depth: 0,
        },
      ],
    });
    vi.spyOn(crewFeature, "subscribeThreadChannel").mockReturnValue(() => undefined);

    setupThreadView(
      makeThread({
        id: "t-direct-bot",
        title: "New thread",
        active_run: null,
        last_run_state: null,
      }),
    );

    const card = await screen.findByRole("region", { name: "Delegated bots" });
    expect(within(card).getByText("Builder")).toBeVisible();
    expect(screen.queryByRole("group", { name: "Suggestions" })).toBeNull();
    expect(screen.getByText("1 needs you")).toBeVisible();
    expect(within(card).getByRole("button", { name: "Review Builder" })).toBeVisible();
    expect(card.querySelector(".spin")).toBeNull();
  });
});
