import { PullHost } from "./pullHost";
import { act, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { api, ApiFailure } from "../../../api/client";
import { pullsApi } from "../../../api/pulls";
import type { PullCheck, PullRequest, PullRequestDetail } from "../../../api/types";
import { useUi } from "../../../product/state/ui";
import { useWorkspace } from "../../../product/state/workspace";
import { Checks, Description, People } from "./PullSummaryCards";
import { PullRepoScope } from "./pullRepo";

const check = (over: Partial<PullCheck> = {}): PullCheck => ({
  name: "lint",
  state: "pass",
  url: null,
  workflow: null,
  description: null,
  ...over,
});

const flush = () => act(async () => void (await Promise.resolve()));

beforeEach(() => {
  useUi.setState({ toasts: [], drafts: {} });
  vi.spyOn(pullsApi, "forges").mockResolvedValue([
    { id: "github", name: "GitHub", program: "gh", installed: true, version: null, signed_in: true, enabled: true, accounts: ["me"], viewer: "me", problem: null },
  ]);
});
afterEach(() => vi.restoreAllMocks());

describe("the checks card", () => {
  it("lists every check with its state, description and log, and offers an approval only on a run that waits for one", async () => {
    vi.spyOn(pullsApi, "checks").mockResolvedValue([
      check({ name: "lint", state: "pass" }),
      check({ name: "e2e (macOS)", state: "fail", description: "login ignores unsafe next values", url: "https://example.com/log" }),
      check({ name: "docs", state: "pending", description: "Deploy preview", workflow: "CI" }),
      check({
        name: "fork workflow",
        state: "pending",
        description: "This workflow is awaiting approval from a maintainer",
        url: "https://github.com/o/r/actions/runs/9911",
      }),
      check({ name: "awaiting URL", state: "pending", description: "awaiting approval" }),
    ]);
    render(<Checks projectId="p" number={7} />);
    expect(await screen.findByText("e2e (macOS)")).toBeInTheDocument();
    expect(screen.getByRole("img", { name: "Passing" })).toBeInTheDocument();
    expect(screen.getByRole("img", { name: "Failing" })).toBeInTheDocument();
    // Three checks are pending: two show the pending mark, the third says it too.
    expect(screen.getAllByRole("img", { name: "Pending" })).toHaveLength(3);
    expect(screen.getByText("login ignores unsafe next values")).toBeInTheDocument();
    expect(screen.getByRole("link", { name: "Open e2e (macOS)" })).toHaveAttribute("href", "https://example.com/log");
    const approvals = screen.getAllByRole("button", { name: "Approve workflow" });
    expect(approvals).toHaveLength(1);
    expect(pullsApi.checks).toHaveBeenCalledWith("p", 7, expect.anything());
  });

  it("draws nothing while the checks load or when the pull request has none", async () => {
    let finish: (checks: PullCheck[]) => void = () => undefined;
    vi.spyOn(pullsApi, "checks").mockReturnValue(new Promise((resolve) => { finish = resolve; }));
    render(<Checks projectId="p" number={7} />);
    await flush();
    expect(screen.queryByText("Checks")).toBeNull();
    await act(async () => finish([]));
    expect(screen.queryByText("Checks")).toBeNull();
  });

  it("approves a waiting run, says so and reads the checks again", async () => {
    const checks = vi.spyOn(pullsApi, "checks").mockResolvedValue([
      check({
        name: "Deploy",
        state: "pending",
        description: "Waiting for approval",
        url: "https://github.com/o/r/actions/runs/9911",
      }),
    ]);
    const approve = vi.spyOn(pullsApi, "approveWorkflow").mockResolvedValue(undefined);
    const user = userEvent.setup();
    render(<Checks projectId="p" number={7} />);
    await user.click(await screen.findByRole("button", { name: "Approve workflow" }));
    expect(approve).toHaveBeenCalledWith("p", 9911);
    expect(useUi.getState().toasts.map((toast) => toast.text)).toEqual(["Workflow approved"]);
    await waitFor(() => expect(checks).toHaveBeenCalledTimes(2));
  });

  it("says it could not approve the run, and keeps the waiting check on screen", async () => {
    vi.spyOn(pullsApi, "checks").mockResolvedValue([
      check({
        name: "Deploy",
        state: "pending",
        description: "Waiting for approval",
        url: "https://github.com/o/r/actions/runs/404",
      }),
    ]);
    vi.spyOn(pullsApi, "approveWorkflow").mockRejectedValue(new ApiFailure("forbidden", "GitHub said no.", 403));
    const user = userEvent.setup();
    render(<Checks projectId="p" number={7} />);
    await user.click(await screen.findByRole("button", { name: "Approve workflow" }));
    expect(useUi.getState().toasts.map((toast) => toast.text)).toEqual(["Couldn't approve it. GitHub said no."]);
    expect(screen.getByRole("button", { name: "Approve workflow" })).toBeInTheDocument();
  });

  it("confirms once before re-running a failing workflow run, reloads checks, and handles errors", async () => {
    const checks = vi.spyOn(pullsApi, "checks").mockResolvedValue([
      check({ name: "e2e", state: "fail", url: "https://github.com/o/r/actions/runs/555" }),
      check({ name: "external", state: "fail", url: "https://example.com/log" }),
    ]);
    const rerun = vi.spyOn(pullsApi, "rerunCheck").mockResolvedValue(undefined);
    const user = userEvent.setup();
    render(<Checks projectId="p" number={7} />);
    expect(await screen.findByText("e2e")).toBeInTheDocument();
    expect(screen.getAllByRole("button", { name: "Re-run" })).toHaveLength(1);
    await user.click(screen.getByRole("button", { name: "Re-run" }));
    expect(rerun).not.toHaveBeenCalled();
    const dialog = screen.getByRole("dialog", { hidden: true });
    expect(within(dialog).getByText("Re-run e2e?")).toBeInTheDocument();
    await user.click(within(dialog).getByRole("button", { name: "Re-run" }));
    expect(rerun).toHaveBeenCalledWith("p", 7, "e2e");
    expect(useUi.getState().toasts.map((toast) => toast.text)).toEqual(["Re-run started"]);
    await waitFor(() => expect(checks).toHaveBeenCalledTimes(2));

    rerun.mockRejectedValueOnce(new ApiFailure("forbidden", "Refused.", 403));
    await user.click(screen.getByRole("button", { name: "Re-run" }));
    await user.click(within(screen.getByRole("dialog", { hidden: true })).getByRole("button", { name: "Re-run" }));
    expect(useUi.getState().toasts.map((toast) => toast.text)).toContain("Couldn't re-run it. Refused.");
  });

  it("disables Re-run with a tooltip when without a forge write token", async () => {
    vi.mocked(pullsApi.forges).mockResolvedValue([
      { id: "github", name: "GitHub", program: "gh", installed: true, version: null, signed_in: false, enabled: true, accounts: [], viewer: undefined, problem: null },
    ]);
    vi.spyOn(pullsApi, "checks").mockResolvedValue([
      check({ name: "e2e", state: "fail", url: "https://github.com/o/r/actions/runs/555" }),
    ]);
    render(<Checks projectId="p" number={7} />);
    const button = await screen.findByRole("button", { name: "Re-run" });
    expect(button).toBeDisabled();
    expect(button).toHaveAttribute("title", "Sign in to the forge to re-run checks");
  });

  it("opens a pre-seeded thread without auto-sending on Fix in a thread", async () => {
    const refreshAll = vi.fn(() => Promise.resolve());
    useWorkspace.setState({
      engines: { status: "ready", data: [{ id: "codex", name: "Codex", installed: true }], error: null },
      refreshAll,
      threads: {},
    } as never);
    window.location.hash = "";
    vi.spyOn(pullsApi, "checks").mockResolvedValue([
      check({ name: "unit", state: "fail", description: "assert failed", url: "https://github.com/o/r/actions/runs/77" }),
    ]);
    const createThread = vi.spyOn(api, "createThread").mockResolvedValue({ id: "t-check", project_id: "p" } as never);
    const startRun = vi.spyOn(api, "startRun").mockResolvedValue({ id: "r-check" } as never);
    const user = userEvent.setup();
    render(<Checks projectId="p" number={7} pull={{ title: "Fix login" } as PullRequest} />);
    await user.click(await screen.findByRole("button", { name: "Fix in a thread" }));
    expect(createThread).toHaveBeenCalledWith(expect.objectContaining({ project_id: "p", engine: "codex", title: "Fix unit on #7" }));
    expect(startRun).not.toHaveBeenCalled();
    expect(useUi.getState().drafts["t-check"]).toContain("Fix login");
    expect(useUi.getState().drafts["t-check"]).toContain("Check: unit");
    expect(useUi.getState().drafts["t-check"]).toContain("Failure summary: assert failed");
    expect(useUi.getState().drafts["t-check"]).toContain("Log: https://github.com/o/r/actions/runs/77");
    expect(window.location.hash).toBe("#/threads/t-check");
  });

  it("asks to install an engine before Fix in a thread when none is installed", async () => {
    useWorkspace.setState({ engines: { status: "ready", data: [], error: null }, refreshAll: vi.fn() } as never);
    vi.spyOn(pullsApi, "checks").mockResolvedValue([check({ name: "unit", state: "fail" })]);
    const createThread = vi.spyOn(api, "createThread");
    const user = userEvent.setup();
    render(<Checks projectId="p" number={7} />);
    await user.click(await screen.findByRole("button", { name: "Fix in a thread" }));
    expect(createThread).not.toHaveBeenCalled();
    expect(useUi.getState().toasts.map((toast) => toast.text)).toEqual(["Install an engine first."]);
  });

  it("loads a failing workflow check log on demand, copies it, handles errors and toggles closed", async () => {
    vi.spyOn(pullsApi, "checks").mockResolvedValue([
      check({ name: "lint", state: "pass" }),
      check({ name: "e2e", state: "fail", url: "https://github.com/o/r/actions/runs/555" }),
      check({ name: "external", state: "fail", url: "https://example.com/log" }),
    ]);
    let resolveLog: (value: { check: string; log: string }) => void = () => undefined;
    const checkLog = vi
      .spyOn(pullsApi, "checkLog")
      .mockReturnValueOnce(new Promise((resolve) => { resolveLog = resolve; }))
      .mockRejectedValueOnce(new ApiFailure("bad_gateway", "Could not read log.", 502))
      .mockResolvedValueOnce({ check: "e2e", log: "" });

    const user = userEvent.setup();
    const writeText = vi.fn().mockResolvedValue(undefined);
    Object.defineProperty(navigator, "clipboard", { value: { writeText }, configurable: true });

    render(<Checks projectId="p" number={7} />);
    const viewButtons = await screen.findAllByRole("button", { name: "View log" });
    expect(viewButtons).toHaveLength(1);
    expect(viewButtons[0]).toHaveAttribute("aria-expanded", "false");
    expect(checkLog).not.toHaveBeenCalled();

    await user.click(viewButtons[0]!);
    expect(checkLog).toHaveBeenCalledWith("p", 7, "e2e", expect.any(AbortSignal));
    const hideButton = screen.getByRole("button", { name: "Hide log" });
    expect(hideButton).toHaveAttribute("aria-expanded", "true");
    expect(screen.getByRole("status")).toHaveTextContent("Loading e2e log");

    await act(async () => resolveLog({ check: "e2e", log: "FAIL src/login.test.ts\nAssertionError" }));
    const pre = await screen.findByLabelText("e2e log");
    expect(pre.closest(".pull-check-log-frame")).not.toBeNull();
    expect(pre).toHaveTextContent("FAIL src/login.test.ts");
    expect(pre).toHaveAttribute("tabindex", "0");

    await user.click(screen.getByRole("button", { name: "Copy log" }));
    expect(writeText).toHaveBeenCalledWith("FAIL src/login.test.ts\nAssertionError");
    await waitFor(() =>
      expect(useUi.getState().toasts.map((toast) => toast.text)).toContain("Log copied"),
    );

    await user.click(hideButton);
    expect(screen.queryByLabelText("e2e log")).toBeNull();
    expect(screen.getByRole("button", { name: "View log" })).toHaveAttribute("aria-expanded", "false");

    // Load failure shows the error and Try again; retrying with an empty log shows the fallback message.
    await user.click(screen.getByRole("button", { name: "View log" }));
    const alert = await screen.findByRole("alert");
    expect(alert).toHaveTextContent("Could not read log.");
    await user.click(within(alert).getByRole("button", { name: "Try again" }));
    expect(await screen.findByLabelText("e2e log")).toHaveTextContent("No failed log output.");
  });

  it("ignores stale log responses when hiding or switching checks and preserves repo_id", async () => {
    vi.spyOn(pullsApi, "checks").mockResolvedValue([
      check({ name: "unit", state: "fail", url: "https://github.com/o/r/actions/runs/111" }),
      check({ name: "e2e", state: "fail", url: "https://github.com/o/r/actions/runs/222" }),
    ]);
    let resolveUnit: (value: { check: string; log: string }) => void = () => undefined;
    let resolveE2e: (value: { check: string; log: string }) => void = () => undefined;
    const checkLog = vi
      .spyOn(pullsApi, "checkLog")
      .mockReturnValueOnce(new Promise((resolve) => { resolveUnit = resolve; }))
      .mockReturnValueOnce(new Promise((resolve) => { resolveE2e = resolve; }));

    const user = userEvent.setup();
    render(
      <PullRepoScope repoId="r2">
        <Checks projectId="p" number={7} />
      </PullRepoScope>,
    );
    const buttons = await screen.findAllByRole("button", { name: "View log" });
    await user.click(buttons[0]!);
    expect(checkLog).toHaveBeenNthCalledWith(1, "p", 7, "unit", expect.any(AbortSignal), "r2");

    await user.click(buttons[1]!);
    expect(checkLog).toHaveBeenNthCalledWith(2, "p", 7, "e2e", expect.any(AbortSignal), "r2");

    await act(async () => resolveUnit({ check: "unit", log: "stale unit log" }));
    expect(screen.queryByText("stale unit log")).toBeNull();

    await act(async () => resolveE2e({ check: "e2e", log: "fresh e2e log" }));
    expect(await screen.findByLabelText("e2e log")).toHaveTextContent("fresh e2e log");
  });
});

describe("the people card", () => {
  const people = async (chosen: string[], load: (signal: AbortSignal) => Promise<{ name: string }[]>, save = vi.fn(async () => undefined)) => {
    render(<People title="Reviewers" chosen={chosen} load={load} save={save} refreshTopic="pull-people:p" />);
    await screen.findByText("Reviewers");
    return save;
  };

  it("shows the chosen people, and adds or removes one from the menu", async () => {
    const user = userEvent.setup();
    const save = vi.fn(async () => undefined);
    const load = vi.fn(async () => [{ name: "sam" }, { name: "riley" }]);
    await people(["sam"], load, save);
    expect(screen.getByText("sam")).toBeInTheDocument();
    const opener = screen.getByRole("button", { name: "Change reviewers" });
    await user.click(opener);
    const menu = await screen.findByRole("menu", { name: "Reviewers" });
    const sam = within(menu).getByRole("menuitem", { name: "sam" });
    expect(sam).toHaveAttribute("aria-current", "true");
    await user.click(within(menu).getByRole("menuitem", { name: "riley" }));
    expect(save).toHaveBeenLastCalledWith(["riley"], []);

    await user.click(opener);
    const again = await screen.findByRole("menu", { name: "Reviewers" });
    await user.click(within(again).getByRole("menuitem", { name: "sam" }));
    expect(save).toHaveBeenLastCalledWith([], ["sam"]);
    expect(load).toHaveBeenCalledWith(expect.anything(), expect.anything());
  });

  it("says it could not change the people", async () => {
    const user = userEvent.setup();
    const save = vi.fn(async () => {
      throw new ApiFailure("forbidden", "GitHub refused.", 403);
    });
    await people([], async () => [{ name: "sam" }], save);
    await user.click(screen.getByRole("button", { name: "Change reviewers" }));
    await user.click(await screen.findByRole("menuitem", { name: "sam" }));
    expect(useUi.getState().toasts.map((toast) => toast.text)).toEqual(["Couldn't change that. GitHub refused."]);
  });

  it("draws a title with no people when nothing is chosen", async () => {
    await people([], async () => []);
    expect(screen.getByText("Reviewers")).toBeInTheDocument();
    expect(document.querySelectorAll(".pill")).toHaveLength(0);
    expect(screen.getByRole("button", { name: "Change reviewers" })).toBeInTheDocument();
  });
});

describe("the description", () => {
  const detail = (body: string) => ({ body } as PullRequestDetail);

  it("shows the description and offers to edit it", () => {
    render(<Description detail={detail("Fixes the redirect.")} projectId="p" onSave={vi.fn(async () => undefined)} />);
    expect(screen.getByText("Fixes the redirect.")).toBeInTheDocument();
    expect(screen.getByRole("button", { name: "Edit description" })).toBeInTheDocument();
  });

  it("says when there is no description", () => {
    render(<Description detail={detail("")} projectId="p" onSave={vi.fn(async () => undefined)} />);
    expect(screen.getByText("No description provided.")).toBeInTheDocument();
  });

  it("saves the edited description and closes the editor", async () => {
    const onSave = vi.fn(async () => undefined);
    const user = userEvent.setup();
    render(<Description detail={detail("Old words.")} projectId="p" onSave={onSave} />);
    await user.click(screen.getByRole("button", { name: "Edit description" }));
    const editor = screen.getByRole("textbox", { name: "Description" });
    expect(editor).toHaveValue("Old words.");
    await user.clear(editor);
    await user.type(editor, "New words.");
    await user.click(screen.getByRole("button", { name: "Save description" }));
    expect(onSave).toHaveBeenCalledWith("New words.");
    await waitFor(() => expect(screen.queryByRole("textbox", { name: "Description" })).toBeNull());
    expect(screen.getByText("Old words.")).toBeInTheDocument();
  });

  it("cancels the editor without saving", async () => {
    const onSave = vi.fn(async () => undefined);
    const user = userEvent.setup();
    render(<Description detail={detail("Old words.")} projectId="p" onSave={onSave} />);
    await user.click(screen.getByRole("button", { name: "Edit description" }));
    await user.clear(screen.getByRole("textbox", { name: "Description" }));
    await user.type(screen.getByRole("textbox", { name: "Description" }), "Discarded.");
    await user.click(screen.getByRole("button", { name: "Cancel" }));
    expect(screen.queryByRole("textbox", { name: "Description" })).toBeNull();
    expect(onSave).not.toHaveBeenCalled();
    expect(screen.getByText("Old words.")).toBeInTheDocument();
  });
});

it("uses only verified Forgejo job selectors and explains dependent reruns", async () => {
  vi.spyOn(pullsApi, "checks").mockResolvedValue([
    check({ name: "unit", state: "fail", action_selector: "job-17", can_view_log: true, can_rerun: true }),
    check({ name: "external", state: "fail", url: "https://code.example.org/other/actions/runs/22" }),
    check({ name: "external approval", state: "pending", description: "awaiting approval", url: "https://code.example.org/other/actions/runs/23" }),
  ]);
  const log = vi.spyOn(pullsApi, "checkLog").mockResolvedValue({ check: "unit", log: "One failure" });
  const rerun = vi.spyOn(pullsApi, "rerunCheck").mockResolvedValue(undefined);
  const user = userEvent.setup();
  render(<PullHost.Provider value={{ forge: "forgejo" } as PullRequestDetail}><Checks projectId="p" number={7} /></PullHost.Provider>);
  await user.click(await screen.findByRole("button", { name: "View log" }));
  expect(log).toHaveBeenCalledWith("p", 7, "job-17", expect.any(AbortSignal));
  expect(screen.queryByRole("button", { name: "Approve workflow" })).toBeNull();
  await user.click(screen.getByRole("button", { name: "Re-run" }));
  const dialog = screen.getByRole("dialog", { hidden: true });
  expect(within(dialog).getByText(/jobs that depend on unit/)).toBeVisible();
  await user.click(within(dialog).getByRole("button", { name: "Re-run" }));
  expect(rerun).toHaveBeenCalledWith("p", 7, "job-17");
});
