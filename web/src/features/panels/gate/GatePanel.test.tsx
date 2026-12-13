import { readFileSync } from "node:fs";
import { join } from "node:path";
import { act, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { ApiFailure, api } from "../../../api/client";
import type { Thread } from "../../../api/types";
import { useConnection } from "../../../product/state/connection";
import { useUi } from "../../../product/state/ui";
import { useWorkspace } from "../../../product/state/workspace";
import * as semApi from "../../../api/sem";
import * as editorModule from "../files/openInEditor";
import { installMockFetch } from "../../../test-support";
import { PanelHost } from "../PanelHost";
import { GatePanel } from "./GatePanel";
import { TaskGateBar } from "./TaskGateBar";
import { notifyGateChanged, setGateApi } from "./gateClient";
import type { ThreadGateState } from "./gateTypes";

const thread = { id: "thread-gate-1", project_id: "p1", engine: "claude" } as Thread;

const runningGate: ThreadGateState = {
  kind: "running",
  title: "Reviewing 2 files",
  elapsedLabel: "18s",
  steps: [
    { id: "s1", label: "Read the diff", status: "done" },
    { id: "s2", label: "Checking auth/redirect.test.ts", status: "running" },
    { id: "s3", label: "Check tests", status: "pending" },
  ],
  canCancel: true,
};

const passedGate: ThreadGateState = {
  kind: "passed",
  title: "No findings",
  elapsedLabel: "23s",
  summary: "Reviewed 2 files, +5 −4, by Claude · Sonnet 5.5.",
  checks: [
    { label: "Security", result: "Clear" },
    { label: "Tests", result: "Cover the change" },
    { label: "Style", result: "Clear" },
  ],
  canCommit: true,
  canSeeFull: true,
};

const selectedGate: ThreadGateState = {
  kind: "selected",
  statusLabel: "Changes requested",
  countLabel: "2 findings",
  selectedId: "f1",
  findings: [
    {
      id: "f1",
      severity: "high",
      title: "Redirect target is not checked against allowed hosts",
      location: "auth/redirect.ts:16",
      exitCode: 1,
      log: "FAIL auth/redirect.test.ts\nExpected safe redirect to reject external host",
      hunk: {
        header: "Suggested fix",
        removed: { line: 16, text: 'return inside(next) ? next : "/"' },
        added: { line: 16, text: 'return allowed(next) ? next : "/"' },
      },
    },
    {
      id: "f2",
      severity: "medium",
      title: "Token is logged at debug level",
      location: "auth/session.ts:118",
      log: "WARN auth/session.ts:118 token printed to debug logger",
    },
  ],
  canCommitAnyway: true,
  canAskAgentFix: true,
};

const errorGate: ThreadGateState = {
  kind: "error",
  title: "The review couldn’t run",
  message: "The reviewer model is signed out. Nothing was checked.",
  exitCode: 2,
  canOpenProviders: true,
  canRetry: true,
  canCommitAnyway: true,
};

beforeEach(() => {
  installMockFetch();
  vi.spyOn(api, "diff").mockResolvedValue([]);
  vi.spyOn(api, "keybindings").mockResolvedValue({ rules: [], issues: [] } as never);
  useConnection.setState({ offline: false, serviceDown: false });
  useUi.setState({
    panelOpen: false,
    panelTab: null,
    panelTabOrder: ["diff", "browser", "activity", "side", "crew", "tools", "linked", "review", "devices", "library", "gate"],
    panelTabsClosed: ["tools", "linked", "review", "devices", "library", "gate"],
  });
  window.location.hash = "";
});

afterEach(() => {
  setGateApi(null);
  vi.restoreAllMocks();
});

describe("GatePanel and TaskGateBar (Pass 508: t-gate & x-gate-*)", () => {
  it("x-gate-running: shows check progress steps without a percentage bar and cancels on click", async () => {
    const user = userEvent.setup();
    const cancel = vi.fn().mockResolvedValue(undefined);
    setGateApi({ read: async () => runningGate, cancel });

    render(
      <>
        <TaskGateBar threadId={thread.id} />
        <GatePanel threadId={thread.id} />
      </>,
    );

    const panel = await screen.findByRole("region", { name: "Review gate" });
    expect(panel).toHaveTextContent("Reviewing 2 files");
    expect(panel).toHaveTextContent("18s");
    expect(within(panel).getByText("Read the diff")).toBeVisible();
    expect(within(panel).getByText("Checking auth/redirect.test.ts")).toBeVisible();
    expect(within(panel).getByText("Check tests").closest("li")).toHaveAttribute("data-status", "pending");
    expect(within(panel).getByText("The agent can’t commit until this passes or you choose Commit anyway.")).toBeVisible();
    expect(screen.queryByRole("progressbar")).toBeNull();

    const bar = screen.getByRole("region", { name: "Task gate" });
    expect(bar).toHaveAttribute("data-state", "running");
    expect(bar).toHaveTextContent("Checking auth/redirect.test.ts");

    await user.click(within(panel).getByRole("button", { name: "Cancel review" }));
    expect(cancel).toHaveBeenCalledTimes(1);
    expect(cancel).toHaveBeenCalledWith(thread.id);
  });

  it("x-gate-passed: displays quiet pass summary, checks card, Commit and See full review", async () => {
    const user = userEvent.setup();
    const commit = vi.fn().mockResolvedValue(undefined);
    const seeFullReview = vi.fn().mockResolvedValue(undefined);
    setGateApi({ read: async () => passedGate, commit, seeFullReview });

    render(
      <>
        <TaskGateBar threadId={thread.id} />
        <GatePanel threadId={thread.id} />
      </>,
    );

    const panel = await screen.findByRole("region", { name: "Review gate" });
    expect(panel).toHaveTextContent("No findings");
    expect(panel).toHaveTextContent("23s");
    expect(panel).toHaveTextContent("Reviewed 2 files, +5 −4, by Claude · Sonnet 5.5.");
    expect(panel).toHaveTextContent("SecurityClear");
    expect(panel).toHaveTextContent("TestsCover the change");
    expect(panel).toHaveTextContent("StyleClear");

    await user.click(within(panel).getByRole("button", { name: "Commit" }));
    expect(commit).toHaveBeenCalledTimes(1);
    await user.click(within(panel).getByRole("button", { name: "See full review" }));
    expect(seeFullReview).toHaveBeenCalledTimes(1);

    const bar = screen.getByRole("region", { name: "Task gate" });
    expect(bar).toHaveAttribute("data-state", "passed");
  });

  it("x-gate-selected / t-gate: supports keyboard selection, shows hunk and check log with plain exit code, and applies or dismisses", async () => {
    const user = userEvent.setup();
    const applyFix = vi.fn().mockResolvedValue(undefined);
    const dismissFinding = vi.fn().mockResolvedValue(undefined);
    const commitAnyway = vi.fn().mockResolvedValue(undefined);
    const askAgentFix = vi.fn().mockResolvedValue(undefined);
    const selectFinding = vi.fn().mockResolvedValue(undefined);
    setGateApi({
      read: async () => selectedGate,
      selectFinding,
      applyFix,
      dismissFinding,
      commitAnyway,
      askAgentFix,
    });

    render(
      <>
        <TaskGateBar threadId={thread.id} />
        <GatePanel threadId={thread.id} />
      </>,
    );

    const panel = await screen.findByRole("region", { name: "Review gate" });
    expect(panel).toHaveTextContent("Changes requested");
    expect(panel).toHaveTextContent("2 findings");
    expect(panel).toHaveTextContent("exit code 1");
    expect(panel).toHaveTextContent("Suggested fix");
    expect(panel).toHaveTextContent('return allowed(next) ? next : "/"');
    expect(within(panel).getByRole("group", { name: "Suggested fix" })).toBeVisible();
    expect(within(panel).getByLabelText("Check log")).toHaveTextContent("FAIL auth/redirect.test.ts");

    const firstBtn = within(panel).getByRole("button", { name: /Redirect target is not checked/ });
    const secondBtn = within(panel).getByRole("button", { name: /Token is logged at debug level/ });
    expect(firstBtn).toHaveAttribute("aria-pressed", "true");
    expect(secondBtn).toHaveAttribute("aria-pressed", "false");

    // Keyboard navigation (ArrowDown, ArrowUp, End, Home) moves selection rapidly without dropping calls.
    firstBtn.focus();
    await user.keyboard("{ArrowDown}");
    expect(secondBtn).toHaveFocus();
    expect(secondBtn).toHaveAttribute("aria-pressed", "true");
    expect(firstBtn).toHaveAttribute("aria-pressed", "false");
    expect(within(panel).getByLabelText("Check log")).toHaveTextContent("WARN auth/session.ts:118");

    await user.keyboard("{ArrowUp}");
    expect(firstBtn).toHaveFocus();
    expect(firstBtn).toHaveAttribute("aria-pressed", "true");

    await user.keyboard("{End}");
    expect(secondBtn).toHaveFocus();
    expect(secondBtn).toHaveAttribute("aria-pressed", "true");

    await user.keyboard("{Home}");
    expect(firstBtn).toHaveFocus();
    expect(firstBtn).toHaveAttribute("aria-pressed", "true");
    expect(selectFinding).toHaveBeenCalledTimes(4);

    await user.click(within(panel).getByRole("button", { name: "Apply fix" }));
    expect(applyFix).toHaveBeenCalledWith(thread.id, "f1");
    await user.click(within(panel).getByRole("button", { name: "Dismiss" }));
    expect(dismissFinding).toHaveBeenCalledWith(thread.id, "f1");
    await user.click(within(panel).getByRole("button", { name: "Ask the agent to fix" }));
    expect(askAgentFix).toHaveBeenCalledWith(thread.id);
    await user.click(within(panel).getByRole("button", { name: "Commit anyway" }));
    expect(commitAnyway).toHaveBeenCalledWith(thread.id);

    // TaskGateBar toggles the selected check log inline (t-gate-log) and opens the Gate panel.
    const bar = screen.getByRole("region", { name: "Task gate" });
    expect(bar).toHaveAttribute("data-state", "selected");
    expect(bar).toHaveTextContent("exit code 1");
    await user.click(within(bar).getByRole("button", { name: "View log" }));
    expect(within(bar).getByLabelText("Selected check log")).toHaveTextContent("FAIL auth/redirect.test.ts");
    await user.click(within(bar).getByRole("button", { name: "Open gate" }));
    expect(useUi.getState().panelOpen).toBe(true);
    expect(useUi.getState().panelTab).toBe("gate");
  });

  it("x-gate-error: shows plain exit code, manual Retry with no automatic retry, Open Providers, and Commit anyway", async () => {
    const user = userEvent.setup();
    const retry = vi.fn().mockResolvedValue(undefined);
    const commitAnyway = vi.fn().mockResolvedValue(undefined);
    setGateApi({ read: async () => errorGate, retry, commitAnyway });

    render(
      <>
        <TaskGateBar threadId={thread.id} />
        <GatePanel threadId={thread.id} />
      </>,
    );

    const panel = await screen.findByRole("region", { name: "Review gate" });
    const alert = within(panel).getByRole("alert");
    expect(alert).toHaveTextContent("The review couldn’t run");
    expect(alert).toHaveTextContent("exit code 2");
    expect(panel).toHaveTextContent("The reviewer model is signed out. Nothing was checked.");
    expect(panel).toHaveTextContent("Commit anyway is recorded in the gate history.");

    // Must never retry automatically on mount or failure.
    await act(async () => {
      await Promise.resolve();
    });
    expect(retry).not.toHaveBeenCalled();

    await user.click(within(panel).getByRole("button", { name: "Retry" }));
    expect(retry).toHaveBeenCalledTimes(1);

    await user.click(within(panel).getByRole("button", { name: "Commit anyway" }));
    expect(commitAnyway).toHaveBeenCalledTimes(1);

    await user.click(within(panel).getByRole("button", { name: "Open Providers" }));
    expect(window.location.hash).toBe("#/settings/providers");
  });

  it("guards against double-clicks, disables sibling actions while busy, syncs across surfaces, and renders actionError", async () => {
    const user = userEvent.setup();
    let resolveCommit: () => void = () => {};
    let state: ThreadGateState = passedGate;
    const commit = vi.fn(
      () =>
        new Promise<void>((resolve) => {
          resolveCommit = () => {
            state = runningGate;
            resolve();
          };
        }),
    );
    const seeFullReview = vi.fn().mockRejectedValue(new ApiFailure("gate_error", "Full review log expired.", 500));
    setGateApi({ read: async () => state, commit, seeFullReview });

    render(
      <>
        <TaskGateBar threadId={thread.id} />
        <GatePanel threadId={thread.id} />
      </>,
    );

    const panel = await screen.findByRole("region", { name: "Review gate" });
    const bar = screen.getByRole("region", { name: "Task gate" });

    const commitBtn = within(panel).getByRole("button", { name: "Commit" });
    const seeFullBtn = within(panel).getByRole("button", { name: "See full review" });
    fireEvent.click(commitBtn);
    fireEvent.click(commitBtn);

    expect(commit).toHaveBeenCalledTimes(1);
    expect(commitBtn).toBeDisabled();
    expect(seeFullBtn).toBeDisabled();

    await act(async () => {
      resolveCommit();
      await Promise.resolve();
    });

    // Cross-surface sync: TaskGateBar updates from passed -> running when GatePanel's action completes.
    await waitFor(() => expect(bar).toHaveAttribute("data-state", "running"));
    expect(panel).toHaveTextContent("Reviewing 2 files");

    // Failed action renders actionError inside the panel without automatic retry.
    state = passedGate;
    act(() => notifyGateChanged());
    const fullBtnAfter = await within(panel).findByRole("button", { name: "See full review" });
    await user.click(fullBtnAfter);
    await waitFor(() => {
      const alerts = within(panel).getAllByRole("alert");
      expect(alerts.some((el) => el.textContent?.includes("Full review log expired."))).toBe(true);
    });
    expect(seeFullReview).toHaveBeenCalledTimes(1);
  });

  it("resets stale gate state and error banner when threadId changes", async () => {
    const user = userEvent.setup();
    const retry = vi.fn().mockRejectedValue(new ApiFailure("gate_retry_failed", "Retry rejected.", 500));
    setGateApi({
      read: async (id) => (id === thread.id ? errorGate : null),
      retry,
    });

    const view = render(
      <>
        <TaskGateBar key={`bar-${thread.id}`} threadId={thread.id} />
        <GatePanel key={`panel-${thread.id}`} threadId={thread.id} />
      </>,
    );

    const panel = await screen.findByRole("region", { name: "Review gate" });
    await user.click(within(panel).getByRole("button", { name: "Retry" }));
    expect(await within(panel).findByText("Retry rejected.")).toBeVisible();

    view.rerender(
      <>
        <TaskGateBar key="bar-thread-gate-2" threadId="thread-gate-2" />
        <GatePanel key="panel-thread-gate-2" threadId="thread-gate-2" />
      </>,
    );

    await waitFor(() => expect(screen.queryByRole("region", { name: "Task gate" })).toBeNull());
    expect(screen.getByText("No review gate running")).toBeVisible();
    expect(screen.queryByText("Retry rejected.")).toBeNull();
  });

  it("PanelHost hides Review gate when no gate exists and opens GatePanel when gateApi returns one", async () => {
    useUi.setState({ panelOpen: true, panelTab: null });
    const view = render(
      <PanelHost
        thread={thread}
        mode="docked"
        closing={false}
        moves={false}
        content={{}}
        maximized={false}
        onToggleMaximize={() => {}}
        onReturn={() => {}}
      />,
    );
    await act(async () => {
      await Promise.resolve();
    });
    expect(screen.queryByRole("tab", { name: "Review gate" })).toBeNull();

    setGateApi({ read: async () => runningGate });
    act(() => notifyGateChanged());
    const user = userEvent.setup();
    await user.click(await screen.findByRole("button", { name: "Open a tab" }));
    const gateItem = await screen.findByRole("menuitem", { name: "Review gate" });
    await user.click(gateItem);

    await waitFor(() => expect(screen.getByRole("tab", { name: "Review gate" })).toHaveAttribute("aria-selected", "true"));
    expect(await screen.findByRole("region", { name: "Review gate" })).toHaveTextContent("Reviewing 2 files");
    view.unmount();
  });

  it("opens #/gate from GatePanel and TaskGateBar history actions", async () => {
    const user = userEvent.setup();

    // Empty GatePanel offers Gate history navigation.
    const emptyView = render(<GatePanel threadId={thread.id} />);
    await user.click(screen.getByRole("button", { name: "Gate history" }));
    expect(window.location.hash).toBe("#/gate");
    emptyView.unmount();

    // Active GatePanel and TaskGateBar both navigate to #/gate.
    window.location.hash = "#/threads/thread-gate-1";
    setGateApi({ read: async () => passedGate });
    render(
      <>
        <TaskGateBar threadId={thread.id} />
        <GatePanel threadId={thread.id} />
      </>,
    );

    const panel = await screen.findByRole("region", { name: "Review gate" });
    const bar = screen.getByRole("region", { name: "Task gate" });

    await user.click(within(bar).getByRole("button", { name: "History" }));
    expect(window.location.hash).toBe("#/gate");

    window.location.hash = "#/threads/thread-gate-1";
    await user.click(within(panel).getByRole("button", { name: "Gate history" }));
    expect(window.location.hash).toBe("#/gate");
  });

  it("renders SemReviewCertificate in GatePanel for git projects and opens caller in editor on Jump to caller", async () => {
    const user = userEvent.setup();
    useWorkspace.setState({
      threads: { [thread.id]: thread },
      projects: {
        data: [{ id: "p1", name: "app", path: "/app", trusted: true, is_git: true, managed: false, scratch: false, created_at: "2026-01-01T00:00:00Z" }],
        error: null,
        loading: false,
      },
    });
    vi.spyOn(semApi, "semCertify").mockResolvedValue({
      available: true,
      local_only: true,
      version: "0.30.1",
      range: "HEAD~1..HEAD",
      summary: { file_count: 1, added: 0, modified: 1, deleted: 0, renamed: 0, moved: 0, reordered: 0, total: 1 },
      changed_entities: [
        {
          entity_id: "e1",
          change_type: "modified",
          entity_type: "function",
          entity_name: "validateNextUrl",
          file_path: "web/src/auth/redirect.ts",
          old_file_path: null,
          old_entity_name: null,
          start_line: 14,
          end_line: 48,
          old_start_line: 14,
          old_end_line: 46,
          structural_change: true,
        },
      ],
      untouched_callers: [
        {
          entity_id: "c1",
          entity_type: "function",
          name: "resolveRedirect",
          file_path: "web/src/login/CallbackPage.tsx",
          start_line: 84,
          end_line: 98,
        },
      ],
      affected_tests: ["web/src/auth/redirect.test.ts"],
      no_test_reaches: false,
      limits: null,
      fallback_reason: null,
    });
    const openSpy = vi.spyOn(editorModule, "openInEditor").mockResolvedValue(undefined);
    setGateApi({ read: async () => passedGate });

    render(<GatePanel threadId={thread.id} />);

    const panel = await screen.findByRole("region", { name: "Review gate" });
    const cert = await within(panel).findByRole("article", { name: "Review Certificate" });
    expect(await within(cert).findByText("validateNextUrl")).toBeInTheDocument();
    await user.click(within(cert).getByRole("button", { name: /Jump to caller/i }));
    expect(openSpy).toHaveBeenCalledWith(thread.id, "web/src/login/CallbackPage.tsx", 84);
  });

  it("keeps gate.css strictly on design tokens without literal colors or the faint step token", () => {
    const css = readFileSync(join(process.cwd(), "src/features/panels/gate/gate.css"), "utf8").replace(/\/\*[\s\S]*?\*\//g, "");
    expect(css.match(/#[0-9a-f]{3,8}\b/gi)).toBeNull();
    expect(css).not.toContain(["--color", "faint"].join("-"));
  });
});
