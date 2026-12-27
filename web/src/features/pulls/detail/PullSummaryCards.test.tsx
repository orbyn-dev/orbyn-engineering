import { PullHost } from "./pullHost";
import { readFileSync } from "node:fs";
import { join } from "node:path";
import { act, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { beforeEach, describe, expect, it, vi } from "vitest";
import { ApiFailure } from "../../../api/client";
import type { PullRequest, PullRequestDetail } from "../../../api/types";
import { useUi } from "../../../product/state/ui";
import { useWorkspace } from "../../../product/state/workspace";
import { Checks, Description, People } from "./PullSummaryCards";
import { PullPageTabs } from "./sections/PullPageBody";
import { PullRepoScope } from "./pullRepo";
import {
  createPullsServer,
  type FakePullsServer,
  makeCheck as check,
  makeRecorder,
  signedOutForge,
} from "./support/fakePullsServer";

const flush = () => act(async () => void (await Promise.resolve()));

let server: FakePullsServer;

beforeEach(() => {
  useUi.setState({ toasts: [], drafts: {} });
  server = createPullsServer();
});

describe("the checks card", () => {
  it("lists every check with its state, description and log, and offers an approval only on a run that waits for one", async () => {
    server.checks = [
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
    ];
    render(<Checks projectId="p" number={7} />);
    expect(await screen.findByText("e2e (macOS)")).toBeInTheDocument();
    expect(screen.getByRole("img", { name: "Passing" })).toBeInTheDocument();
    expect(screen.getByRole("img", { name: "Failing" })).toBeInTheDocument();
    // Three checks are pending: two show the pending mark, the third says it too.
    expect(screen.getAllByRole("img", { name: "Pending" })).toHaveLength(3);
    expect(screen.getByText("login ignores unsafe next values")).toBeInTheDocument();
    expect(screen.getByRole("link", { name: "Open e2e (macOS)" })).toHaveAttribute("href", "https://example.com/log");
    expect(screen.getAllByRole("button", { name: /^Approve workflow:/ })).toHaveLength(1);
    expect(screen.getByRole("button", { name: "Approve workflow: fork workflow" })).toBeInTheDocument();
    expect(server.calls("GET", "/api/projects/p/pulls/7/checks")).toHaveLength(1);
  });

  it("shows loading, empty, and retryable error states for GitHub checks instead of a blank panel", async () => {
    const github = { forge: "github", pull: { url: "https://github.com/o/r/pull/7", number: 7 } } as PullRequestDetail;
    const pending = server.defer("GET", "/api/projects/p/pulls/7/checks", { once: true });
    const first = render(<PullHost.Provider value={github}><Checks projectId="p" number={7} /></PullHost.Provider>);
    await flush();
    expect(screen.getByRole("status")).toHaveTextContent("Loading checks");
    await act(async () => pending.resolveJson([]));
    expect(screen.getByRole("heading", { name: "Checks" })).toBeVisible();
    expect(screen.getByText("No checks reported for this pull request.")).toBeVisible();
    first.unmount();

    server.fail("GET", "/api/projects/p/pulls/7/checks", 503, "unavailable", "GitHub timed out.", { once: true });
    server.checks = [check({ name: "ci", state: "pass" })];
    const user = userEvent.setup();
    render(<PullHost.Provider value={github}><Checks projectId="p" number={7} /></PullHost.Provider>);
    expect(await screen.findByText("Checks unavailable")).toBeVisible();
    await user.click(screen.getByRole("button", { name: "Retry" }));
    expect(await screen.findByText("ci")).toBeVisible();
  });

  it("approves a waiting run, says so and reads the checks again", async () => {
    server.checks = [
      check({
        name: "Deploy",
        state: "pending",
        description: "Waiting for approval",
        url: "https://github.com/o/r/actions/runs/9911",
      }),
    ];
    const user = userEvent.setup();
    render(<Checks projectId="p" number={7} />);
    await user.click(await screen.findByRole("button", { name: "Approve workflow: Deploy" }));
    expect(server.calls("POST", "/api/projects/p/workflows/9911/approve")).toHaveLength(1);
    expect(useUi.getState().toasts.map((toast) => toast.text)).toEqual(["Workflow approved"]);
    await waitFor(() => expect(server.calls("GET", "/api/projects/p/pulls/7/checks")).toHaveLength(2));
  });

  it("says it could not approve the run, and keeps the waiting check on screen", async () => {
    server.checks = [
      check({
        name: "Deploy",
        state: "pending",
        description: "Waiting for approval",
        url: "https://github.com/o/r/actions/runs/404",
      }),
    ];
    server.fail("POST", "/api/projects/p/workflows/404/approve", 403, "forbidden", "GitHub said no.");
    const user = userEvent.setup();
    render(<Checks projectId="p" number={7} />);
    await user.click(await screen.findByRole("button", { name: "Approve workflow: Deploy" }));
    expect(useUi.getState().toasts.map((toast) => toast.text)).toEqual(["Couldn't approve it. GitHub said no."]);
    expect(screen.getByRole("button", { name: "Approve workflow: Deploy" })).toBeInTheDocument();
  });

  it("confirms once before re-running a failing workflow run, reloads checks, and handles errors", async () => {
    server.checks = [
      check({ name: "e2e", state: "fail", url: "https://github.com/o/r/actions/runs/555" }),
      check({ name: "external", state: "fail", url: "https://example.com/log" }),
    ];
    const user = userEvent.setup();
    render(<Checks projectId="p" number={7} />);
    expect(await screen.findByText("e2e")).toBeInTheDocument();
    expect(screen.getAllByRole("button", { name: /^Re-run / })).toHaveLength(1);
    await user.click(screen.getByRole("button", { name: "Re-run e2e" }));
    expect(server.calls("POST", "/api/projects/p/pulls/7/checks/rerun")).toHaveLength(0);
    const dialog = screen.getByRole("dialog", { hidden: true });
    expect(within(dialog).getByText("Re-run e2e?")).toBeInTheDocument();
    await user.click(within(dialog).getByRole("button", { name: "Re-run" }));
    expect(server.lastCall("POST", "/api/projects/p/pulls/7/checks/rerun")?.body).toEqual({ check: "e2e" });
    expect(useUi.getState().toasts.map((toast) => toast.text)).toEqual(["Re-run started"]);
    await waitFor(() => expect(server.calls("GET", "/api/projects/p/pulls/7/checks")).toHaveLength(2));

    server.fail("POST", "/api/projects/p/pulls/7/checks/rerun", 403, "forbidden", "Refused.", { once: true });
    await user.click(screen.getByRole("button", { name: "Re-run e2e" }));
    await user.click(within(screen.getByRole("dialog", { hidden: true })).getByRole("button", { name: "Re-run" }));
    expect(useUi.getState().toasts.map((toast) => toast.text)).toContain("Couldn't re-run it. Refused.");
  });

  it("disables Re-run with a tooltip when without a forge write token", async () => {
    server.forges = [signedOutForge()];
    server.checks = [check({ name: "e2e", state: "fail", url: "https://github.com/o/r/actions/runs/555" })];
    render(<Checks projectId="p" number={7} />);
    const button = await screen.findByRole("button", { name: "Re-run e2e" });
    expect(button).toBeDisabled();
    expect(button).toHaveAttribute("title", "Sign in to the forge to re-run checks");
  });

  it("opens a pre-seeded thread without auto-sending on Fix in a thread", async () => {
    const refreshAll = makeRecorder(() => Promise.resolve());
    useWorkspace.setState({
      engines: { status: "ready", data: [{ id: "codex", name: "Codex", installed: true }], error: null },
      refreshAll,
      threads: {},
    } as never);
    window.location.hash = "";
    server.checks = [
      check({ name: "unit", state: "fail", description: "assert failed", url: "https://github.com/o/r/actions/runs/77" }),
    ];
    server.createdThread = { id: "t-check", project_id: "p" } as never;
    const user = userEvent.setup();
    render(<Checks projectId="p" number={7} pull={{ title: "Fix login" } as PullRequest} />);
    await user.click(await screen.findByRole("button", { name: "Fix in a thread: unit" }));
    expect(server.lastCall("POST", "/api/threads")?.body).toEqual(
      expect.objectContaining({ project_id: "p", engine: "codex", title: "Fix unit on #7" }),
    );
    expect(server.calls("POST", /^\/api\/threads\/[^/]+\/runs$/)).toHaveLength(0);
    expect(useUi.getState().drafts["t-check"]).toContain("Fix login");
    expect(useUi.getState().drafts["t-check"]).toContain("Check: unit");
    expect(useUi.getState().drafts["t-check"]).toContain("Failure summary: assert failed");
    expect(useUi.getState().drafts["t-check"]).toContain("Log: https://github.com/o/r/actions/runs/77");
    expect(window.location.hash).toBe("#/threads/t-check");
  });

  it("asks to install an engine before Fix in a thread when none is installed", async () => {
    useWorkspace.setState({ engines: { status: "ready", data: [], error: null }, refreshAll: makeRecorder() } as never);
    server.checks = [check({ name: "unit", state: "fail" })];
    const user = userEvent.setup();
    render(<Checks projectId="p" number={7} />);
    await user.click(await screen.findByRole("button", { name: "Fix in a thread: unit" }));
    expect(server.calls("POST", "/api/threads")).toHaveLength(0);
    expect(useUi.getState().toasts.map((toast) => toast.text)).toEqual(["Install an engine first."]);
  });

  it("loads a failing workflow check log on demand, copies it, handles errors and toggles closed", async () => {
    server.checks = [
      check({ name: "lint", state: "pass" }),
      check({ name: "e2e", state: "fail", url: "https://github.com/o/r/actions/runs/555" }),
      check({ name: "external", state: "fail", url: "https://example.com/log" }),
    ];
    const firstLog = server.defer("GET", "/api/projects/p/pulls/7/checks/log", { once: true });
    server.fail("GET", "/api/projects/p/pulls/7/checks/log", 502, "bad_gateway", "Could not read log.", { once: true });
    server.checkLogs["e2e"] = { check: "e2e", log: "" };

    const user = userEvent.setup();
    const writeText = makeRecorder(async (_text: string) => undefined);
    Object.defineProperty(navigator, "clipboard", { value: { writeText }, configurable: true });

    render(<Checks projectId="p" number={7} />);
    const viewButtons = await screen.findAllByRole("button", { name: /^View log:/ });
    expect(viewButtons).toHaveLength(1);
    expect(viewButtons[0]).toHaveAccessibleName("View log: e2e");
    expect(viewButtons[0]).toHaveAttribute("aria-expanded", "false");
    expect(server.calls("GET", "/api/projects/p/pulls/7/checks/log")).toHaveLength(0);

    await user.click(viewButtons[0]!);
    expect(server.lastCall("GET", "/api/projects/p/pulls/7/checks/log")?.query.get("check")).toBe("e2e");
    const hideButton = screen.getByRole("button", { name: "Hide log: e2e" });
    expect(hideButton).toHaveAttribute("aria-expanded", "true");
    expect(screen.getByRole("status")).toHaveTextContent("Loading e2e log");

    await act(async () => firstLog.resolveJson({ check: "e2e", log: "FAIL src/login.test.ts\nAssertionError" }));
    const pre = await screen.findByLabelText("e2e log");
    expect(pre.closest(".pull-check-log-frame")).not.toBeNull();
    expect(pre).toHaveTextContent("FAIL src/login.test.ts");
    expect(pre).toHaveAttribute("tabindex", "0");

    await user.click(screen.getByRole("button", { name: "Copy log" }));
    expect(writeText.last()).toEqual(["FAIL src/login.test.ts\nAssertionError"]);
    await waitFor(() =>
      expect(useUi.getState().toasts.map((toast) => toast.text)).toContain("Log copied"),
    );

    await user.click(hideButton);
    expect(screen.queryByLabelText("e2e log")).toBeNull();
    expect(screen.getByRole("button", { name: "View log: e2e" })).toHaveAttribute("aria-expanded", "false");

    // Load failure shows the error and Try again; retrying with an empty log shows the fallback message.
    await user.click(screen.getByRole("button", { name: "View log: e2e" }));
    const alert = await screen.findByRole("alert");
    expect(alert).toHaveTextContent("Could not read log.");
    await user.click(within(alert).getByRole("button", { name: "Try again" }));
    expect(await screen.findByLabelText("e2e log")).toHaveTextContent("No failed log output.");
  });

  it("ignores stale log responses when hiding or switching checks and preserves repo_id", async () => {
    server.checks = [
      check({ name: "unit", state: "fail", url: "https://github.com/o/r/actions/runs/111" }),
      check({ name: "e2e", state: "fail", url: "https://github.com/o/r/actions/runs/222" }),
    ];
    const unitLog = server.defer("GET", "/api/projects/p/pulls/7/checks/log", { once: true });
    const e2eLog = server.defer("GET", "/api/projects/p/pulls/7/checks/log", { once: true });

    const user = userEvent.setup();
    render(
      <PullRepoScope repoId="r2">
        <Checks projectId="p" number={7} />
      </PullRepoScope>,
    );
    const buttons = await screen.findAllByRole("button", { name: /^View log:/ });
    await user.click(buttons[0]!);
    const first = server.calls("GET", "/api/projects/p/pulls/7/checks/log")[0]!;
    expect(first.query.get("check")).toBe("unit");
    expect(first.query.get("repo_id")).toBe("r2");

    await user.click(buttons[1]!);
    const second = server.calls("GET", "/api/projects/p/pulls/7/checks/log")[1]!;
    expect(second.query.get("check")).toBe("e2e");
    expect(second.query.get("repo_id")).toBe("r2");

    await act(async () => unitLog.resolveJson({ check: "unit", log: "stale unit log" }));
    expect(screen.queryByText("stale unit log")).toBeNull();

    await act(async () => e2eLog.resolveJson({ check: "e2e", log: "fresh e2e log" }));
    expect(await screen.findByLabelText("e2e log")).toHaveTextContent("fresh e2e log");
  });
});

describe("the people card", () => {
  const people = async (
    chosen: string[],
    load: (signal: AbortSignal) => Promise<{ name: string }[]>,
    save = makeRecorder(async (_add: string[], _remove: string[]) => undefined),
  ) => {
    render(<People title="Reviewers" chosen={chosen} load={load} save={save} refreshTopic="pull-people:p" />);
    await screen.findByText("Reviewers");
    return save;
  };

  it("shows the chosen people, and adds or removes one from the menu", async () => {
    const user = userEvent.setup();
    const save = makeRecorder(async (_add: string[], _remove: string[]) => undefined);
    const load = makeRecorder(async (_signal: AbortSignal) => [{ name: "sam" }, { name: "riley" }]);
    await people(["sam"], load, save);
    expect(screen.getByText("sam")).toBeInTheDocument();
    const opener = screen.getByRole("button", { name: "Change reviewers" });
    await user.click(opener);
    const menu = await screen.findByRole("menu", { name: "Reviewers" });
    const sam = within(menu).getByRole("menuitem", { name: "sam" });
    expect(sam).toHaveAttribute("aria-current", "true");
    await user.click(within(menu).getByRole("menuitem", { name: "riley" }));
    expect(save.last()).toEqual([["riley"], []]);

    await user.click(opener);
    const again = await screen.findByRole("menu", { name: "Reviewers" });
    await user.click(within(again).getByRole("menuitem", { name: "sam" }));
    expect(save.last()).toEqual([[], ["sam"]]);
    expect(load.calls.length).toBeGreaterThan(0);
  });

  it("says it could not change the people", async () => {
    const user = userEvent.setup();
    const save = makeRecorder(async (_add: string[], _remove: string[]) => {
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
    render(<Description detail={detail("Fixes the redirect.")} projectId="p" onSave={makeRecorder(async () => undefined)} />);
    expect(screen.getByText("Fixes the redirect.")).toBeInTheDocument();
    expect(screen.getByRole("button", { name: "Edit description" })).toBeInTheDocument();
  });

  it("says when there is no description", () => {
    render(<Description detail={detail("")} projectId="p" onSave={makeRecorder(async () => undefined)} />);
    expect(screen.getByText("No description provided.")).toBeInTheDocument();
  });

  it("saves the edited description and closes the editor", async () => {
    const onSave = makeRecorder(async (_body: string) => undefined);
    const user = userEvent.setup();
    render(<Description detail={detail("Old words.")} projectId="p" onSave={onSave} />);
    await user.click(screen.getByRole("button", { name: "Edit description" }));
    const editor = screen.getByRole("textbox", { name: "Description" });
    expect(editor).toHaveValue("Old words.");
    await user.clear(editor);
    await user.type(editor, "New words.");
    await user.click(screen.getByRole("button", { name: "Save description" }));
    expect(onSave.last()).toEqual(["New words."]);
    await waitFor(() => expect(screen.queryByRole("textbox", { name: "Description" })).toBeNull());
    expect(screen.getByText("Old words.")).toBeInTheDocument();
  });

  it("cancels the editor without saving", async () => {
    const onSave = makeRecorder(async (_body: string) => undefined);
    const user = userEvent.setup();
    render(<Description detail={detail("Old words.")} projectId="p" onSave={onSave} />);
    await user.click(screen.getByRole("button", { name: "Edit description" }));
    await user.clear(screen.getByRole("textbox", { name: "Description" }));
    await user.type(screen.getByRole("textbox", { name: "Description" }), "Discarded.");
    await user.click(screen.getByRole("button", { name: "Cancel" }));
    expect(screen.queryByRole("textbox", { name: "Description" })).toBeNull();
    expect(onSave.calls).toHaveLength(0);
    expect(screen.getByText("Old words.")).toBeInTheDocument();
  });
});

it("uses only verified Forgejo job selectors and explains dependent reruns", async () => {
  server.checks = [
    check({ name: "unit", state: "fail", action_selector: "job-17", can_view_log: true, can_rerun: true }),
    check({ name: "external", state: "fail", url: "https://code.example.org/other/actions/runs/22" }),
    check({ name: "external approval", state: "pending", description: "awaiting approval", url: "https://code.example.org/other/actions/runs/23" }),
  ];
  server.checkLogs["job-17"] = { check: "unit", log: "One failure" };
  const user = userEvent.setup();
  render(<PullHost.Provider value={{ forge: "forgejo" } as PullRequestDetail}><Checks projectId="p" number={7} /></PullHost.Provider>);
  await user.click(await screen.findByRole("button", { name: "View log: unit" }));
  expect(server.lastCall("GET", "/api/projects/p/pulls/7/checks/log")?.query.get("check")).toBe("job-17");
  expect(screen.queryByRole("button", { name: /^Approve workflow/ })).toBeNull();
  await user.click(screen.getByRole("button", { name: "Re-run unit" }));
  const dialog = screen.getByRole("dialog", { hidden: true });
  expect(within(dialog).getByText(/jobs that depend on unit/)).toBeVisible();
  await user.click(within(dialog).getByRole("button", { name: "Re-run" }));
  expect(server.lastCall("POST", "/api/projects/p/pulls/7/checks/rerun")?.body).toEqual({ check: "job-17" });
});

it("focuses Description on open, cancels on Escape, guards duplicate saves, and preserves external focus", async () => {
  let finish!: () => void;
  const onSave = vi.fn(() => new Promise<void>((r) => { finish = r; }));
  const parentKey = vi.fn();
  const user = userEvent.setup();
  render(
    <div onKeyDown={parentKey}>
      <button type="button">Outside</button>
      <Description detail={{ body: "Old body" } as PullRequestDetail} projectId="p" onSave={onSave} />
    </div>,
  );
  await user.click(screen.getByRole("button", { name: "Edit description" }));
  expect(screen.getByRole("textbox", { name: "Description" })).toHaveFocus();
  await user.keyboard("{Escape}");
  expect(screen.getByRole("button", { name: "Edit description" })).toHaveFocus();
  expect(parentKey).not.toHaveBeenCalled();

  await user.click(screen.getByRole("button", { name: "Edit description" }));
  const save = screen.getByRole("button", { name: "Save description" });
  await user.click(save);
  await user.click(save);
  expect(onSave).toHaveBeenCalledTimes(1);
  expect(save).toBeDisabled();
  await user.keyboard("{Escape}");
  expect(screen.getByRole("textbox", { name: "Description" })).toBeInTheDocument();
  const outside = screen.getByRole("button", { name: "Outside" });
  outside.focus();
  await act(async () => { finish(); });
  await waitFor(() => expect(screen.queryByRole("textbox", { name: "Description" })).toBeNull());
  expect(outside).toHaveFocus();
});

it("wraps check row and failed-banner actions so View log, Re-run, and Fix in a thread stay inside phone viewports", () => {
  const pagesCss = readFileSync(join(__dirname, "../styles/pulls-pages.css"), "utf8");
  const checkRow = pagesCss.match(/\.pull-checks li\s*\{[^}]*\}/)?.[0] ?? "";
  expect(checkRow).toMatch(/flex-wrap:\s*wrap;/);
  expect(checkRow).toMatch(/max-width:\s*100%;/);

  const pullsCss = readFileSync(join(__dirname, "../pulls.css"), "utf8");
  const banner = pullsCss.match(/\.pulls-banner\s*\{[^}]*\}/)?.[0] ?? "";
  const bannerBody = pullsCss.match(/\.pulls-banner > span:not\(\.pulls-banner-end\)\s*\{[^}]*\}/)?.[0] ?? "";
  const bannerEnd = pullsCss.match(/\.pulls-banner-end\s*\{[^}]*\}/)?.[0] ?? "";
  expect(banner).toMatch(/flex-wrap:\s*wrap;/);
  expect(bannerBody).toMatch(/flex:\s*1 1 160px;/);
  expect(bannerBody).toMatch(/min-width:\s*0;/);
  expect(bannerBody).toMatch(/overflow-wrap:\s*anywhere;/);
  expect(bannerEnd).toMatch(/flex-wrap:\s*wrap;/);
});

