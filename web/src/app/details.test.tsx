import { act, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { readFileSync } from "node:fs";
import { join } from "node:path";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { installMockFetch, setViewportWidth } from "../test-support";
import { ApiFailure, api } from "../api/client";
import type { EngineStatus } from "../api/types";
import type { MockApi } from "../../mock/api";
import { createCursorThreadMock } from "../../mock/cursorThread";
import { engines as fixtureEngines, engineTools } from "../../mock/fixtures";
import { setCursorThreadApi } from "../features/cursorthread";
import { useWorkspace } from "../product/state/workspace";
import { useUi } from "../product/state/ui";
import { useThreadLogs } from "../product/state/threadLogs";
import { runShellCommand } from "./shell/commands";
import { parseRoute } from "../product/state/route";
import "./routeScreens.test-support";
import { App } from "./App";
import * as threadApi from "../features/thread/api";
import { pullsApi } from "../api/pulls";

let mock: MockApi;
beforeEach(() => {
  mock = installMockFetch();
  useUi.getState().setPrefs({ welcomeDone: true });
  useUi.setState({ panelOpen: false, panelTab: null, terminalOpen: false, workspaceLayout: "console" });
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
const detailsTab = () => screen.queryByRole("tab", { name: "Details" });
const card = () => screen.queryByRole("group", { name: "Thread details" });
const panel = () => screen.queryByRole("complementary", { name: "Thread context" });

describe("the Thread menu Details item and the Details panel tab", () => {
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
    expect(detailsTab()).toHaveAttribute("aria-selected", "true");
    expect(card()).toBeInTheDocument();
    expect(panel()).toContainElement(card());
    expect(screen.queryByRole("dialog", { name: "Thread details" })).toBeNull();
  });

  it("opens the Details tab inside Thread context when the panel is closed, and Escape closes an overlay panel", async () => {
    setViewportWidth(1000);
    const user = userEvent.setup();
    const { container } = render(<App />);
    await openDetails(user);
    expect(panel()).toHaveAttribute("data-mode", "overlay");
    expect(container.querySelector(".details-panel")).toContainElement(card());
    expect(detailsTab()).toHaveAttribute("aria-selected", "true");
    expect(screen.queryByRole("dialog", { name: "Thread details" })).toBeNull();
    await user.keyboard("{Escape}");
    await waitFor(() => expect(panel()).toBeNull());
    expect(screen.getByRole("button", { name: "Show side panel" })).toHaveFocus();
  });

  it("reads Not reported on the Limits row for a Claude thread, which has no window of its own", async () => {
    setViewportWidth(1400);
    const user = userEvent.setup();
    render(<App />);
    await openDetails(user);
    const label = within(card()!).getByText("Limits");
    expect(label.closest(".drow")).toHaveTextContent("Not reported");
  });

  it("stays docked on outside clicks and closes via Close side panel", async () => {
    setViewportWidth(1400);
    const user = userEvent.setup();
    render(<App />);
    await openDetails(user);
    expect(card()).toBeInTheDocument();
    await user.click(screen.getByRole("heading", { level: 1 }));
    expect(card()).toBeInTheDocument();
    await user.click(within(panel()!).getByRole("button", { name: "Close side panel" }));
    await waitFor(() => expect(panel()).toBeNull());
  });

  it("opens Details as a tab inside the side panel when the side panel is already open", async () => {
    setViewportWidth(1400);
    const user = userEvent.setup();
    const { container } = render(<App />);
    await user.click(await screen.findByRole("button", { name: "Show side panel" }, wait));
    expect(panel()).not.toBeNull();
    expect(card()).toBeNull();
    expect(detailsTab()).toBeNull();
    await openDetails(user);
    expect(container.querySelector(".details-panel")).toContainElement(card());
    expect(panel()).toContainElement(card());
    expect(detailsTab()).toHaveAttribute("aria-selected", "true");
    expect(screen.queryByRole("dialog", { name: "Thread details" })).toBeNull();
    // Choosing Details from Thread menu again toggles the panel closed when Details is active.
    await openDetails(user);
    await waitFor(() => expect(panel()).toBeNull());
  });

  it("renders inside the overlay panel on a medium window (1000 px)", async () => {
    setViewportWidth(1000);
    const user = userEvent.setup();
    render(<App />);
    await user.click(await screen.findByRole("button", { name: "Show side panel" }, wait));
    expect(panel()).toHaveAttribute("data-mode", "overlay");
    await openDetails(user);
    expect(panel()).toContainElement(card());
    expect(detailsTab()).toHaveAttribute("aria-selected", "true");
    expect(screen.queryByRole("dialog", { name: "Thread details" })).toBeNull();
  });

  it("thread-details-ledger: has no rail beside the thread in Ledger and opens via Thread menu Details", async () => {
    setViewportWidth(1400);
    useUi.setState({ workspaceLayout: "ledger" });
    const user = userEvent.setup();
    const { container } = render(<App />);
    expect(container.querySelector(".thread-main > .details")).toBeNull();
    await openDetails(user);
    expect(panel()).toContainElement(card());
    expect(detailsTab()).toHaveAttribute("aria-selected", "true");
  });

  it("opens inside the full-screen sheet with Back to thread on a phone-width window (500 px)", async () => {
    setViewportWidth(500);
    const user = userEvent.setup();
    const { container } = render(<App />);
    await openDetails(user);
    expect(panel()).toHaveAttribute("data-mode", "sheet");
    expect(panel()).toContainElement(card());
    expect(within(panel()!).getByRole("button", { name: "Back to thread" })).toBeVisible();
    expect(container.querySelector(".details-grab")).toBeNull();
    expect(screen.queryByRole("dialog", { name: "Thread details" })).toBeNull();
  });

  it("renders no collapse control inside Thread details", async () => {
    setViewportWidth(1400);
    const user = userEvent.setup();
    render(<App />);
    await openDetails(user);
    expect(detailsTab()).toBeInTheDocument();
    expect(within(card()!).queryByRole("button", { name: /Collapse card|Expand card/ })).toBeNull();
  });

  it("threadPanel.toggle opens the side panel without opening the Details tab", async () => {
    setViewportWidth(1400);
    render(<App />);
    await threadMenu();
    act(() => void runShellCommand("threadPanel.toggle", parseRoute(window.location.hash)));
    await waitFor(() => expect(panel()).not.toBeNull());
    expect(card()).toBeNull();
    expect(detailsTab()).toBeNull();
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
    expect(panel()).toContainElement(card());
    await user.click(within(panel()!).getByRole("button", { name: "Close side panel" }));
    await waitFor(() => expect(panel()).toBeNull());
  });

  it("shows one error row with Try again for what could not be read, and the rows that loaded stay", async () => {
    setViewportWidth(1400);
    const user = userEvent.setup();
    const diff = vi.spyOn(api, "diff").mockRejectedValue(readFailed());
    const servers = vi.spyOn(threadApi, "listThreadServers").mockRejectedValue(readFailed());
    render(<App />);
    await openDetails(user);
    const alert = await within(card()!).findByRole("alert", {}, wait);
    expect(alert).toHaveTextContent("Couldn’t read the details.");
    expect(within(alert).getByRole("button", { name: "Try again" })).toBeEnabled();
    // One row for all that failed, in the place of the first: neither read that failed has a row of its own.
    expect(within(card()!).getAllByRole("alert")).toHaveLength(1);
    expect(within(card()!).queryByText("Changes")).toBeNull();
    expect(within(card()!).queryByText("Local servers")).toBeNull();
    expect(detailsTab()).toHaveAttribute("aria-selected", "true");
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
    setViewportWidth(1400);
    const user = userEvent.setup();
    const diff = vi.spyOn(api, "diff").mockResolvedValue([{ path: "a.ts", additions: 4, deletions: 3 }] as never);
    render(<App />);
    await openDetails(user);
    expect(await within(card()!).findByText("· 1 file", { exact: false }, wait)).toBeInTheDocument();
    diff.mockRejectedValue(readFailed());
    const before = diff.mock.calls.length;
    act(() => useThreadLogs.setState((state) => ({ diffVersion: { ...state.diffVersion, "t-done": (state.diffVersion["t-done"] ?? 0) + 1 } })));
    await waitFor(() => expect(diff.mock.calls.length).toBeGreaterThan(before));
    // Real wait: asserts that nothing more happens after a pause; there is no event to wait for.
    await new Promise((resolve) => setTimeout(resolve, 50));
    // The last good read stays with what it said, and no error row or its retry appears over it.
    expect(within(card()!).queryByRole("alert")).toBeNull();
    expect(within(card()!).queryByText("Couldn’t read the details.")).toBeNull();
    expect(within(card()!).getByText("+4")).toBeInTheDocument();
    expect(within(card()!).getByText("−3")).toBeInTheDocument();
    expect(within(card()!).getByText("· 1 file", { exact: false })).toBeInTheDocument();
  });

  it("shows Untrusted folder without an error banner when the project is untrusted or diff returns 403 folder_untrusted", async () => {
    setViewportWidth(1400);
    const user = userEvent.setup();
    const untrustedProject = await api.addProject("/tmp/untrusted-repo");
    const untrustedThread = await api.createThread({
      project_id: untrustedProject.id,
      engine: "claude",
      model: null,
      title: "Untrusted thread",
      worktree: null,
      skill_profile: null,
    });
    await useWorkspace.getState().refreshAll();
    useWorkspace.getState().putThread(untrustedThread);
    expect(useWorkspace.getState().projects.data?.find((p) => p.id === untrustedProject.id)?.trusted).toBe(false);

    const diffSpy = vi.spyOn(api, "diff");
    window.location.hash = `#/threads/${untrustedThread.id}`;

    const untrustedView = render(<App />);
    expect(await screen.findByRole("heading", { level: 1, name: "Untrusted thread" }, wait)).toBeInTheDocument();
    expect(await screen.findByText(/This folder isn't trusted yet/, {}, wait)).toBeInTheDocument();
    await openDetails(user);
    const firstCard = await screen.findByRole("group", { name: "Thread details" }, wait);
    expect(await within(firstCard).findByText("Untrusted folder", {}, wait)).toBeInTheDocument();
    expect(within(firstCard).queryByText("Couldn’t read the details.")).toBeNull();
    expect(within(firstCard).queryByRole("alert")).toBeNull();
    expect(within(firstCard).queryByRole("button", { name: /^Changes/ })).toBeNull();
    expect(diffSpy).not.toHaveBeenCalled();
    untrustedView.unmount();
    diffSpy.mockRestore();

    // Even if project.trusted is stale/true, a 403 folder_untrusted response renders Untrusted folder without ReadError.
    useUi.setState({ panelOpen: false, panelTab: null, layouts: {} });
    window.location.hash = "#/threads/t-done";
    vi.spyOn(api, "diff").mockRejectedValue(new ApiFailure("folder_untrusted", "Trust this folder before running an engine in it.", 403));
    render(<App />);
    expect(await screen.findByRole("heading", { level: 1, name: "Explain how the event log resumes" }, wait)).toBeInTheDocument();
    await openDetails(user);
    const fallbackCard = await screen.findByRole("group", { name: "Thread details" }, wait);
    expect(await within(fallbackCard).findByText("Untrusted folder", {}, wait)).toBeInTheDocument();
    expect(within(fallbackCard).queryByText("Couldn’t read the details.")).toBeNull();
    expect(within(fallbackCard).queryByRole("alert")).toBeNull();
    expect(within(fallbackCard).queryByRole("button", { name: /^Changes/ })).toBeNull();
  });

  it("closes the phone sheet when setPanelOpen(false) is called", async () => {
    setViewportWidth(500);
    const user = userEvent.setup();
    render(<App />);
    await openDetails(user);
    expect(panel()).toHaveAttribute("data-mode", "sheet");
    expect(panel()).toContainElement(card());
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

  it("thread-details-empty: says so in quiet words, with no chevron, for a row with nothing to show", async () => {
    setViewportWidth(1400);
    const user = userEvent.setup();
    vi.spyOn(api, "diff").mockResolvedValue([]);
    vi.spyOn(threadApi, "listThreadServers").mockResolvedValue([]);
    vi.spyOn(threadApi, "listThreadScripts").mockResolvedValue({ scripts: [] } as never);
    vi.spyOn(threadApi, "listScheduledTasks").mockResolvedValue([]);
    vi.spyOn(pullsApi, "linked").mockResolvedValue([]);
    vi.spyOn(pullsApi, "watches").mockResolvedValue([]);
    render(<App />);
    await openDetails(user);
    expect(await within(card()!).findByText("No changes", {}, wait)).toBeInTheDocument();
    expect(within(card()!).getByText("None running")).toBeInTheDocument();
    expect(within(card()!).getByText("None in this project")).toBeInTheDocument();
    expect(await within(card()!).findByText("No pull request yet", {}, wait)).toBeInTheDocument();
    expect(within(card()!).getByRole("button", { name: "Link by number" })).toBeInTheDocument();
    expect(await within(card()!).findByText("None on this thread", {}, wait)).toBeInTheDocument();
    expect(within(card()!).getByText("Limits").closest(".drow")).toHaveTextContent("Not reported");
    expect(within(card()!).getByRole("button", { name: /^Changes/ }).querySelector("svg:last-child:not(:first-child)")).toBeNull();
  });

  it("thread-details-scripts: expands Scripts on Enter to each script with a Run button, still in the panel", async () => {
    setViewportWidth(1400);
    const user = userEvent.setup();
    vi.spyOn(threadApi, "listThreadScripts").mockResolvedValue({ scripts: [{ name: "dev", command: "vite --port 5173" }, { name: "lint", command: "eslint ." }] } as never);
    render(<App />);
    await openDetails(user);
    const row = await within(card()!).findByRole("button", { name: /Scripts/ }, wait);
    expect(row).toHaveAttribute("aria-expanded", "false");
    row.focus();
    await user.keyboard("{Enter}");
    expect(row).toHaveAttribute("aria-expanded", "true");
    expect(within(card()!).getByRole("button", { name: "Run dev" })).toBeInTheDocument();
    expect(within(card()!).getByRole("button", { name: "Run lint" })).toBeInTheDocument();
    expect(panel()).toBeInTheDocument();
  });

  it("thread-details-menu: opens the Rows menu on a right-click, and each row toggles at once with the menu still open", async () => {
    setViewportWidth(1400);
    const user = userEvent.setup();
    render(<App />);
    await openDetails(user);
    await user.pointer({ keys: "[MouseRight]", target: within(card()!).getByText("Limits") });
    const usage = await screen.findByRole("menuitemcheckbox", { name: "Usage" });
    expect(usage).toHaveAttribute("aria-checked", "false");
    await user.click(usage);
    expect(screen.getByRole("menuitemcheckbox", { name: "Usage" })).toHaveAttribute("aria-checked", "true");
    expect(screen.getByRole("menu", { name: "Thread details rows" })).toBeInTheDocument();
    await user.click(screen.getByRole("menuitemcheckbox", { name: "Usage" }));
    expect(screen.getByRole("menuitemcheckbox", { name: "Usage" })).toHaveAttribute("aria-checked", "false");
  });

  it("holds only its rows; the folder path and Delete thread are in the header's thread menu", async () => {
    setViewportWidth(1400);
    const user = userEvent.setup();
    render(<App />);
    await openDetails(user);
    expect(within(card()!).queryByText("This computer")).toBeNull();
    expect(within(card()!).queryByRole("button", { name: /Copy folder path/ })).toBeNull();
    await user.click(await threadMenu());
    const menu = await screen.findByRole("menu", { name: "Thread menu" });
    expect(within(menu).getAllByRole("menuitem").map((item) => item.textContent)).toEqual([
      "Session", "Details", "Terminal", "Memory", "Settle", "Snooze…", "Rename", "Copy folder path", "Export transcript", "Archive", "Delete thread",
    ]);
    await user.click(within(menu).getByRole("menuitem", { name: "Delete thread" }));
    expect(await screen.findByRole("dialog", { name: /Delete “/ })).toBeInTheDocument();
  });

  it("thread-details: lists Changes, Pull requests, Local servers, Limits and Scripts in the card's order with what each reads", async () => {
    setViewportWidth(1400);
    const user = userEvent.setup();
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
    render(<App />);
    await openDetails(user);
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
    setViewportWidth(1400);
    useUi.setState({ panelOpen: false });
    const user = userEvent.setup();
    render(<App />);
    await openDetails(user);
    const changes = await within(card()!).findByRole("button", { name: /^Changes/ }, wait);
    const rows = [...card()!.querySelectorAll<HTMLElement>("button.dmain")];
    expect(rows.length).toBeGreaterThan(0);
    expect(rows.every((row) => row.tabIndex >= 0)).toBe(true);
    changes.focus();
    expect(changes).toHaveFocus();
    await user.keyboard("{Enter}");
    expect(useUi.getState().panelOpen).toBe(true);
    expect(useUi.getState().panelTab).toBe("diff");
    expect(panel()).toBeInTheDocument();
    expect(screen.getByRole("tab", { name: "Changes" })).toHaveAttribute("aria-selected", "true");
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

  it("acp-details-popover: shows the standard rows for an ACP agent thread with no protocol row and nothing in the thread header", async () => {
    setViewportWidth(1400);
    const user = userEvent.setup();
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
    mock.setEngines([...fixtureEngines, goose]);
    const created = await api.createThread({
      project_id: "p-app",
      engine: "goose",
      model: null,
      title: "Fix login redirect",
      worktree: "fix/login",
      skill_profile: null,
    });
    const readyTools = {
      ...engineTools("goose"),
      groups: engineTools("goose").groups.map((group) => ({
        ...group,
        items: group.items.map((item) => ({ ...item, state: "ready" as const, reason: undefined, sign_in_url: undefined })),
      })),
    };
    const diff = vi.spyOn(api, "diff").mockResolvedValue([{ path: "a.ts", additions: 3, deletions: 1 }, { path: "b.ts", additions: 1, deletions: 2 }] as never);
    const linked = vi.spyOn(pullsApi, "linked").mockResolvedValue([
      {
        number: 142, title: "Return to the page people came from", url: "https://github.com/acme/orbyn/pull/142", state: "open", head: "fix/login", base: "main",
        author: "ada", draft: false, updated_at: null, labels: [], review_state: null, checks_state: "pass",
        checks: { total: 4, passing: 4, failing: 0, running: 0, failing_names: [] },
      },
    ] as never);
    const watches = vi.spyOn(pullsApi, "watches").mockResolvedValue([]);
    const detail = vi.spyOn(pullsApi, "detail").mockResolvedValue({ mergeable: "mergeable" } as never);
    const servers = vi.spyOn(threadApi, "listThreadServers").mockResolvedValue([{ port: 5173, pid: 1, process: "node", in_checkout: true }] as never);
    const scripts = vi.spyOn(threadApi, "listThreadScripts").mockResolvedValue({
      scripts: [
        { name: "dev", command: "vite --port 5173" },
        { name: "typecheck", command: "tsc --noEmit" },
        { name: "lint", command: "eslint ." },
        { name: "build", command: "vite build" },
      ],
    } as never);
    const tools = vi.spyOn(api, "threadTools").mockResolvedValue(readyTools);
    window.location.hash = `#/threads/${created.id}`;
    try {
      render(<App />);
      expect(await screen.findByRole("heading", { level: 1, name: "Fix login redirect" }, wait)).toBeInTheDocument();
      const header = document.querySelector<HTMLElement>(".topbar")!;
      expect(within(header).getByText("fix/login")).toBeInTheDocument();
      expect(within(header).queryByText(/Prefers ACP v2|falls back to v1|ACP v2|ACP v1|\bProtocol\b/i)).toBeNull();
      await openDetails(user);
      const dialog = card()!;
      expect(detailsTab()).toHaveAttribute("aria-selected", "true");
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
    } finally {
      diff.mockRestore();
      linked.mockRestore();
      watches.mockRestore();
      detail.mockRestore();
      servers.mockRestore();
      scripts.mockRestore();
      tools.mockRestore();
    }
  });

  it("unmanaged-thread-details: shows the Engine row with the acknowledged Orbyn sentence before Open in an outside editor, and no approvals row", async () => {
    setViewportWidth(1400);
    const user = userEvent.setup();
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
    mock.setEngines([...fixtureEngines, kiro]);
    setCursorThreadApi(createCursorThreadMock({ acknowledged: true, engines: ["kiro"] }));
    const created = await api.createThread({
      project_id: "p-app",
      engine: "kiro",
      model: null,
      title: "Fix login redirect",
      worktree: "fix/login",
      skill_profile: null,
    });
    const diff = vi.spyOn(api, "diff").mockResolvedValue([{ path: "a.ts", additions: 3, deletions: 1 }, { path: "b.ts", additions: 1, deletions: 2 }] as never);
    const linked = vi.spyOn(pullsApi, "linked").mockResolvedValue([]);
    const watches = vi.spyOn(pullsApi, "watches").mockResolvedValue([]);
    const servers = vi.spyOn(threadApi, "listThreadServers").mockResolvedValue([]);
    const scripts = vi.spyOn(threadApi, "listThreadScripts").mockResolvedValue({ scripts: [] } as never);
    const tools = vi.spyOn(api, "threadTools").mockResolvedValue({
      engine: "kiro",
      source: "check",
      checked_at: "2026-11-08T14:02:00Z",
      reported: false,
      incomplete: false,
      not_reported: [],
      groups: [],
    });
    window.location.hash = `#/threads/${created.id}`;
    try {
      render(<App />);
      expect(await screen.findByRole("heading", { level: 1, name: "Fix login redirect" }, wait)).toBeInTheDocument();
      const context = document.querySelector(".composer-context");
      expect(context).toHaveTextContent("Unmanaged");
      expect(context).toHaveTextContent("Orbyn cannot ask before Kiro acts.");
      expect(screen.queryByRole("button", { name: /^Permissions:/ })).toBeNull();

      await openDetails(user);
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
      diff.mockRestore();
      linked.mockRestore();
      watches.mockRestore();
      servers.mockRestore();
      scripts.mockRestore();
      tools.mockRestore();
    }
  });
});
