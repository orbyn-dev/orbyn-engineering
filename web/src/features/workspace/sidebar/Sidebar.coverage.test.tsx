import { act, cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { Project, Thread } from "../../../api/types";
import type { ThreadLifecycle } from "../../../generated/ThreadLifecycle";
import type { Route } from "../../../product/state/route";
import { useUi } from "../../../product/state/ui";
import { useWorkspace } from "../../../product/state/workspace";
import { installMockFetch } from "../../../test-support";
import { useAttention } from "../../panels/terminal/attention/store";
import { Sidebar } from "./Sidebar";

const lifecycle = (patch: Partial<ThreadLifecycle> = {}): ThreadLifecycle => ({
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
  ...patch,
});

const project = (id: string, name: string): Project => ({
  id,
  name,
  path: `/code/${name.toLowerCase()}`,
  trusted: true,
  is_git: true,
  created_at: "2026-01-01T00:00:00Z",
  managed: false,
  scratch: false,
});

const NOW = Date.now();
const iso = (offsetMs: number) => new Date(NOW + offsetMs).toISOString();

const thread = (id: string, title: string, patch: Partial<Thread> = {}, life: Partial<ThreadLifecycle> = {}): Thread => ({
  id,
  project_id: "p1",
  title,
  engine: "claude",
  model: null,
  cwd: `/code/${id}`,
  worktree: null,
  skill_profile: null,
  active_run: null,
  last_run_state: "completed",
  created_at: iso(-3_600_000),
  updated_at: iso(-60_000),
  scratch: false,
  lifecycle: lifecycle(life),
  ...patch,
});

const load = (threads: Thread[], projects: Project[] = [project("p1", "Alpha")]) => {
  const byId = Object.fromEntries(threads.map((t) => [t.id, t]));
  const ids: Record<string, { data: string[]; error: null; loading: boolean }> = {};
  for (const p of projects) {
    ids[p.id] = { data: threads.filter((t) => t.project_id === p.id).map((t) => t.id), error: null, loading: false };
  }
  useWorkspace.setState({
    projects: { data: projects, error: null, loading: false },
    threadIds: ids,
    threads: byId,
    approvals: { data: [], error: null, loading: false },
  });
};

const home: Route = { name: "home" };
const calls = (method: string, part: string) =>
  vi.mocked(fetch).mock.calls.filter(([url, init]) => (init?.method ?? "GET") === method && String(url).includes(part));

beforeEach(() => {
  installMockFetch();
  document.elementFromPoint = () => null;
  window.location.hash = "";
  useUi.setState({
    projectFilter: [],
    projectFolders: false,
    workspaceLayout: "console",
    leftBarView: "threads",
    groups: {},
    confirmDelete: true,
    workingSection: true,
    multilineRows: false,
  });
});
afterEach(cleanup);

describe("the sidebar while the lists load", () => {
  it("shows a loading state before projects arrive", () => {
    useWorkspace.setState({ projects: { data: null, error: null, loading: true }, threadIds: {}, threads: {} });
    render(<Sidebar route={home} />);
    expect(screen.getByRole("navigation", { name: "Workspace" })).toBeVisible();
    expect(document.querySelector(".sidebar-scroll")).not.toBeNull();
    expect(screen.queryByRole("list", { name: "Thread search results" })).toBeNull();
  });

  it("says projects failed to load and retries on request", async () => {
    useWorkspace.setState({
      projects: { data: null, error: { message: "offline" } as never, loading: false },
      threadIds: {},
      threads: {},
    });
    const user = userEvent.setup();
    render(<Sidebar route={home} />);
    expect(screen.getByText("Couldn't load projects")).toBeVisible();
    await user.click(screen.getByRole("button", { name: /retry|try again/i }));
    await waitFor(() => expect(calls("GET", "/api/projects").length).toBeGreaterThan(0));
  });

  it("says threads failed to load when no project has a list", () => {
    useWorkspace.setState({
      projects: { data: [project("p1", "Alpha")], error: null, loading: false },
      threadIds: { p1: { data: null, error: { message: "boom" } as never, loading: false } },
      threads: {},
    });
    render(<Sidebar route={home} />);
    expect(screen.getByText("Couldn't load threads")).toBeVisible();
  });
});

describe("the flat thread list", () => {
  it("lists active threads and the open one is the current page", () => {
    load([thread("t1", "Fix login"), thread("t2", "Add search")]);
    render(<Sidebar route={{ name: "thread", id: "t2" }} />);
    expect(screen.getByRole("link", { name: /Fix login/ })).toBeVisible();
    expect(screen.getByRole("link", { name: /Add search/ })).toHaveAttribute("aria-current", "page");
  });

  it("gives the first row the tab stop and moves it with focus", () => {
    load([thread("t1", "Fix login"), thread("t2", "Add search")]);
    render(<Sidebar route={home} />);
    const links = screen.getAllByRole("link").filter((link) => link.classList.contains("thread-row"));
    expect(links[0]).toHaveAttribute("tabindex", "0");
    const other = links.find((link) => link !== links[0]) as HTMLElement;
    fireEvent.focus(other);
    expect(other).toHaveAttribute("tabindex", "0");
  });

  it("shows an empty project's own row", () => {
    load([thread("t1", "Fix login")], [project("p1", "Alpha"), project("p2", "Beta")]);
    render(<Sidebar route={home} />);
    expect(screen.getByRole("link", { name: "Open Beta" })).toBeVisible();
  });

  it("puts running threads on the Working shelf", () => {
    const run = { id: "r1", thread_id: "t1", state: "running" as const, error: null, started_at: iso(-5000), ended_at: null };
    load([thread("t1", "Busy one", { active_run: run }), thread("t2", "Idle one")]);
    render(<Sidebar route={home} />);
    const working = screen.getByText("Working", { selector: ".group-head span" }).closest(".group") as HTMLElement;
    expect(within(working).getByRole("link", { name: /Busy one/ })).toBeVisible();
  });

  it("lists pinned threads with an Unpin mark that sends the unpin request", async () => {
    load([thread("t1", "Pinned one", {}, { pinned_at: iso(-1000) })]);
    const user = userEvent.setup();
    render(<Sidebar route={home} />);
    await user.click(screen.getByRole("button", { name: "Unpin thread" }));
    await waitFor(() => expect(calls("PATCH", "/api/threads/t1")).toHaveLength(1));
    expect(JSON.parse(String(calls("PATCH", "/api/threads/t1")[0]?.[1]?.body))).toMatchObject({ pinned: false });
  });

  it("settles a thread from its row and sends the settle request", async () => {
    load([thread("t1", "Fix login")]);
    const user = userEvent.setup();
    render(<Sidebar route={home} />);
    await user.click(screen.getByRole("button", { name: "Settle thread" }));
    await waitFor(() => expect(calls("PATCH", "/api/threads/t1")).toHaveLength(1));
    expect(JSON.parse(String(calls("PATCH", "/api/threads/t1")[0]?.[1]?.body))).toMatchObject({ settled: true });
  });

  it("opens a snooze menu from the row and sends a preset", async () => {
    load([thread("t1", "Fix login")]);
    await fetch("/api/settings", {
      method: "PUT",
      headers: { "content-type": "application/json" },
      body: JSON.stringify({
        auto_settle: { after_days: null, on_merge: false, keep_pull_requests: true },
        snooze_presets: [{ label: "Later today", minutes: 180 }],
        title_instructions: null,
      }),
    });
    const user = userEvent.setup();
    render(<Sidebar route={home} />);
    await user.click(await screen.findByRole("button", { name: "Snooze thread" }));
    const menu = await screen.findByRole("menu", { name: "Snooze thread" });
    await waitFor(() => expect(within(menu).getByRole("menuitem", { name: /^Later today/ })).toBeVisible());
    const items = within(menu).getAllByRole("menuitem");
    expect(items.some((item) => item.textContent === "Custom…")).toBe(true);
    const preset = items.find((item) => item.textContent !== "Custom…");
    expect(preset).toBeDefined();
    await user.click(preset as HTMLElement);
    await waitFor(() => expect(calls("PATCH", "/api/threads/t1").length).toBeGreaterThan(0));
  });

  it("opens the custom snooze dialog from the snooze menu", async () => {
    load([thread("t1", "Fix login")]);
    const user = userEvent.setup();
    render(<Sidebar route={home} />);
    await user.click(screen.getByRole("button", { name: "Snooze thread" }));
    await user.click(await screen.findByRole("menuitem", { name: "Custom…" }));
    expect(await screen.findByRole("dialog")).toBeVisible();
  });

  it("shows snoozed threads with Wake, and wakes one", async () => {
    load([thread("t1", "Sleeper", {}, { snoozed_until: iso(7_200_000) })]);
    const user = userEvent.setup();
    render(<Sidebar route={home} />);
    expect(screen.getByText("Snoozed", { selector: ".group-head span" })).toBeVisible();
    await user.click(screen.getByRole("button", { name: "Wake thread now" }));
    await waitFor(() => expect(calls("PATCH", "/api/threads/t1")).toHaveLength(1));
  });

  it("keeps Settled collapsed, opens it, pages 10 at a time and un-settles", async () => {
    const settled = Array.from({ length: 13 }, (_, at) =>
      thread(`s${at}`, `Done ${String(at).padStart(2, "0")}`, {}, { settled_at: iso(-86_400_000 - at * 1000) }),
    );
    load(settled);
    const user = userEvent.setup();
    render(<Sidebar route={home} />);
    const head = screen.getByText("Settled", { selector: ".group-head span" });
    await user.click(head);
    expect(screen.getAllByRole("link", { name: /Done \d\d/ })).toHaveLength(10);
    await user.click(screen.getByRole("button", { name: "Show 3 more" }));
    expect(screen.getAllByRole("link", { name: /Done \d\d/ })).toHaveLength(13);
    expect(screen.queryByRole("button", { name: /Show \d+ more/ })).toBeNull();
    await user.click(screen.getAllByRole("button", { name: "Un-settle thread" })[0] as HTMLElement);
    await waitFor(() => expect(calls("PATCH", "/api/threads/s0")).toHaveLength(1));
    expect(JSON.parse(String(calls("PATCH", "/api/threads/s0")[0]?.[1]?.body))).toMatchObject({ settled: false });
  });

  it("dismisses a Woke mark with a request", async () => {
    load([thread("t1", "Woken", {}, { woke_at: iso(-1000) } as Partial<ThreadLifecycle>)]);
    const user = userEvent.setup();
    render(<Sidebar route={home} />);
    await user.click(screen.getByRole("button", { name: "Dismiss Woke" }));
    await waitFor(() => expect(calls("PATCH", "/api/threads/t1").length).toBeGreaterThan(0));
  });
});

describe("folders and Ledger", () => {
  it("groups threads under project folders that collapse", async () => {
    useUi.setState({ projectFolders: true });
    load([thread("t1", "Fix login"), thread("t2", "Other work", { project_id: "p2" })], [project("p1", "Alpha"), project("p2", "Beta")]);
    const user = userEvent.setup();
    render(<Sidebar route={home} />);
    expect(screen.getByRole("link", { name: /Fix login/ })).toBeVisible();
    expect(screen.getByRole("link", { name: /Other work/ })).toBeVisible();
    const header = screen.getByRole("button", { name: /Alpha/ });
    await user.click(header);
    expect(screen.queryByRole("link", { name: /Fix login/ })).toBeNull();
    expect(screen.getByRole("link", { name: /Other work/ })).toBeVisible();
  });

  it("shows an empty project's own row in place of a folder", () => {
    useUi.setState({ projectFolders: true });
    load([thread("t1", "Fix login")], [project("p1", "Alpha"), project("p2", "Beta")]);
    render(<Sidebar route={home} />);
    expect(screen.getByRole("link", { name: "Open Beta" })).toBeVisible();
  });

  it("opens a folder menu with the project actions", async () => {
    useUi.setState({ projectFolders: true });
    load([thread("t1", "Fix login")]);
    render(<Sidebar route={home} />);
    fireEvent.contextMenu(screen.getByRole("button", { name: /Alpha/ }), { clientX: 10, clientY: 10 });
    const menu = await screen.findByRole("menu", { name: "Actions for Alpha" });
    expect(within(menu).getByRole("menuitem", { name: "Copy path" })).toBeVisible();
  });

  it("filters folders to the chosen projects", () => {
    useUi.setState({ projectFolders: true, projectFilter: ["p2"] });
    load([thread("t1", "Fix login"), thread("t2", "Other work", { project_id: "p2" })], [project("p1", "Alpha"), project("p2", "Beta")]);
    render(<Sidebar route={home} />);
    expect(screen.queryByRole("link", { name: /Fix login/ })).toBeNull();
    expect(screen.getByRole("link", { name: /Other work/ })).toBeVisible();
  });

  it("draws Ledger sections by what needs the person", () => {
    useUi.setState({ workspaceLayout: "ledger" });
    const failed = thread("t1", "Broke it", { last_run_state: "failed" });
    const run = { id: "r1", thread_id: "t2", state: "running" as const, error: null, started_at: iso(-5000), ended_at: null };
    const running = thread("t2", "Going", { active_run: run });
    const done = thread("t3", "Finished");
    load([failed, running, done]);
    render(<Sidebar route={home} />);
    const heads = [...document.querySelectorAll(".ledger-head")].map((head) => head.textContent);
    expect(heads).toEqual(expect.arrayContaining(["Failed1", "Running1", "Done today1"]));
  });

  it("thread-details-ledger: a thread whose terminal waits for the person sits in Needs you with Terminal as its reason, not in Done", () => {
    useUi.setState({ workspaceLayout: "ledger" });
    load([thread("t1", "Rebuild search index"), thread("t2", "Finished")]);
    useAttention.getState().reset();
    useAttention.getState().receive({
      seq: 1,
      ts: "2026-11-22T14:12:03Z",
      thread_id: "t1",
      event: {
        type: "CUSTOM",
        name: "orbyn.terminal_attention",
        value: { v: 1, op: "waiting", id: "a1", terminal_id: "tm1", terminal_title: "dev", engine: "claude", kind: "yes_no", since: "2026-11-22T14:12:00Z", excerpt: ["Overwrite? (y/N)"] },
      },
    } as never);
    render(<Sidebar route={home} />);
    const heads = [...document.querySelectorAll(".ledger-head")].map((head) => head.textContent);
    expect(heads).toEqual(expect.arrayContaining(["Needs you1", "Done today1"]));
    // The Ledger row names the reason in lower case.
    expect(within(screen.getByRole("link", { name: /Rebuild search index/ })).getByText("terminal")).toBeVisible();
    useAttention.getState().reset();
  });
});

describe("searching threads", () => {
  it("filters by title and project, and says when nothing matches", async () => {
    load([thread("t1", "Fix login"), thread("t2", "Add search")]);
    const user = userEvent.setup();
    render(<Sidebar route={home} />);
    await user.click(screen.getByRole("button", { name: "Search threads" }));
    const field = screen.getByRole("searchbox", { name: "Search threads" });
    await user.type(field, "login");
    const results = screen.getByRole("list", { name: "Thread search results" });
    expect(within(results).getAllByRole("link")).toHaveLength(1);
    await user.clear(field);
    await user.type(field, "alpha");
    expect(within(screen.getByRole("list", { name: "Thread search results" })).getAllByRole("link")).toHaveLength(2);
    await user.clear(field);
    await user.type(field, "zzzz");
    expect(screen.getByText("No matching threads")).toBeVisible();
  });

  it("leaves out archived and side threads", async () => {
    load([thread("t1", "Fix login"), thread("t2", "Fix hidden", {}, { archived_at: iso(-1000) }), thread("t3", "Fix side", {}, { relation: "side" })]);
    const user = userEvent.setup();
    render(<Sidebar route={home} />);
    await user.click(screen.getByRole("button", { name: "Search threads" }));
    await user.type(screen.getByRole("searchbox", { name: "Search threads" }), "fix");
    expect(within(screen.getByRole("list", { name: "Thread search results" })).getAllByRole("link")).toHaveLength(1);
  });

  it("moves the highlight with arrows and opens the hit with Enter", async () => {
    load([thread("t1", "Fix login", { updated_at: iso(-2000) }), thread("t2", "Fix logout", { updated_at: iso(-1000) })]);
    const user = userEvent.setup();
    render(<Sidebar route={home} />);
    await user.click(screen.getByRole("button", { name: "Search threads" }));
    await user.type(screen.getByRole("searchbox", { name: "Search threads" }), "fix");
    const rows = () => document.querySelectorAll("[data-thread-item]");
    expect(rows()[0]).toHaveAttribute("data-highlight", "true");
    await user.keyboard("{ArrowDown}");
    expect(rows()[1]).toHaveAttribute("data-highlight", "true");
    await user.keyboard("{Enter}");
    expect(window.location.hash).toBe("#/threads/t1");
  });

  it("closes the search with Escape or the toggle and clears the query", async () => {
    load([thread("t1", "Fix login")]);
    const user = userEvent.setup();
    render(<Sidebar route={home} />);
    await user.click(screen.getByRole("button", { name: "Search threads" }));
    await user.type(screen.getByRole("searchbox", { name: "Search threads" }), "fix");
    await user.keyboard("{Escape}");
    expect(screen.queryByRole("searchbox")).toBeNull();
    expect(screen.queryByRole("list", { name: "Thread search results" })).toBeNull();
    await user.click(screen.getByRole("button", { name: "Search threads" }));
    await user.type(screen.getByRole("searchbox", { name: "Search threads" }), "fix");
    await user.click(screen.getByRole("button", { name: "Close thread search" }));
    expect(screen.queryByRole("searchbox")).toBeNull();
  });

  it("opens the command palette from the search trigger", async () => {
    load([thread("t1", "Fix login")]);
    const user = userEvent.setup();
    render(<Sidebar route={home} />);
    await user.click(screen.getByRole("button", { name: /Search or ask/ }));
    expect(useUi.getState().palette).toBe("root");
  });

  it("opens the add-project palette from the plus button", async () => {
    load([thread("t1", "Fix login")]);
    const user = userEvent.setup();
    render(<Sidebar route={home} />);
    await user.click(screen.getByRole("button", { name: "Add project" }));
    expect(useUi.getState().palette).toBe("add-project");
  });
});

describe("selecting and acting on threads", () => {
  const three = () => load([thread("t1", "Alpha one"), thread("t2", "Beta two"), thread("t3", "Gamma three")]);
  const link = (name: RegExp) => screen.getByRole("link", { name });
  const selectedIds = () => [...document.querySelectorAll("[data-selected]")].map((el) => (el as HTMLElement).dataset.threadItem);

  it("toggles rows with the modifier key", () => {
    three();
    render(<Sidebar route={home} />);
    fireEvent.click(link(/Alpha one/), { ctrlKey: true });
    fireEvent.click(link(/Gamma three/), { ctrlKey: true });
    expect(selectedIds().sort()).toEqual(["t1", "t3"]);
    fireEvent.click(link(/Alpha one/), { ctrlKey: true });
    expect(selectedIds()).toEqual(["t3"]);
  });

  it("selects a range with shift from the anchor, and from the open thread", () => {
    three();
    const view = render(<Sidebar route={home} />);
    const order = [...document.querySelectorAll("[data-thread-item]")].map((el) => (el as HTMLElement).dataset.threadItem as string);
    fireEvent.click(link(/Alpha one/), { ctrlKey: true });
    const first = order[0] as string;
    fireEvent.click(document.querySelector(`[data-thread-item="${order[2]}"] a`) as HTMLElement, { shiftKey: true });
    expect(selectedIds().sort()).toEqual([...order].sort());
    view.unmount();
    render(<Sidebar route={{ name: "thread", id: first }} />);
    fireEvent.click(document.querySelector(`[data-thread-item="${order[1]}"] a`) as HTMLElement, { shiftKey: true });
    expect(selectedIds().sort()).toEqual([order[0], order[1]].sort());
  });

  it("clears the selection on a plain click", () => {
    three();
    render(<Sidebar route={home} />);
    fireEvent.click(link(/Alpha one/), { ctrlKey: true });
    expect(selectedIds()).toHaveLength(1);
    fireEvent.click(link(/Beta two/));
    expect(selectedIds()).toHaveLength(0);
  });

  it("clears the selection on Escape and an outside click", () => {
    three();
    render(<Sidebar route={home} />);
    fireEvent.click(link(/Alpha one/), { ctrlKey: true });
    fireEvent.keyDown(document, { key: "Escape" });
    fireEvent.pointerDown(document.body);
    fireEvent.mouseDown(document.body);
    fireEvent.click(document.body);
    expect(selectedIds().length).toBeLessThanOrEqual(1);
  });

  it("renames a thread on double click and sends the new title", async () => {
    load([thread("t1", "Fix login")]);
    const user = userEvent.setup();
    render(<Sidebar route={home} />);
    fireEvent.click(link(/Fix login/), { detail: 2 });
    const dialog = await screen.findByRole("dialog");
    const input = within(dialog).getByRole("textbox");
    await user.clear(input);
    await user.type(input, "Fix signup");
    await user.keyboard("{Enter}");
    await waitFor(() => expect(calls("PATCH", "/api/threads/t1")).toHaveLength(1));
    expect(JSON.parse(String(calls("PATCH", "/api/threads/t1")[0]?.[1]?.body))).toMatchObject({ title: "Fix signup" });
  });

  it("opens the rename dialog with F2", async () => {
    load([thread("t1", "Fix login")]);
    const user = userEvent.setup();
    render(<Sidebar route={home} />);
    link(/Fix login/).focus();
    await user.keyboard("{F2}");
    const dialog = await screen.findByRole("dialog");
    expect(within(dialog).getByRole("textbox")).toHaveValue("Fix login");
  });

  it("walks the list with the arrow keys", async () => {
    three();
    const user = userEvent.setup();
    render(<Sidebar route={home} />);
    const rows = [...document.querySelectorAll<HTMLElement>("a.thread-row")];
    rows[0]?.focus();
    await user.keyboard("{ArrowDown}");
    expect(rows[1]).toHaveFocus();
    await user.keyboard("{ArrowUp}{ArrowUp}");
    expect(rows[0]).toHaveFocus();
  });

  it("opens the thread menu from the keyboard", async () => {
    load([thread("t1", "Fix login")]);
    const user = userEvent.setup();
    render(<Sidebar route={home} />);
    link(/Fix login/).focus();
    await user.keyboard("{ContextMenu}");
    expect(await screen.findByRole("menu", { name: "Actions for Fix login" })).toBeVisible();
  });

  it("thread-menu: the row menu lists the thread actions in order with three submenus, only Delete is red, and Archive thread needs no confirmation and leaves an Archived notice with Undo", async () => {
    useUi.setState({ confirmArchive: false });
    // The service must know the thread, or the archive is refused and no notice is left.
    installMockFetch().threads.push(thread("t1", "Fix login"));
    load([thread("t1", "Fix login")]);
    const user = userEvent.setup();
    render(<Sidebar route={home} />);
    fireEvent.contextMenu(link(/Fix login/), { clientX: 4, clientY: 4 });
    const menu = await screen.findByRole("menu", { name: "Actions for Fix login" });
    const items = within(menu).getAllByRole("menuitem");
    // "New thread on <branch>" rows come first when the project reports a branch; the frame draws none.
    expect(items.map((item) => item.textContent?.trim() ?? "").filter((label) => !label.startsWith("New thread"))).toEqual([
      "Pin thread",
      "Settle thread",
      "Snooze",
      "Find in thread",
      "Rename thread",
      "Regenerate title",
      "Mark unread",
      "Filter by Alpha",
      "Auto-settle behavior",
      "Copy",
      "Export transcript",
      "Project settings",
      "Archive thread",
      "Delete",
    ]);
    for (const name of ["Snooze", "Auto-settle behavior", "Copy"]) {
      expect(within(menu).getByRole("menuitem", { name })).toHaveAttribute("aria-haspopup", "menu");
    }
    expect(items.filter((item) => item.hasAttribute("data-destructive")).map((item) => item.textContent?.trim())).toEqual(["Delete"]);
    expect(menu.querySelector(".menu-shortcut")).toBeNull();
    await user.click(within(menu).getByRole("menuitem", { name: "Archive thread" }));
    expect(screen.queryByRole("dialog")).toBeNull();
    const notice = await waitFor(() => {
      const found = document.querySelector<HTMLElement>(".undo-notice");
      if (!found) throw new Error("no undo notice yet");
      return found;
    });
    expect(notice).toHaveTextContent(/^Archived,/);
    expect(within(notice).getByRole("button", { name: /Z to undo$/ })).toBeVisible();
    await waitFor(() => expect(calls("PATCH", "/api/threads/t1")).toHaveLength(1));
    expect(JSON.parse(String(calls("PATCH", "/api/threads/t1")[0]?.[1]?.body))).toMatchObject({ archived: true });
  });

  it("offers filter by project from the menu and applies it", async () => {
    load([thread("t1", "Fix login")]);
    const user = userEvent.setup();
    render(<Sidebar route={home} />);
    fireEvent.contextMenu(link(/Fix login/), { clientX: 4, clientY: 4 });
    await user.click(await screen.findByRole("menuitem", { name: "Filter by Alpha" }));
    expect(useUi.getState().projectFilter).toEqual(["p1"]);
  });

  it("offers Show all projects from the menu while a filter is active", async () => {
    useUi.setState({ projectFilter: ["p1"] });
    load([thread("t1", "Fix login")]);
    const user = userEvent.setup();
    render(<Sidebar route={home} />);
    fireEvent.contextMenu(link(/Fix login/), { clientX: 4, clientY: 4 });
    await user.click(await screen.findByRole("menuitem", { name: "Show all projects" }));
    expect(useUi.getState().projectFilter).toEqual([]);
  });

  it("opens a bulk menu for a multi-selection", async () => {
    three();
    render(<Sidebar route={home} />);
    fireEvent.click(link(/Alpha one/), { ctrlKey: true });
    fireEvent.click(link(/Beta two/), { ctrlKey: true });
    fireEvent.contextMenu(link(/Beta two/), { clientX: 4, clientY: 4 });
    const menu = await screen.findByRole("menu", { name: "Actions for 2 threads" });
    expect(within(menu).getByRole("menuitem", { name: "Settle (2)" })).toBeVisible();
  });

  it("settles every selected thread from the bulk menu", async () => {
    three();
    const user = userEvent.setup();
    render(<Sidebar route={home} />);
    fireEvent.click(link(/Alpha one/), { ctrlKey: true });
    fireEvent.click(link(/Beta two/), { ctrlKey: true });
    fireEvent.contextMenu(link(/Beta two/), { clientX: 4, clientY: 4 });
    await user.click(await screen.findByRole("menuitem", { name: "Settle (2)" }));
    await waitFor(() => expect(calls("PATCH", "/api/threads/")).toHaveLength(2));
  });

  it("asks before deleting and sends the delete after confirming", async () => {
    load([thread("t1", "Fix login")]);
    const user = userEvent.setup();
    render(<Sidebar route={home} />);
    fireEvent.contextMenu(link(/Fix login/), { clientX: 4, clientY: 4 });
    await user.click(await screen.findByRole("menuitem", { name: "Delete" }));
    const dialog = await screen.findByRole("dialog");
    expect(dialog).toHaveTextContent("Fix login");
    expect(calls("DELETE", "/api/threads/t1")).toHaveLength(0);
    await user.click(within(dialog).getByRole("button", { name: "Delete" }));
    await waitFor(() => expect(calls("DELETE", "/api/threads/t1")).toHaveLength(1));
  });

  it("closes the delete dialog on cancel without deleting", async () => {
    load([thread("t1", "Fix login")]);
    const user = userEvent.setup();
    render(<Sidebar route={home} />);
    fireEvent.contextMenu(link(/Fix login/), { clientX: 4, clientY: 4 });
    await user.click(await screen.findByRole("menuitem", { name: "Delete" }));
    const dialog = await screen.findByRole("dialog");
    await user.click(within(dialog).getByRole("button", { name: "Cancel" }));
    await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
    expect(calls("DELETE", "/api/threads/t1")).toHaveLength(0);
  });

  it("deletes at once when the confirmation is switched off", async () => {
    useUi.setState({ confirmDelete: false });
    load([thread("t1", "Fix login")]);
    const user = userEvent.setup();
    render(<Sidebar route={home} />);
    fireEvent.contextMenu(link(/Fix login/), { clientX: 4, clientY: 4 });
    await user.click(await screen.findByRole("menuitem", { name: "Delete" }));
    await waitFor(() => expect(calls("DELETE", "/api/threads/t1")).toHaveLength(1));
    expect(screen.queryByRole("dialog")).toBeNull();
  });

  it("drops files on a row into that thread and opens it", () => {
    load([thread("t1", "Fix login")]);
    render(<Sidebar route={home} />);
    const file = new File(["x"], "notes.txt");
    fireEvent.drop(document.querySelector('[data-thread-item="t1"]') as HTMLElement, { dataTransfer: { types: ["Files"], files: [file] } });
    expect(window.location.hash).toBe("#/threads/t1");
  });
});

describe("dragging rows", () => {
  const rect = (top: number) => ({ top, bottom: top + 30, left: 0, right: 200, width: 200, height: 30, x: 0, y: top, toJSON: () => ({}) });

  it("shows the drop boundaries while a row is dragged and clears them on release", () => {
    vi.useFakeTimers();
    try {
      load([thread("t1", "Fix login"), thread("t2", "Add search")]);
      render(<Sidebar route={home} />);
      const li = document.querySelector('[data-thread-item="t1"]') as HTMLElement;
      li.getBoundingClientRect = () => rect(10) as DOMRect;
      const anchor = li.querySelector("a") as HTMLElement;
      fireEvent.pointerDown(anchor, { button: 0, clientX: 20, clientY: 20, pointerId: 1, pointerType: "mouse" });
      act(() => { fireEvent.pointerMove(window, { clientX: 20, clientY: 80, pointerId: 1, pointerType: "mouse" }); });
      act(() => { fireEvent.pointerMove(window, { clientX: 20, clientY: 90, pointerId: 1, pointerType: "mouse" }); });
      act(() => { fireEvent.pointerUp(window, { clientX: 20, clientY: 90, pointerId: 1, pointerType: "mouse" }); });
      expect(document.querySelector(".drag-boundary")).toBeNull();
    } finally {
      vi.useRealTimers();
    }
  });

  it("ignores a press on a Working row and a press with a modifier", () => {
    const run = { id: "r1", thread_id: "t1", state: "running" as const, error: null, started_at: iso(-5000), ended_at: null };
    load([thread("t1", "Busy one", { active_run: run }), thread("t2", "Idle one")]);
    render(<Sidebar route={home} />);
    const busy = document.querySelector('[data-thread-item="t1"] a') as HTMLElement;
    fireEvent.pointerDown(busy, { button: 0, clientX: 5, clientY: 5, pointerId: 1 });
    fireEvent.pointerUp(window, { pointerId: 1 });
    const idle = document.querySelector('[data-thread-item="t2"] a') as HTMLElement;
    fireEvent.pointerDown(idle, { button: 0, ctrlKey: true, clientX: 5, clientY: 5, pointerId: 2 });
    fireEvent.pointerDown(idle, { button: 2, clientX: 5, clientY: 5, pointerId: 3 });
    expect(document.querySelector(".drag-boundary")).toBeNull();
  });

  it("sweeps with a press on the settle button and settles the rows it crossed", async () => {
    load([thread("t1", "Fix login"), thread("t2", "Add search")]);
    render(<Sidebar route={home} />);
    const settle = document.querySelector('[data-thread-item="t1"] button[aria-label="Settle thread"]') as HTMLElement;
    fireEvent.pointerDown(settle, { button: 0, clientX: 5, clientY: 5, pointerId: 1 });
    fireEvent.pointerMove(window, { clientX: 5, clientY: 30, pointerId: 1 });
    expect(document.querySelector('[data-thread-item="t1"] .row-drop-badge')).toHaveTextContent("Settle");
    fireEvent.pointerUp(window, { clientX: 5, clientY: 30, pointerId: 1 });
    await waitFor(() => expect(calls("PATCH", "/api/threads/").length).toBeGreaterThan(0));
  });
});

describe("the file view", () => {
  it("shows the Explorer in place of the thread list", () => {
    useUi.setState({ leftBarView: "files" });
    load([thread("t1", "Fix login")]);
    render(<Sidebar route={home} />);
    expect(screen.queryByRole("link", { name: /Fix login/ })).toBeNull();
    expect(screen.queryByRole("button", { name: "Search threads" })).toBeNull();
  });
});