it("scrolls the active tab into view on deep links, tab-order resolution, tab changes, and resize without moving focus (UX-424, UX-468)", () => {
  const scrollIntoView = vi.fn();
  const originalScrollIntoView = HTMLElement.prototype.scrollIntoView;
  HTMLElement.prototype.scrollIntoView = scrollIntoView;
  try {
    const { rerender } = render(
      <>
        <button type="button">Outside focus</button>
        <PullPageTabs
          tab="run"
          setTab={vi.fn()}
          tabsId="pr-tabs"
          pageOrder={["summary", "guide", "timeline", "code", "checks"]}
          counts={{}}
          additions={10}
          deletions={2}
        />
      </>,
    );
    const outside = screen.getByRole("button", { name: "Outside focus" });
    outside.focus();
    scrollIntoView.mockClear();

    rerender(
      <>
        <button type="button">Outside focus</button>
        <PullPageTabs
          tab="run"
          setTab={vi.fn()}
          tabsId="pr-tabs"
          pageOrder={["summary", "guide", "timeline", "code", "checks", "run"]}
          counts={{}}
          additions={10}
          deletions={2}
        />
      </>,
    );
    const runTab = screen.getByRole("tab", { name: "Run" });
    expect(scrollIntoView).toHaveBeenCalledTimes(1);
    expect(scrollIntoView.mock.instances[0]).toBe(runTab);
    expect(scrollIntoView).toHaveBeenCalledWith({ block: "nearest", inline: "nearest" });
    expect(outside).toHaveFocus();

    scrollIntoView.mockClear();
    fireEvent(window, new Event("resize"));
    expect(scrollIntoView).toHaveBeenCalledTimes(1);
    expect(scrollIntoView.mock.instances[0]).toBe(runTab);

    scrollIntoView.mockClear();
    rerender(
      <>
        <button type="button">Outside focus</button>
        <PullPageTabs
          tab="checks"
          setTab={vi.fn()}
          tabsId="pr-tabs"
          pageOrder={["summary", "guide", "timeline", "code", "checks", "run"]}
          counts={{}}
          additions={10}
          deletions={2}
        />
      </>,
    );
    expect(scrollIntoView).toHaveBeenCalledTimes(1);
    expect(scrollIntoView.mock.instances[0]).toBe(screen.getByRole("tab", { name: "Checks" }));

    const css = readFileSync(join(process.cwd(), "src/features/pulls/pullsWorkspace.css"), "utf8");
    expect(css).toMatch(/\.pull-page-tabs\s*\{[^}]*padding-right:\s*16px;[^}]*scroll-padding-inline:\s*16px;/s);
  } finally {
    HTMLElement.prototype.scrollIntoView = originalScrollIntoView;
  }
});
