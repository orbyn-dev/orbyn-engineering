import { act, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { readFileSync } from "node:fs";
import { join } from "node:path";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { installMockFetch, setViewportWidth } from "../test-support";
import { ApiFailure, api } from "../api/client";
import type { EngineStatus } from "../api/types";
import { createCursorThreadMock } from "../../mock/cursorThread";
import { engines as fixtureEngines, engineTools, projects as fixtureProjects, threads as fixtureThreads } from "../../mock/fixtures";
import { setCursorThreadApi } from "../features/cursorthread";
import { useThreadPulls } from "../features/pulls";
import { DetailsPanel } from "../features/thread/details/DetailsPanel";
import { useExplorer } from "../features/workspace";
import { useWorkspace } from "../product/state/workspace";
import { useUi } from "../product/state/ui";
import { useThreadLogs } from "../product/state/threadLogs";
import { runShellCommand } from "./shell/commands";
import { parseRoute } from "../product/state/route";
import "./routeScreens.test-support";
import { App } from "./App";
import * as threadApi from "../features/thread/api";
import { pullsApi } from "../api/pulls";

beforeEach(() => {
  installMockFetch();
  useExplorer.getState().reset();
  useThreadPulls.setState({ byThread: {} });
  useUi.getState().setPrefs({ welcomeDone: true });
  useUi.setState({ panelOpen: false, panelTab: null, terminalOpen: false, workspaceLayout: "console", detailsHidden: ["usage"] });
  window.location.hash = "#/threads/t-done";
});

afterEach(() => {
  vi.restoreAllMocks();
});

const wait = { timeout: 8000 };
/** The failure `client.ts` throws when the service cannot answer a read: the service’s code, status and sentence. */
const readFailed = () => new ApiFailure("internal", "Orbyn hit an internal error. Check the service log.", 500);
const threadMenu = () => screen.findByRole("button", { name: "Thread menu" }, wait);
const openDetails = async (user: ReturnType<typeof userEvent.setup>) => {
  const button = await threadMenu();
  await user.click(button);
  await user.click(await screen.findByRole("menuitem", { name: "Details" }));
  return button;
};
const activityTab = () => screen.queryByRole("tab", { name: "Activity" });
const card = () => screen.queryByRole("group", { name: "Thread details" });
const panel = () => screen.queryByRole("complementary", { name: "Thread context" });
const appProject = () => fixtureProjects.find((p) => p.id === "p-app")!;
const doneThread = () => fixtureThreads().find((t) => t.id === "t-done")!;
const renderDetails = (thread = doneThread(), project = appProject(), engines: EngineStatus[] = fixtureEngines) => {
  useWorkspace.setState({
    engines: { data: engines, error: null, loading: false },
    projects: { data: fixtureProjects, error: null, loading: false },
  });
  return render(<DetailsPanel thread={thread} project={project} />);
};

describe("the Thread menu Details item and the right panel shell", () => {
  it("opens from Thread menu after Show side panel, leaving Details, Terminal and Memory out of the topbar", async () => {
    setViewportWidth(1400);
    const user = userEvent.setup();
    render(<App />);
    const button = await threadMenu();
    const side = screen.getByRole("button", { name: "Show side panel" });
    expect(screen.queryByRole("button", { name: "Details" })).toBeNull();
    expect(screen.queryByRole("button", { name: "Terminal" })).toBeNull();
    expect(screen.queryByRole("button", { name: "Memory" })).toBeNull();
    expect(side.compareDocumentPosition(button) & Node.DOCUMENT_POSITION_FOLLOWING).toBeTruthy();
    expect(button).toHaveAttribute("data-details-toggle");
    await user.click(button);
    await user.click(await screen.findByRole("menuitem", { name: "Details" }));
    expect(panel()).toBeInTheDocument();
    expect(activityTab()).toHaveAttribute("aria-selected", "true");
    expect(panel()).toContainElement(activityTab());
    expect(screen.queryByRole("dialog", { name: "Thread details" })).toBeNull();
  });

  it("opens the Activity tab inside Thread context when the panel is closed, and Escape closes an overlay panel", async () => {
    setViewportWidth(1000);
    const user = userEvent.setup();
    render(<App />);
    await openDetails(user);
    expect(panel()).toHaveAttribute("data-mode", "overlay");
    expect(activityTab()).toHaveAttribute("aria-selected", "true");
    expect(screen.queryByRole("dialog", { name: "Thread details" })).toBeNull();
    await user.keyboard("{Escape}");
    await waitFor(() => expect(panel()).toBeNull());
    expect(screen.getByRole("button", { name: "Show side panel" })).toHaveFocus();
  });

  it("stays docked on outside clicks and closes via Close side panel", async () => {
    setViewportWidth(1400);
    const user = userEvent.setup();
    render(<App />);
    await openDetails(user);
    expect(activityTab()).toHaveAttribute("aria-selected", "true");
    await user.click(screen.getByRole("heading", { level: 1 }));
    expect(activityTab()).toHaveAttribute("aria-selected", "true");
    await user.click(within(panel()!).getByRole("button", { name: "Close side panel" }));
    await waitFor(() => expect(panel()).toBeNull());
  });

  it("opens Activity as a tab inside the side panel when the side panel is already open", async () => {
    setViewportWidth(1400);
    const user = userEvent.setup();
    render(<App />);
    await user.click(await screen.findByRole("button", { name: "Show side panel" }, wait));
    expect(panel()).not.toBeNull();
    expect(activityTab()).toBeNull();
    await openDetails(user);
    expect(panel()).toContainElement(activityTab());
    expect(activityTab()).toHaveAttribute("aria-selected", "true");
    expect(screen.queryByRole("dialog", { name: "Thread details" })).toBeNull();
    expect(card()).toBeInTheDocument();
    await user.click(screen.getByRole("button", { name: "Events" }));
    expect(card()).toBeNull();
    await openDetails(user);
    expect(card()).toBeInTheDocument();
  });

  it("renders inside the overlay panel on a medium window (1000 px)", async () => {
    setViewportWidth(1000);
    const user = userEvent.setup();
    render(<App />);
    await user.click(await screen.findByRole("button", { name: "Show side panel" }, wait));
    expect(panel()).toHaveAttribute("data-mode", "overlay");
    await openDetails(user);
    expect(panel()).toContainElement(activityTab());
    expect(activityTab()).toHaveAttribute("aria-selected", "true");
    expect(screen.queryByRole("dialog", { name: "Thread details" })).toBeNull();
  });

  it("thread-details-ledger: has no rail beside the thread in Ledger and opens via Thread menu Details", async () => {
    setViewportWidth(1400);
    useUi.setState({ workspaceLayout: "ledger" });
    const user = userEvent.setup();
    const { container } = render(<App />);
    expect(container.querySelector(".thread-main > .details")).toBeNull();
    await openDetails(user);
    expect(panel()).toContainElement(activityTab());
    expect(activityTab()).toHaveAttribute("aria-selected", "true");
  });

  it("opens inside the full-screen sheet with Back to thread on a phone-width window (500 px)", async () => {
    setViewportWidth(500);
    const user = userEvent.setup();
    const { container } = render(<App />);
    await openDetails(user);
    expect(panel()).toHaveAttribute("data-mode", "sheet");
    expect(activityTab()).toHaveAttribute("aria-selected", "true");
    expect(within(panel()!).getByRole("button", { name: "Back to thread" })).toBeVisible();
    expect(container.querySelector(".details-grab")).toBeNull();
    expect(screen.queryByRole("dialog", { name: "Thread details" })).toBeNull();
  });

  it("threadPanel.toggle opens the side panel without opening the Activity tab", async () => {
    setViewportWidth(1400);
    render(<App />);
    await threadMenu();
    act(() => void runShellCommand("threadPanel.toggle", parseRoute(window.location.hash)));
    await waitFor(() => expect(panel()).not.toBeNull());
    expect(activityTab()).toBeNull();
  });

  it("closes the phone sheet when Back to thread or Close side panel is clicked", async () => {
    setViewportWidth(500);
    const user = userEvent.setup();
    render(<App />);
    await openDetails(user);
    expect(panel()).toHaveAttribute("data-mode", "sheet");
    await user.click(within(panel()!).getByRole("button", { name: "Back to thread" }));
    await waitFor(() => expect(panel()).toBeNull());

    await openDetails(user);
    expect(activityTab()).toHaveAttribute("aria-selected", "true");
    await user.click(within(panel()!).getByRole("button", { name: "Close side panel" }));
    await waitFor(() => expect(panel()).toBeNull());
  });

  it("closes the phone sheet when setPanelOpen(false) is called", async () => {
    setViewportWidth(500);
    const user = userEvent.setup();
    render(<App />);
    await openDetails(user);
    expect(panel()).toHaveAttribute("data-mode", "sheet");
    expect(activityTab()).toHaveAttribute("aria-selected", "true");
    act(() => useUi.getState().setPanelOpen(false));
    await waitFor(() => expect(panel()).toBeNull());
  });

  it("participates in the workspace focus cycle via Thread context with no dialog popover", async () => {
    setViewportWidth(1400);
    const user = userEvent.setup();
    render(<App />);
    await openDetails(user);
    expect(screen.queryByRole("dialog", { name: "Thread details" })).toBeNull();
    let reachedPanel = false;
    for (let step = 0; step < 6; step += 1) {
      act(() => void runShellCommand("workspace.focusNext", parseRoute(window.location.hash)));
      if (panel()?.contains(document.activeElement)) {
        reachedPanel = true;
        break;
      }
    }
    expect(reachedPanel).toBe(true);
  });

  it("holds only its rows; the folder path and Delete thread are in the header's thread menu", async () => {
    setViewportWidth(1400);
    const user = userEvent.setup();
    const detailsView = renderDetails();
    expect(within(card()!).queryByText("This computer")).toBeNull();
    expect(within(card()!).queryByRole("button", { name: /Copy folder path/ })).toBeNull();
    detailsView.unmount();

    render(<App />);
    await user.click(await threadMenu());
    const menu = await screen.findByRole("menu", { name: "Thread menu" });
    expect(within(menu).getAllByRole("menuitem").map((item) => item.textContent)).toEqual([
      "Session", "Details", "Terminal", "Memory", "Settle", "Snooze…", "Rename", "Copy folder path", "Export transcript", "Archive", "Delete thread",
    ]);
    await user.click(within(menu).getByRole("menuitem", { name: "Delete thread" }));
    expect(await screen.findByRole("dialog", { name: /Delete “/ })).toBeInTheDocument();
  });

  it("shows the read-only banner for an archived thread", async () => {
    setViewportWidth(1400);
    // Archived on the service itself, so nothing the app reads again can undo it mid-test.
    await api.patchThread("t-done", { archived: true });
    render(<App />);
    expect(await screen.findByText("This thread is archived and read-only.", {}, wait)).toBeInTheDocument();
    expect(screen.queryByRole("textbox", { name: /^Message / })).toBeNull();
  });

  it("switches the composer to the banner when the open thread is archived", async () => {
    setViewportWidth(1400);
    render(<App />);
    expect(await screen.findByRole("textbox", { name: /^Message / }, wait)).toBeInTheDocument();
    await api.patchThread("t-done", { archived: true });
    await act(async () => {
      await useWorkspace.getState().refreshThread("t-done");
    });
    expect(await screen.findByText("This thread is archived and read-only.", {}, wait)).toBeInTheDocument();
    expect(screen.queryByRole("textbox", { name: /^Message / })).toBeNull();
  });
});

describe("DetailsPanel rows", () => {
  it("reads Not reported on the Limits row for a Claude thread and renders no collapse control", () => {
    renderDetails();
    const label = within(card()!).getByText("Limits");
    expect(label.closest(".drow")).toHaveTextContent("Not reported");
    expect(within(card()!).queryByRole("button", { name: /Collapse card|Expand card/ })).toBeNull();
  });

  it("shows one error row with Try again for what could not be read, and the rows that loaded stay", async () => {
    const user = userEvent.setup();
    const diff = vi.spyOn(api, "diff").mockRejectedValue(readFailed());
    const servers = vi.spyOn(threadApi, "listThreadServers").mockRejectedValue(readFailed());
    renderDetails();
    const alert = await within(card()!).findByRole("alert", {}, wait);
    expect(alert).toHaveTextContent("Couldn’t read the details.");
    expect(within(alert).getByRole("button", { name: "Try again" })).toBeEnabled();
    // One row for all that failed, in the place of the first: neither read that failed has a row of its own.
    expect(within(card()!).getAllByRole("alert")).toHaveLength(1);
    expect(within(card()!).queryByText("Changes")).toBeNull();
    expect(within(card()!).queryByText("Local servers")).toBeNull();
    expect(within(card()!).getByText("Limits")).toBeInTheDocument();
    // Try again reads both failed rows again, and both come back.
    diff.mockResolvedValue([]);
    servers.mockResolvedValue([]);
    await user.click(within(alert).getByRole("button", { name: "Try again" }));
    await waitFor(() => expect(within(card()!).queryByRole("alert")).toBeNull());
    expect(within(card()!).getByText("Changes")).toBeInTheDocument();
    expect(within(card()!).getByText("No changes")).toBeInTheDocument();
    expect(within(card()!).getByText("Local servers")).toBeInTheDocument();
    expect(within(card()!).getByText("None running")).toBeInTheDocument();
  });

  it("keeps the Changes counts already read when a later read of the diff fails", async () => {
    const diff = vi.spyOn(api, "diff").mockResolvedValue([{ path: "a.ts", additions: 4, deletions: 3 }] as never);
    renderDetails();
    expect(await within(card()!).findByText("· 1 file", { exact: false }, wait)).toBeInTheDocument();
    diff.mockRejectedValue(readFailed());
    const before = diff.mock.calls.length;
    act(() => useThreadLogs.setState((state) => ({ diffVersion: { ...state.diffVersion, "t-done": (state.diffVersion["t-done"] ?? 0) + 1 } })));
    await waitFor(() => expect(diff.mock.calls.length).toBeGreaterThan(before));
    await act(async () => { await Promise.resolve(); await Promise.resolve(); await Promise.resolve(); });
    // The last good read stays with what it said, and no error row or its retry appears over it.
    expect(within(card()!).queryByRole("alert")).toBeNull();
    expect(within(card()!).queryByText("Couldn’t read the details.")).toBeNull();
    expect(within(card()!).getByText("+4")).toBeInTheDocument();
    expect(within(card()!).getByText("−3")).toBeInTheDocument();
    expect(within(card()!).getByText("· 1 file", { exact: false })).toBeInTheDocument();
  });

  it("shows Untrusted folder without an error banner when the project is untrusted or diff returns 403 folder_untrusted", async () => {
    const diffSpy = vi.spyOn(api, "diff");
    const untrustedView = renderDetails(doneThread(), { ...appProject(), trusted: false });
    expect(await within(card()!).findByText("Untrusted folder", {}, wait)).toBeInTheDocument();
    expect(within(card()!).queryByText("Couldn’t read the details.")).toBeNull();
    expect(within(card()!).queryByRole("alert")).toBeNull();
    expect(within(card()!).queryByRole("button", { name: /^Changes/ })).toBeNull();
    expect(diffSpy).not.toHaveBeenCalled();
    untrustedView.unmount();
    diffSpy.mockRestore();

    // Even if project.trusted is stale/true, a 403 folder_untrusted response renders Untrusted folder without ReadError.
    vi.spyOn(api, "diff").mockRejectedValue(new ApiFailure("folder_untrusted", "Trust this folder before running an engine in it.", 403));
    renderDetails();
    expect(await within(card()!).findByText("Untrusted folder", {}, wait)).toBeInTheDocument();
    expect(within(card()!).queryByText("Couldn’t read the details.")).toBeNull();
    expect(within(card()!).queryByRole("alert")).toBeNull();
    expect(within(card()!).queryByRole("button", { name: /^Changes/ })).toBeNull();
  });

  it("thread-details-empty: says so in quiet words, with no chevron, for a row with nothing to show", async () => {
    vi.spyOn(api, "diff").mockResolvedValue([]);
    vi.spyOn(threadApi, "listThreadServers").mockResolvedValue([]);
    vi.spyOn(threadApi, "listThreadScripts").mockResolvedValue({ scripts: [] } as never);
    vi.spyOn(threadApi, "listScheduledTasks").mockResolvedValue([]);
    vi.spyOn(pullsApi, "linked").mockResolvedValue([]);
    vi.spyOn(pullsApi, "watches").mockResolvedValue([]);
    renderDetails();
    expect(await within(card()!).findByText("No changes", {}, wait)).toBeInTheDocument();
    expect(within(card()!).getByText("None running")).toBeInTheDocument();
    expect(within(card()!).getByText("None in this project")).toBeInTheDocument();
    expect(await within(card()!).findByText("No pull request yet", {}, wait)).toBeInTheDocument();
    expect(within(card()!).getByRole("button", { name: "Link by number" })).toBeInTheDocument();
    expect(await within(card()!).findByText("None on this thread", {}, wait)).toBeInTheDocument();
    expect(within(card()!).getByText("Limits").closest(".drow")).toHaveTextContent("Not reported");
    expect(within(card()!).getByRole("button", { name: /^Changes/ }).querySelector("svg:last-child:not(:first-child)")).toBeNull();
  });

  it("thread-details-scripts: expands Scripts on Enter to each script with a Run button", async () => {
    const user = userEvent.setup();
    vi.spyOn(threadApi, "listThreadScripts").mockResolvedValue({ scripts: [{ name: "dev", command: "vite --port 5173" }, { name: "lint", command: "eslint ." }] } as never);
    renderDetails();
    const row = await within(card()!).findByRole("button", { name: /Scripts/ }, wait);
    expect(row).toHaveAttribute("aria-expanded", "false");
    row.focus();
    await user.keyboard("{Enter}");
    expect(row).toHaveAttribute("aria-expanded", "true");
    expect(within(card()!).getByRole("button", { name: "Run dev" })).toBeInTheDocument();
    expect(within(card()!).getByRole("button", { name: "Run lint" })).toBeInTheDocument();
  });

  it("thread-details-menu: opens the Rows menu on a right-click, and each row toggles at once with the menu still open", async () => {
    const user = userEvent.setup();
    renderDetails();
    await user.pointer({ keys: "[MouseRight]", target: within(card()!).getByText("Limits") });
    const usage = await screen.findByRole("menuitemcheckbox", { name: "Usage" });
    expect(usage).toHaveAttribute("aria-checked", "false");
    await user.click(usage);
    expect(screen.getByRole("menuitemcheckbox", { name: "Usage" })).toHaveAttribute("aria-checked", "true");
    expect(screen.getByRole("menu", { name: "Thread details rows" })).toBeInTheDocument();
    await user.click(screen.getByRole("menuitemcheckbox", { name: "Usage" }));
    expect(screen.getByRole("menuitemcheckbox", { name: "Usage" })).toHaveAttribute("aria-checked", "false");
  });

  it("thread-details: lists Changes, Pull requests, Local servers, Limits and Scripts in the card's order with what each reads", async () => {
    vi.spyOn(api, "diff").mockResolvedValue([{ path: "a.ts", additions: 3, deletions: 1 }, { path: "b.ts", additions: 1, deletions: 2 }] as never);
    vi.spyOn(pullsApi, "linked").mockResolvedValue([
      {
        number: 142, title: "Return to the page people came from", url: "https://github.com/acme/orbyn/pull/142", state: "open", head: "fix/login", base: "main",
        author: "ada", draft: false, updated_at: null, labels: [], review_state: null, checks_state: "pass",
        checks: { total: 4, passing: 4, failing: 0, running: 0, failing_names: [] },
      },
    ] as never);
    vi.spyOn(pullsApi, "watches").mockResolvedValue([]);
    vi.spyOn(pullsApi, "detail").mockResolvedValue({ mergeable: "mergeable" } as never);
    vi.spyOn(threadApi, "listThreadServers").mockResolvedValue([{ port: 5173, pid: 1, process: "node", in_checkout: true }] as never);
    vi.spyOn(threadApi, "listThreadScripts").mockResolvedValue({
      scripts: [
        { name: "dev", command: "vite --port 5173" },
        { name: "typecheck", command: "tsc --noEmit" },
        { name: "lint", command: "eslint ." },
        { name: "build", command: "vite build" },
      ],
    } as never);
    renderDetails();
    expect(await within(card()!).findByText("4 scripts", {}, wait)).toBeInTheDocument();
    expect(within(card()!).getByText("dev · typecheck · lint · build")).toBeInTheDocument();
    expect(await within(card()!).findByText("· 2 files", { exact: false }, wait)).toBeInTheDocument();
    expect(within(card()!).getByText("+4")).toBeInTheDocument();
    expect(within(card()!).getByText("−3")).toBeInTheDocument();
    expect(await within(card()!).findByText("#142", {}, wait)).toBeInTheDocument();
    expect(within(card()!).getByText("Open")).toBeInTheDocument();
    expect(await within(card()!).findByText("localhost:5173", {}, wait)).toBeInTheDocument();
    expect(within(card()!).getByText("Limits").closest(".drow")).toHaveTextContent("Not reported");
    const shown = ["Changes", "Pull requests", "Local servers", "Limits", "Scripts"];
    const labels = [...card()!.querySelectorAll(".dl")].map((label) => label.textContent ?? "").filter((label) => shown.includes(label));
    expect(labels).toEqual(shown);
  });

  it("thread-details-focus: every row is a button in the tab order, and Enter on Changes switches to the Changes tab", async () => {
    const user = userEvent.setup();
    renderDetails();
    const changes = await within(card()!).findByRole("button", { name: /^Changes/ }, wait);
    const rows = [...card()!.querySelectorAll<HTMLElement>("button.dmain")];
    expect(rows.length).toBeGreaterThan(0);
    expect(rows.every((row) => row.tabIndex >= 0)).toBe(true);
    changes.focus();
    expect(changes).toHaveFocus();
    await user.keyboard("{Enter}");
    expect(useUi.getState().panelOpen).toBe(true);
    expect(useUi.getState().panelTab).toBe("diff");
  });

  it("acp-details-popover: shows the standard rows for an ACP agent thread with no protocol row", async () => {
    const goose: EngineStatus = {
      ...fixtureEngines[0]!,
      id: "goose",
      name: "Goose",
      tier: "acp",
      version: "1.4.0",
      latest: null,
      auth: "not_applicable",
      installer: "unknown",
      update_command: null,
      sign_in_command: null,
      path: "/opt/homebrew/bin/goose",
      account: undefined,
    };
    const created = { ...doneThread(), id: "t-goose", engine: "goose", title: "Fix login redirect", worktree: { path: "/repo/orbyn", branch: "fix/login", base: "main" } };
    const readyTools = {
      ...engineTools("goose"),
      groups: engineTools("goose").groups.map((group) => ({
        ...group,
        items: group.items.map((item) => ({ ...item, state: "ready" as const, reason: undefined, sign_in_url: undefined })),
      })),
    };
    vi.spyOn(api, "diff").mockResolvedValue([{ path: "a.ts", additions: 3, deletions: 1 }, { path: "b.ts", additions: 1, deletions: 2 }] as never);
    vi.spyOn(pullsApi, "linked").mockResolvedValue([
      {
        number: 142, title: "Return to the page people came from", url: "https://github.com/acme/orbyn/pull/142", state: "open", head: "fix/login", base: "main",
        author: "ada", draft: false, updated_at: null, labels: [], review_state: null, checks_state: "pass",
        checks: { total: 4, passing: 4, failing: 0, running: 0, failing_names: [] },
      },
    ] as never);
    vi.spyOn(pullsApi, "watches").mockResolvedValue([]);
    vi.spyOn(pullsApi, "detail").mockResolvedValue({ mergeable: "mergeable" } as never);
    vi.spyOn(threadApi, "listThreadServers").mockResolvedValue([{ port: 5173, pid: 1, process: "node", in_checkout: true }] as never);
    vi.spyOn(threadApi, "listThreadScripts").mockResolvedValue({
      scripts: [
        { name: "dev", command: "vite --port 5173" },
        { name: "typecheck", command: "tsc --noEmit" },
        { name: "lint", command: "eslint ." },
        { name: "build", command: "vite build" },
      ],
    } as never);
    vi.spyOn(api, "threadTools").mockResolvedValue(readyTools);

    renderDetails(created, appProject(), [...fixtureEngines, goose]);
    const dialog = card()!;
    expect(within(dialog).getByText("Branch")).toBeInTheDocument();
    expect(within(dialog).getByText("fix/login")).toBeInTheDocument();
    expect(await within(dialog).findByText("· 2 files", { exact: false }, wait)).toBeInTheDocument();
    expect(within(dialog).getByText("+4")).toBeInTheDocument();
    expect(within(dialog).getByText("−3")).toBeInTheDocument();
    expect(await within(dialog).findByText("#142", {}, wait)).toBeInTheDocument();
    expect(within(dialog).getByText("Open")).toBeInTheDocument();
    expect(within(dialog).getByText("Automations")).toBeInTheDocument();
    expect(await within(dialog).findByText("10 ready", {}, wait)).toBeInTheDocument();
    const toolsRow = within(dialog).getByRole("button", { name: "Tools" });
    expect(within(toolsRow).getByText("Goose")).toBeInTheDocument();
    expect(await within(dialog).findByText("localhost:5173", {}, wait)).toBeInTheDocument();
    expect(within(dialog).getByText("Limits").closest(".drow")).toHaveTextContent("Not reported");
    expect(await within(dialog).findByText("4 scripts", {}, wait)).toBeInTheDocument();
    expect(within(dialog).getByText("dev · typecheck · lint · build")).toBeInTheDocument();
    expect(await within(dialog).findByText("Open in an outside editor", {}, wait)).toBeInTheDocument();
    expect(within(dialog).queryByText(/Prefers ACP v2|falls back to v1|ACP v2|ACP v1|\bProtocol\b/i)).toBeNull();
  });

  it("unmanaged-thread-details: shows the Engine row with the acknowledged Orbyn sentence before Open in an outside editor, and no approvals row", async () => {
    const kiro: EngineStatus = {
      ...fixtureEngines[0]!,
      id: "kiro",
      name: "Kiro",
      tier: "acp",
      capabilities: {
        ...fixtureEngines[0]!.capabilities,
        managed: false,
        approvals: false,
        permission_modes: ["no_approvals"],
      },
      auth: "unknown",
      installer: "unknown",
      latest: null,
      support: "unknown",
      update_command: null,
      sign_in_command: "kiro-cli login",
      path: "/usr/local/bin/kiro-cli",
      account: undefined,
    };
    setCursorThreadApi(createCursorThreadMock({ acknowledged: true, engines: ["kiro"] }));
    const created = { ...doneThread(), id: "t-kiro", engine: "kiro", title: "Fix login redirect", worktree: { path: "/repo/orbyn", branch: "fix/login", base: "main" } };
    vi.spyOn(api, "diff").mockResolvedValue([{ path: "a.ts", additions: 3, deletions: 1 }, { path: "b.ts", additions: 1, deletions: 2 }] as never);
    vi.spyOn(pullsApi, "linked").mockResolvedValue([]);
    vi.spyOn(pullsApi, "watches").mockResolvedValue([]);
    vi.spyOn(threadApi, "listThreadServers").mockResolvedValue([]);
    vi.spyOn(threadApi, "listThreadScripts").mockResolvedValue({ scripts: [] } as never);
    vi.spyOn(api, "threadTools").mockResolvedValue({
      engine: "kiro",
      source: "check",
      checked_at: "2026-11-08T14:02:00Z",
      reported: false,
      incomplete: false,
      not_reported: [],
      groups: [],
    });
    try {
      renderDetails(created, appProject(), [...fixtureEngines, kiro]);
      const dialog = card()!;
      const engineRow = within(dialog).getByText("Engine").closest(".drow") as HTMLElement;
      expect(engineRow).toHaveTextContent("Kiro");
      const note = await within(engineRow).findByText("Orbyn cannot ask before Kiro acts.", {}, wait);
      expect(note).toHaveClass("wrap");
      expect(note).toHaveAttribute("title", "Orbyn cannot ask before Kiro acts.");
      expect(note).not.toHaveTextContent(/sandbox/i);
      expect(within(engineRow).queryByRole("button")).toBeNull();

      const openRow = (await within(dialog).findByText("Open in an outside editor", {}, wait)).closest(".drow") as HTMLElement;
      expect(engineRow.compareDocumentPosition(openRow) & Node.DOCUMENT_POSITION_FOLLOWING).toBeTruthy();

      const labels = [...dialog.querySelectorAll(".dl")].map((el) => el.textContent ?? "");
      expect(labels).not.toContain("Approvals");
      expect(labels).not.toContain("Mode");
      expect(labels).not.toContain("Access");
      expect(labels).not.toContain("Permissions");

      const detailsCss = readFileSync(join(process.cwd(), "src/styles/detailsCard.css"), "utf8").replace(/\/\*[\s\S]*?\*\//g, "");
      expect(detailsCss).toMatch(/\.drow \.dv small\s*\{[^}]*max-width:\s*min\(190px,\s*100%\)/);
      expect(detailsCss).toMatch(/\.drow \.dv small\.wrap\s*\{[^}]*-webkit-line-clamp:\s*3;[^}]*white-space:\s*normal/);
    } finally {
      setCursorThreadApi(null);
    }
  });
});

describe("Updates no-channel truth (packaged R31/R32)", () => {
    it("treats the R31 packaged no-channel payload as no channel in Maintenance, never up to date or app-updatable", async () => {
      const mock = installMockFetch();
      for (const thread of mock.threads) thread.active_run = null;
      mock.patchUpdates({
        error: "This build has no update channel.",
        app: { ...mock.updates.app, latest: "0.2.0", unconfigured: false, blocked_reason: "Orbyn is up to date.", phase: "available", can_apply: true, release_id: "stale-release-1", notes: "## Stale release\n\n- Should not show" },
      });
      window.location.hash = "#/settings/maintenance";
      render(<App />);
      const group = (await screen.findByRole("heading", { name: "App updates" })).closest("section") as HTMLElement;
      expect(group).toHaveAttribute("data-update-state", "unavailable");
      expect(await within(group).findByText("Updates aren't set up for this build.")).toBeVisible();
      expect(within(group).getByText("This build has no update channel.")).toBeVisible();
      expect(within(group).getByText("0.1.0 · not checked yet")).toBeVisible();
      expect(within(group).getByRole("button", { name: "Check for updates" })).toBeDisabled();
      expect(within(group).queryByText(/up to date/i)).toBeNull();
      expect(within(group).queryByRole("button", { name: /Download update|Restart to update/ })).toBeNull();
      expect(within(group).queryByText(/Stale release|Should not show/)).toBeNull();
      expect(screen.queryByText(/Couldn’t check for updates/)).toBeNull();
      expect(screen.queryByRole("button", { name: "Retry" })).toBeNull();
      const tracks = within(group).getByRole("radiogroup", { name: "Update track" });
      expect(tracks).toHaveAttribute("data-update-track", "unavailable");
      expect(within(tracks).getByRole("radio", { name: /^Stable/ })).toHaveTextContent("Current");
      expect(within(tracks).getByRole("radio", { name: /^Stable/ })).toHaveAttribute("aria-disabled", "true");
      expect(within(tracks).getByRole("radio", { name: /Nightly/ })).toHaveAttribute("aria-disabled", "true");
      expect(screen.getByRole("switch", { name: "Background checks" })).toBeDisabled();
      expect(screen.getByText("On; with no update channel no check runs and no update is offered.")).toBeVisible();
      // The R31 API shape really is the legacy one; the UI treats its exact error as no-channel.
      expect(mock.updates.app.unconfigured).toBe(false);
      expect(mock.updates.error).toBe("This build has no update channel.");
    });

    it("does not offer the app from a stale release when the packaged payload says this build has no channel", async () => {
      const mock = installMockFetch();
      for (const thread of mock.threads) thread.active_run = null;
      mock.patchUpdates({
        error: "This build has no update channel.",
        app: { ...mock.updates.app, latest: "0.2.0", unconfigured: false, blocked_reason: "Orbyn is up to date.", phase: "available", can_apply: true, release_id: "stale-release-1", notes: "## Stale release" },
      });
      const user = userEvent.setup();
      window.location.hash = "#/";
      render(<App />);
      const pill = await screen.findByRole("button", { name: "Updates available: 1 engine, 1 Skills library" });
      expect(pill).not.toHaveTextContent("app");
      await user.click(pill);
      const dialog = await screen.findByRole("dialog", { name: "Update everything" });
      expect(within(dialog).queryByText("Orbyn Engineering")).toBeNull();
      expect(within(dialog).queryByText("Orbyn is up to date.")).toBeNull();
      expect(within(dialog).getByRole("button", { name: "Update everything" })).toBeEnabled();
    });
});
