import { readFileSync } from "node:fs";
import { render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, expect, it, vi } from "vitest";
import { threads } from "../../../../mock/fixtures";
import { pullsApi } from "../../../api/pulls";
import type { PullRequest } from "../../../api/types";
import type { DelegatedBotSummary } from "../../../generated/DelegatedBotSummary";
import { useThreadLogs } from "../../../product/state/threadLogs";
import { botTabId, useUi } from "../../../product/state/ui";
import { useWorkspace } from "../../../product/state/workspace";
import { emptyLog } from "../../../product/timeline/projection";
import { useCrewProfiles } from "../../crew";
import { useThreadPulls } from "../../pulls";
import { SessionSummary } from "./SessionSummary";

afterEach(() => {
  useThreadPulls.getState().forget("t-done");
  useThreadLogs.setState({ logs: {} });
  useCrewProfiles.setState({ projects: {} });
  useUi.setState({ panelOpen: false });
  vi.restoreAllMocks();
});

it("keeps healthy linked pull requests and retries only the repository that failed", async () => {
  const thread = threads().find((t) => t.id === "t-done")!;
  useWorkspace.setState({ threads: { [thread.id]: thread } });
  vi.spyOn(pullsApi, "watches").mockResolvedValue([]);
  let blocked = true;
  const linked = vi.spyOn(pullsApi, "linked").mockImplementation(async (_id, _signal, repo) => {
    if (repo && blocked) throw new Error("Unavailable");
    return [{ number: 17, state: "closed", title: repo ? "CSV fixture" : "Invoice export" } as PullRequest];
  });
  await useThreadPulls.getState().syncRepos(thread, [{ repo_id: thread.project_id, name: "app" }, { repo_id: "r2", name: "data" }]);
  linked.mockClear();
  const user = userEvent.setup();
  render(<SessionSummary threadId={thread.id} onClose={vi.fn()} />);
  expect(screen.getByRole("alert")).toHaveTextContent("Some linked pull requests are unavailable");
  await user.click(screen.getByText(/Linked work/));
  expect(screen.getByRole("link", { name: /Invoice export/ })).toBeVisible();
  expect(linked).not.toHaveBeenCalled();
  blocked = false;
  await user.click(screen.getByRole("button", { name: "Retry pull requests" }));
  await waitFor(() => expect(screen.queryByRole("alert")).toBeNull());
  expect(screen.getByRole("link", { name: /CSV fixture/ })).toHaveAttribute("href", "#/pulls/p-app/17?repo=r2");
  expect(linked.mock.calls).toEqual([["t-done", undefined, "r2"]]);
});

it("renders styled Bots rows with BotFace, model sublabel, semantic status pills, and jumps to the bot tab on click", async () => {
  const thread = threads().find((t) => t.id === "t-done")!;
  useWorkspace.setState({ threads: { [thread.id]: thread } });
  useCrewProfiles.setState((state) => ({
    ...state,
    projects: {
      ...state.projects,
      [thread.project_id]: {
        projectId: thread.project_id,
        status: "ready",
        useGlobalDefaults: false,
        workMode: "parallel",
        maxParallelBots: 4,
        checks: [],
        roles: [
          {
            id: "build",
            role: "build",
            faceStyle: "mochi",
            name: "Builder",
            responsibility: "Build",
            provider: "Codex",
            model: "gpt-5.2",
            effort: "Default",
            isolatedWorktree: true,
            enabled: true,
          },
          {
            id: "review",
            role: "review",
            faceStyle: "mochi",
            name: "Reviewer",
            responsibility: "Review",
            provider: "DeepSeek",
            model: "deepseek-reasoner",
            effort: "Default",
            isolatedWorktree: false,
            enabled: true,
          },
        ],
      },
    },
  }));

  const bots: DelegatedBotSummary[] = [
    {
      thread_id: thread.id,
      bot_id: "build",
      bot_name: "Builder",
      role: "builder",
      face_shape: "squircle",
      face_color: "blue",
      state: "executing",
      status_label: "Working",
      queue_depth: 0,
    },
    {
      thread_id: thread.id,
      bot_id: "review",
      bot_name: "Reviewer",
      role: "reviewer",
      face_shape: "diamond",
      face_color: "green",
      state: "retired",
      status_label: "Done",
      queue_depth: 0,
    },
    {
      thread_id: thread.id,
      bot_id: "qa",
      bot_name: "QA",
      role: "tester",
      face_shape: "hex",
      face_color: "cyan",
      state: "paused",
      status_label: "Waiting",
      queue_depth: 0,
    },
    {
      thread_id: thread.id,
      bot_id: "research",
      bot_name: "Researcher",
      role: "researcher",
      face_shape: "circle",
      face_color: "violet",
      state: "dormant",
      status_label: "Failed",
      last_error: "Timed out",
      queue_depth: 0,
    },
  ];

  const onClose = vi.fn();
  const user = userEvent.setup();
  render(<SessionSummary threadId={thread.id} bots={bots} onClose={onClose} />);

  const buildBtn = screen.getByRole("button", { name: "Open Builder tab · Working" });
  expect(buildBtn.querySelector(".bf-root")).not.toBeNull();
  expect(within(buildBtn).getByText("Builder")).toBeVisible();
  expect(within(buildBtn).getByText(/Codex/)).toBeVisible();
  expect(within(buildBtn).getByText("Working").className).toContain("sp-pill-work");

  const reviewBtn = screen.getByRole("button", { name: "Open Reviewer tab · Done" });
  expect(within(reviewBtn).getByText("Done").className).toContain("sp-pill-done");

  const qaBtn = screen.getByRole("button", { name: "Open QA tab · Waiting" });
  expect(within(qaBtn).getByText("Waiting").className).toContain("sp-pill-wait");

  const researchBtn = screen.getByRole("button", { name: "Open Researcher tab · Failed" });
  expect(within(researchBtn).getByText("Failed").className).toContain("sp-pill-fail");

  await user.click(buildBtn);
  expect(useUi.getState().panelTab).toBe(botTabId("build"));
  expect(useUi.getState().panelOpen).toBe(true);
  expect(onClose).toHaveBeenCalledTimes(1);
});

it("toggles styled disclosure rows for Latest changes, Attached sources, and Background tasks", async () => {
  const thread = threads().find((t) => t.id === "t-done")!;
  useWorkspace.setState({ threads: { [thread.id]: thread } });
  useThreadLogs.setState({
    logs: {
      [thread.id]: {
        ...emptyLog,
        items: [
          {
            kind: "message",
            key: "m1",
            seq: 1,
            ts: "2026-12-14T12:00:00Z",
            runId: "r1",
            role: "user",
            text: "Check attached",
            done: true,
            attachments: [{ id: "att-1", name: "spec.md", size: 128, mime: "text/markdown" }],
          },
          {
            kind: "diff",
            key: "d1",
            seq: 2,
            ts: "2026-12-14T12:01:00Z",
            runId: "r1",
            files: [{ path: "web/src/App.tsx", additions: 12, deletions: 4 }],
          },
        ],
        backgroundTasks: {
          "bg-1": {
            taskId: "bg-1",
            kind: "shell",
            tool: "vitest watch",
            state: "running",
            startedAt: "2026-12-14T12:02:00Z",
            stoppable: true,
          },
        },
      },
    },
  });

  const user = userEvent.setup();
  render(<SessionSummary threadId={thread.id} onClose={vi.fn()} />);

  for (const [label, content] of [
    ["Latest changes", /web\/src\/App\.tsx/],
    ["Attached sources", "spec.md"],
    ["Background tasks", "vitest watch · running"],
  ] as const) {
    const summary = screen.getByText(label).closest("summary")!;
    const details = summary.closest("details")!;
    expect(details).toHaveClass("sp-disc");
    expect(summary.querySelector(".sp-disc-chev")).not.toBeNull();
    expect(summary.querySelector(".sp-cnt")).toHaveTextContent("1");
    expect(details).not.toHaveAttribute("open");
    await user.click(summary);
    expect(details).toHaveAttribute("open");
    expect(within(details).getByText(content)).toBeVisible();
  }
});

it("exposes full long bot name via title on .sp-bot-name", () => {
  const thread = threads().find((t) => t.id === "t-done")!;
  useWorkspace.setState({ threads: { [thread.id]: thread } });
  const longBotName = "ReleaseReadinessAndAccessibilityReviewerForDesktop";
  const bots: DelegatedBotSummary[] = [
    {
      thread_id: thread.id,
      bot_id: "build",
      bot_name: longBotName,
      role: "builder",
      face_shape: "squircle",
      face_color: "blue",
      state: "executing",
      status_label: "Working",
      queue_depth: 0,
    },
  ];

  render(<SessionSummary threadId={thread.id} bots={bots} onClose={vi.fn()} />);

  const botBtn = screen.getByRole("button", { name: `Open ${longBotName} tab · Working` });
  const botNameEl = botBtn.querySelector(".sp-bot-name");
  expect(botNameEl).not.toBeNull();
  expect(botNameEl).toHaveTextContent(longBotName);
  expect(botNameEl).toHaveAttribute("title", longBotName);
});

it("truncates long bot names and stacks bot info vertically at narrow widths in sessionFollow.css", () => {
  const css = readFileSync("src/features/thread/session/sessionFollow.css", "utf8");
  const botNameRule = /\.sp-bot-name\s*\{([^}]*)\}/.exec(css)?.[1] ?? "";
  expect(botNameRule).toMatch(/min-width:\s*0;/);
  expect(botNameRule).toMatch(/white-space:\s*nowrap;/);
  expect(botNameRule).toMatch(/overflow:\s*hidden;/);
  expect(botNameRule).toMatch(/text-overflow:\s*ellipsis;/);

  const narrowMedia = /@media \(max-width: 480px\)\s*\{([\s\S]*?)\n\}/.exec(css)?.[1] ?? "";
  expect(narrowMedia).toMatch(/\.sp-bot-info\s*\{[^}]*flex-direction:\s*column;[^}]*align-items:\s*flex-start;[^}]*gap:\s*1px;/);
  expect(narrowMedia).toMatch(/\.sp-bot-name,\s*\.sp-bot-sub\s*\{[^}]*max-width:\s*100%;/);
});

it("uses device-neutral helper copy in the Bots disclosure when no bots are working", () => {
  const thread = threads().find((t) => t.id === "t-done")!;
  useWorkspace.setState({ threads: { [thread.id]: thread } });
  const bots: DelegatedBotSummary[] = [
    {
      thread_id: thread.id,
      bot_id: "review",
      bot_name: "Reviewer",
      role: "reviewer",
      face_shape: "diamond",
      face_color: "green",
      state: "retired",
      status_label: "Done",
      queue_depth: 0,
    },
  ];
  render(<SessionSummary threadId={thread.id} bots={bots} onClose={vi.fn()} />);
  expect(screen.getByText("Select a row to open its tab")).toBeVisible();
  expect(screen.queryByText("Click row to open tab")).toBeNull();
});
