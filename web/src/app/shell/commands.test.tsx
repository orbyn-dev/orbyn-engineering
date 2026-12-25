import { render } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { MockApi } from "../../../mock/api";
import type { Project, Run, Thread } from "../../api/types";
import { useDrawnOrder } from "../../features/workspace";
import { useConnection } from "../../product/state/connection";
import { parseRoute } from "../../product/state/route";
import { useSidebarDrawer } from "../../product/shell/sidebarDrawer";
import { useUi } from "../../product/state/ui";
import { useWorkspace } from "../../product/state/workspace";
import { installMockFetch, setViewportWidth } from "../../test-support";
import { useFocusView } from "../../product/shell/focusView";
import { getScreenSharePrivacy, setScreenSharePrivacy } from "../../lib/privacy/screenSharePrivacy";
import { onShellEvent } from "./events";
import { editing, openThread, runShellCommand } from "./commands";

const lifecycle = (patch: Partial<NonNullable<Thread["lifecycle"]>> = {}) => ({
  pinned_at: null,
  archived_at: null,
  settled_at: null,
  snoozed_until: null,
  unread: false,
  auto_settle: null,
  position: 0,
  parent_thread_id: null,
  relation: null,
  permission_mode: "supervised" as const,
  ...patch,
});

const thread = (id: string, patch: Partial<Thread> = {}, life: Partial<NonNullable<Thread["lifecycle"]>> = {}): Thread => ({
  id,
  project_id: "p-app",
  title: `Thread ${id}`,
  engine: "claude",
  model: null,
  cwd: `/tmp/${id}`,
  worktree: null,
  skill_profile: null,
  active_run: null,
  last_run_state: "completed",
  created_at: "2026-01-01T00:00:00Z",
  updated_at: "2026-01-01T00:00:00Z",
  scratch: false,
  lifecycle: lifecycle(life),
  ...patch,
});

const run = (id = "r-1"): Run => ({
  id,
  thread_id: "t1",
  state: "running",
  error: null,
  started_at: "2026-01-01T00:00:00Z",
  ended_at: null,
});

const project: Project = {
  id: "p-app",
  name: "App",
  path: "/tmp/app",
  trusted: true,
  is_git: true,
  managed: false,
  scratch: false,
  created_at: "2026-01-01T00:00:00Z",
};

const route = (hash: string) => parseRoute(hash);

let mock: MockApi;

const sent = () =>
  vi.mocked(fetch).mock.calls.map(([input, init]) => ({
    method: init?.method ?? "GET",
    url: String(input),
    body: typeof init?.body === "string" ? JSON.parse(init.body) as Record<string, unknown> : undefined,
  }));
const patches = () => sent().filter((request) => request.method === "PATCH");

const storeThread = (...threads: Thread[]) => {
  mock.threads.push(...threads);
  useWorkspace.setState({ threads: Object.fromEntries(threads.map((entry) => [entry.id, entry])) });
};

/** The service's run cancel route is not in the mock; answer it so the command's request is observable. */
const withCancel = () => {
  const real = globalThis.fetch;
  vi.stubGlobal("fetch", vi.fn((input: string, init?: RequestInit) =>
    String(input) === "/api/runs/r-1/cancel"
      ? Promise.resolve(new Response(null, { status: 204 }))
      : real(input, init),
  ));
};

beforeEach(() => {
  mock = installMockFetch();
  window.location.hash = "";
  useSidebarDrawer.setState({ open: false });
  useDrawnOrder.setState({ ids: null });
  useWorkspace.setState({
    threads: {},
    projects: { data: null, error: null, loading: false },
    updates: { data: null, error: null, loading: false },
  });
  useConnection.setState({ crewPreview: false });
  Object.defineProperty(navigator, "clipboard", {
    configurable: true,
    value: { writeText: vi.fn(async () => undefined) },
  });
});

afterEach(() => vi.restoreAllMocks());

describe("runShellCommand: helpers", () => {
  it("recognises the fields and editable regions that keep shortcuts for typing", () => {
    for (const tag of ["input", "textarea", "select"]) expect(editing(document.createElement(tag))).toBe(true);
    const editable = document.createElement("div");
    editable.setAttribute("contenteditable", "true");
    expect(editing(editable)).toBe(true);
    expect(editing(document.createElement("div"))).toBe(false);
    expect(editing(null)).toBe(false);
    expect(editing(window)).toBe(false);
  });

  it("opens the thread named by a thread route and nothing for another route", () => {
    const target = thread("t1");
    useWorkspace.setState({ threads: { t1: target } });
    expect(openThread(route("#/threads/t1"))).toBe(target);
    expect(openThread(route("#/usage"))).toBeUndefined();
  });
});

describe("thread jumps", () => {
  it("jumps by number in the sidebar's own drawn order, skipping settled threads", () => {
    const a = thread("a");
    const b = thread("b");
    const settled = thread("s", {}, { settled_at: "2026-01-01T00:00:00Z" });
    useWorkspace.setState({ threads: { a, b, s: settled } });
    useDrawnOrder.setState({ ids: ["s", "b", "a"] });

    expect(runShellCommand("thread.jump.1", route("#/"))).toBe(true);
    expect(window.location.hash).toBe("#/threads/b");
    expect(runShellCommand("thread.jump.2", route("#/"))).toBe(true);
    expect(window.location.hash).toBe("#/threads/a");
    expect(runShellCommand("thread.jump.3", route("#/"))).toBe(false);
  });

  it("falls back to the arranged order when no sidebar is drawn", () => {
    const lower = thread("lower", {}, { position: 0 });
    const higher = thread("higher", {}, { position: 1 });
    useWorkspace.setState({ threads: { lower, higher } });
    useDrawnOrder.setState({ ids: null });
    expect(runShellCommand("thread.jump.1", route("#/"))).toBe(true);
    expect(window.location.hash).toBe("#/threads/lower");
  });

  it("reports no jump when every known row is settled", () => {
    const settled = thread("s", {}, { settled_at: "2026-01-01T00:00:00Z" });
    useWorkspace.setState({ threads: { s: settled } });
    useDrawnOrder.setState({ ids: ["s"] });
    expect(runShellCommand("thread.jump.1", route("#/"))).toBe(false);
  });

  it("steps to the previous and next thread, wrapping around the list", () => {
    const a = thread("a");
    const b = thread("b");
    const c = thread("c");
    useWorkspace.setState({ threads: { a, b, c } });
    useDrawnOrder.setState({ ids: ["a", "b", "c"] });

    expect(runShellCommand("thread.next", route("#/threads/a"))).toBe(true);
    expect(window.location.hash).toBe("#/threads/b");
    expect(runShellCommand("thread.next", route("#/threads/c"))).toBe(true);
    expect(window.location.hash).toBe("#/threads/a");
    expect(runShellCommand("thread.previous", route("#/threads/a"))).toBe(true);
    expect(window.location.hash).toBe("#/threads/c");
    expect(runShellCommand("thread.previous", route("#/threads/c"))).toBe(true);
    expect(window.location.hash).toBe("#/threads/b");
  });

  it("has nowhere to step when no thread is open", () => {
    expect(runShellCommand("thread.next", route("#/"))).toBe(false);
    expect(runShellCommand("thread.previous", route("#/"))).toBe(false);
  });
});

describe("the sidebar command", () => {
  it("opens the phone's sidebar sheet over a thread", () => {
    setViewportWidth(390);
    expect(runShellCommand("sidebar.toggle", route("#/threads/t1"))).toBe(true);
    expect(useSidebarDrawer.getState().open).toBe(true);
  });

  it("opens navigation over the phone composer", () => {
    setViewportWidth(390);
    useWorkspace.setState({ projects: { data: [project], error: null, loading: false } });
    expect(runShellCommand("sidebar.toggle", route("#/"))).toBe(true);
    expect(useSidebarDrawer.getState().open).toBe(true);
  });

  it("opens the phone's sidebar sheet on empty home before there are any projects", () => {
    setViewportWidth(390);
    useWorkspace.setState({ projects: { data: [], error: null, loading: false } });
    expect(runShellCommand("sidebar.toggle", route("#/"))).toBe(true);
    expect(useSidebarDrawer.getState().open).toBe(true);
  });

  it("opens the drawer and closes the side panel on a small window", () => {
    setViewportWidth(700);
    useUi.setState({ panelOpen: true });
    expect(runShellCommand("sidebar.toggle", route("#/threads/t1"))).toBe(true);
    expect(useSidebarDrawer.getState().open).toBe(true);
    expect(useUi.getState().panelOpen).toBe(false);
  });

  it("routes the View menu to Focus only for the current eligible chat", () => {
    const toggle = () => onShellEvent({ type: "command", command: "focus.toggle" });
    const prior = useUi.getState();
    try {
      setViewportWidth(1280);
      useUi.setState({ sidebarCollapsed: false, panelOpen: true });
      storeThread(thread("t1"), thread("worker", {}, { relation: "crew" }));
      for (const hash of ["#/new", "#/threads/missing", "#/threads/worker", "#/pulls"]) {
        window.location.hash = hash;
        toggle();
        expect(useFocusView.getState().active).toBe(false);
      }
      window.location.hash = "#/threads/t1";
      setViewportWidth(700);
      toggle();
      expect(useFocusView.getState().active).toBe(false);
      setViewportWidth(1280);
      toggle();
      expect(useFocusView.getState()).toMatchObject({ active: true, threadId: "t1" });
      toggle();
      expect(useFocusView.getState()).toMatchObject({ active: false, threadId: null });
      expect(useUi.getState()).toMatchObject({ sidebarCollapsed: false, panelOpen: true });
      expect(window.location.hash).toBe("#/threads/t1");
    } finally {
      useFocusView.getState().leave();
      useUi.setState({ sidebarCollapsed: prior.sidebarCollapsed, panelOpen: prior.panelOpen });
    }
  });

  it("restores the sidebar without changing its saved state after Focus view", () => {
    setViewportWidth(1100);
    useUi.setState({ sidebarCollapsed: false });
    const page = route("#/threads/t1");
    expect(runShellCommand("focus.toggle", route("#/new"))).toBe(false);
    expect(runShellCommand("focus.toggle", page)).toBe(false);
    storeThread(thread("t1"));
    expect(runShellCommand("focus.toggle", page)).toBe(true);
    expect(useFocusView.getState().active).toBe(true);
    expect(runShellCommand("sidebar.toggle", page)).toBe(true);
    expect(useFocusView.getState().active).toBe(false);
    expect(useUi.getState().sidebarCollapsed).toBe(false);
  });

  it("uses the same sidebar control for a saved reading layout", () => {
    setViewportWidth(1000);
    useUi.setState({ workspaceLayout: "reading", sidebarCollapsed: false });
    expect(runShellCommand("sidebar.toggle", route("#/threads/t1"))).toBe(true);
    expect(useUi.getState().sidebarCollapsed).toBe(true);
  });

  it("collapses the docked sidebar in the console layout", () => {
    setViewportWidth(1000);
    useUi.setState({ workspaceLayout: "console", sidebarCollapsed: false });
    expect(runShellCommand("sidebar.toggle", route("#/threads/t1"))).toBe(true);
    expect(useUi.getState().sidebarCollapsed).toBe(true);
  });
});

describe("the shell's other commands", () => {
  it("toggles the command palette", () => {
    useUi.setState({ palette: null });
    expect(runShellCommand("commandPalette.toggle", route("#/"))).toBe(true);
    expect(useUi.getState().palette).toBe("root");
    expect(runShellCommand("commandPalette.toggle", route("#/"))).toBe(true);
    expect(useUi.getState().palette).toBeNull();
  });

  it("opens Usage and Settings", () => {
    expect(runShellCommand("usage.open", route("#/"))).toBe(true);
    expect(parseRoute(window.location.hash).name).toBe("usage");
    expect(runShellCommand("settings.open", route("#/usage"))).toBe(true);
    expect(parseRoute(window.location.hash)).toMatchObject({ name: "settings", section: null });
  });

  it("checks for updates and puts the status in the workspace store", async () => {
    expect(runShellCommand("updates.check", route("#/settings"))).toBe(true);
    await vi.waitFor(() => expect(useWorkspace.getState().updates.data).toBeTruthy());
    expect(useWorkspace.getState().updates.data).toMatchObject({ checked_at: expect.any(String) });
    expect(parseRoute(window.location.hash)).toMatchObject({ name: "settings", section: "maintenance" });
    expect(sent().some((request) => request.method === "POST" && request.url === "/api/updates/check")).toBe(true);
  });

  it("says why an update check failed", async () => {
    mock.fail("/api/updates/check", 1, 503, "unavailable", "The service is unavailable.");
    expect(runShellCommand("updates.check", route("#/"))).toBe(true);
    await vi.waitFor(() =>
      expect(useUi.getState().toasts.map((toast) => toast.text)).toContain(
        "Couldn't check for updates. The service is unavailable.",
      ),
    );
  });

  it("cycles system, light and dark themes", () => {
    useUi.setState({ theme: "system" });
    expect(runShellCommand("appearance.cycle", route("#/"))).toBe(true);
    expect(useUi.getState().theme).toBe("light");
    runShellCommand("appearance.cycle", route("#/"));
    expect(useUi.getState().theme).toBe("dark");
    runShellCommand("appearance.cycle", route("#/"));
    expect(useUi.getState().theme).toBe("system");
  });

  it("moves between Settings' appearance pages and home", () => {
    expect(runShellCommand("theme.select", route("#/usage"))).toBe(true);
    expect(parseRoute(window.location.hash)).toMatchObject({ name: "settings", section: "general" });
    expect(runShellCommand("themeEditor.toggle", route("#/settings/appearance"))).toBe(true);
    expect(parseRoute(window.location.hash).name).toBe("home");
  });

  it("toggles the file picker and project search only in a thread", () => {
    useUi.setState({ palette: null });
    expect(runShellCommand("filePicker.toggle", route("#/threads/t1"))).toBe(true);
    expect(useUi.getState().palette).toBe("files");
    expect(runShellCommand("filePicker.toggle", route("#/threads/t1"))).toBe(true);
    expect(useUi.getState().palette).toBeNull();
    expect(runShellCommand("filePicker.toggle", route("#/usage"))).toBe(false);

    expect(runShellCommand("projectSearch.toggle", route("#/threads/t1"))).toBe(true);
    expect(useUi.getState().palette).toBe("search");
    expect(runShellCommand("projectSearch.toggle", route("#/threads/t1"))).toBe(true);
    expect(useUi.getState().palette).toBeNull();
    expect(runShellCommand("projectSearch.toggle", route("#/usage"))).toBe(false);
  });

  it("goes back and forward through history", () => {
    const back = vi.spyOn(window.history, "back").mockImplementation(() => undefined);
    const forward = vi.spyOn(window.history, "forward").mockImplementation(() => undefined);
    expect(runShellCommand("navigation.back", route("#/"))).toBe(true);
    expect(back).toHaveBeenCalledTimes(1);
    expect(runShellCommand("navigation.forward", route("#/"))).toBe(true);
    expect(forward).toHaveBeenCalledTimes(1);
  });

  it("starts a new chat from the current project or thread, and without a project", () => {
    useWorkspace.setState({ threads: { t1: thread("t1") } });
    expect(runShellCommand("chat.new", route("#/projects/p-app"))).toBe(true);
    expect(parseRoute(window.location.hash)).toMatchObject({ name: "new", projectId: "p-app" });
    expect(runShellCommand("chat.new", route("#/threads/t1"))).toBe(true);
    expect(parseRoute(window.location.hash)).toMatchObject({ name: "new", projectId: "p-app" });
    expect(runShellCommand("chat.newLocal", route("#/"))).toBe(true);
    expect(parseRoute(window.location.hash)).toMatchObject({ name: "new", projectId: null });
    expect(runShellCommand("chat.newWithoutProject", route("#/threads/t1"))).toBe(true);
    expect(parseRoute(window.location.hash)).toMatchObject({ name: "new", projectId: null });
  });

  it("toggles screen-sharing privacy mode and announces the state", () => {
    setScreenSharePrivacy(false);
    useUi.setState({ toasts: [] });
    expect(runShellCommand("privacy.toggle", route("#/"))).toBe(true);
    expect(getScreenSharePrivacy()).toBe(true);
    expect(useUi.getState().toasts.map((toast) => toast.text)).toContain("Screen-sharing privacy mode on");
    expect(runShellCommand("privacy.toggle", route("#/"))).toBe(true);
    expect(getScreenSharePrivacy()).toBe(false);
    expect(useUi.getState().toasts.map((toast) => toast.text)).toContain("Screen-sharing privacy mode off");
  });

  it("returns false for a command this shell does not own", () => {
    expect(runShellCommand("composer.unknown", route("#/"))).toBe(false);
  });
});

describe("workspace focus", () => {
  const workspace = () =>
    render(
      <>
        <nav aria-label="Workspace">
          <a className="thread-row" href="#/threads/a">First thread</a>
          <a href="#/threads/b">Second thread</a>
        </nav>
        <div className="transcript" aria-label="Thread messages">Messages</div>
        <div className="composer"><textarea aria-label="Message" /></div>
        <aside aria-label="Thread context"><button type="button">Changes</button></aside>
      </>,
    );

  it("moves to the next and previous area, learning the area the focused element is inside", () => {
    const { container } = workspace();
    const transcript = container.querySelector(".transcript") as HTMLElement;
    const textarea = container.querySelector("textarea") as HTMLTextAreaElement;
    (container.querySelector("nav a") as HTMLElement).focus();
    expect(runShellCommand("workspace.focusNext", route("#/"))).toBe(true);
    expect(document.activeElement).toBe(transcript);
    expect(transcript).toHaveAttribute("tabindex", "-1");

    transcript.focus();
    expect(runShellCommand("workspace.focusNext", route("#/"))).toBe(true);
    expect(document.activeElement).toBe(textarea);

    // A focused link inside the nav is still recognised as being in the nav area.
    (container.querySelectorAll("nav a")[1] as HTMLElement).focus();
    expect(runShellCommand("workspace.focusNext", route("#/"))).toBe(true);
    expect(document.activeElement).toBe(transcript);

    (container.querySelector("aside button") as HTMLElement).focus();
    expect(runShellCommand("workspace.focusPrevious", route("#/"))).toBe(true);
    expect(document.activeElement).toBe(textarea);
  });

  it("starts at the first area when nothing in the workspace has focus", () => {
    const { container } = render(
      <>
        <nav aria-label="Workspace"><a href="#/threads/a">First thread</a></nav>
        <div className="transcript" aria-label="Thread messages">Messages</div>
        <div className="composer"><textarea aria-label="Message" /></div>
      </>,
    );
    expect(runShellCommand("workspace.focusNext", route("#/"))).toBe(true);
    expect(document.activeElement).toBe(container.querySelector("nav a"));
  });

  it("skips areas inside a hidden kept view", () => {
    const { container } = render(
      <>
        <nav aria-label="Workspace"><a href="#/threads/a">First thread</a></nav>
        <div hidden inert>
          <div className="transcript" aria-label="Thread messages">Messages</div>
          <div className="composer"><textarea aria-label="Hidden message" /></div>
        </div>
        <aside aria-label="Thread context"><button type="button">Changes</button></aside>
      </>,
    );
    (container.querySelector("nav a") as HTMLElement).focus();
    expect(runShellCommand("workspace.focusNext", route("#/crew/inbox"))).toBe(true);
    expect(document.activeElement).toBe(container.querySelector("aside button"));
  });

  it("wraps forward from the last area to the first", () => {
    const { container } = workspace();
    (container.querySelector("aside button") as HTMLElement).focus();
    expect(runShellCommand("workspace.focusNext", route("#/"))).toBe(true);
    expect(document.activeElement).toBe(container.querySelector("nav a"));
  });

  it("reports that there is nowhere to focus on an empty page", () => {
    render(<div />);
    expect(runShellCommand("workspace.focusNext", route("#/"))).toBe(false);
    expect(runShellCommand("workspace.focusPrevious", route("#/"))).toBe(false);
  });
});

describe("thread commands", () => {
  const threadRoute = () => route("#/threads/t1");

  it("toggles the browser, terminal and diff panels", () => {
    useUi.setState({ panelOpen: false, terminalOpen: false, panelTab: "diff" });
    expect(runShellCommand("preview.toggle", threadRoute())).toBe(true);
    expect(useUi.getState()).toMatchObject({ panelOpen: true, panelTab: "browser" });
    expect(runShellCommand("preview.toggle", threadRoute())).toBe(true);
    expect(useUi.getState().panelOpen).toBe(false);

    expect(runShellCommand("terminal.toggle", threadRoute())).toBe(true);
    expect(useUi.getState()).toMatchObject({ panelOpen: true, panelTab: "terminal" });
    expect(runShellCommand("terminal.toggle", threadRoute())).toBe(true);
    expect(useUi.getState().panelOpen).toBe(false);

    expect(runShellCommand("diff.toggle", threadRoute())).toBe(true);
    expect(useUi.getState()).toMatchObject({ panelOpen: true, panelTab: "diff" });
    expect(runShellCommand("diff.toggle", threadRoute())).toBe(true);
    expect(useUi.getState().panelOpen).toBe(false);
  });

  it("opens and closes the side panel, and refuses to close one that is already closed", () => {
    useUi.setState({ panelOpen: false });
    expect(runShellCommand("rightPanel.close", threadRoute())).toBe(false);
    expect(runShellCommand("rightPanel.toggle", threadRoute())).toBe(true);
    expect(useUi.getState().panelOpen).toBe(true);
    expect(runShellCommand("threadPanel.toggle", threadRoute())).toBe(true);
    expect(useUi.getState().panelOpen).toBe(false);
    useUi.setState({ panelOpen: true });
    expect(runShellCommand("rightPanel.close", threadRoute())).toBe(true);
    expect(useUi.getState().panelOpen).toBe(false);
  });

  it("reopens the last closed panel tab and reports when there is none", () => {
    useUi.setState({ panelOpen: false, panelTab: "diff", panelTabsClosed: [] });
    expect(runShellCommand("view.reopenClosed", threadRoute())).toBe(false);
    useUi.getState().closePanelTab("browser");
    expect(runShellCommand("view.reopenClosed", threadRoute())).toBe(true);
    expect(useUi.getState()).toMatchObject({ panelOpen: true, panelTab: "browser" });
    expect(runShellCommand("view.reopenClosed", threadRoute())).toBe(false);
  });

  it("stops a running thread and does nothing without a run", async () => {
    withCancel();
    storeThread(thread("t1", { active_run: run() }));
    expect(runShellCommand("thread.stop", threadRoute())).toBe(true);
    await vi.waitFor(() => expect(sent().some((request) => request.method === "POST" && request.url === "/api/runs/r-1/cancel")).toBe(true));

    useWorkspace.setState({ threads: { t1: thread("t1") } });
    expect(runShellCommand("thread.stop", threadRoute())).toBe(false);
  });

  it("deduplicates in-flight fallback thread.stop requests, swallows cancel errors, and allows retry after settlement", async () => {
    let rejectCancel!: (reason: Error) => void;
    let cancelAttempts = 0;
    const real = globalThis.fetch;
    vi.stubGlobal("fetch", vi.fn((input: string, init?: RequestInit) => {
      if (String(input) === "/api/runs/r-1/cancel") {
        cancelAttempts += 1;
        return cancelAttempts === 1
          ? new Promise<Response>((_, reject) => { rejectCancel = reject; })
          : Promise.resolve(new Response(null, { status: 204 }));
      }
      return real(input, init);
    }));
    storeThread(thread("t1", { active_run: run("r-1") }));
    expect(runShellCommand("thread.stop", threadRoute())).toBe(true);
    expect(runShellCommand("thread.stop", threadRoute())).toBe(true);
    await vi.waitFor(() =>
      expect(sent().filter((request) => request.method === "POST" && request.url === "/api/runs/r-1/cancel")).toHaveLength(1),
    );
    rejectCancel(new Error("offline"));
    await vi.waitFor(() => {
      expect(runShellCommand("thread.stop", threadRoute())).toBe(true);
      expect(sent().filter((request) => request.method === "POST" && request.url === "/api/runs/r-1/cancel")).toHaveLength(2);
    });
  });

  it("settles a thread and un-settles a settled one", async () => {
    storeThread(thread("t1"));
    expect(runShellCommand("thread.settle", threadRoute())).toBe(true);
    await vi.waitFor(() => expect(patches().map((request) => request.body)).toContainEqual({ settled: true }));

    const settled = thread("t1", {}, { settled_at: "2026-01-01T00:00:00Z" });
    mock.threads.push(settled);
    useWorkspace.setState({ threads: { t1: settled } });
    expect(runShellCommand("thread.settle", threadRoute())).toBe(true);
    await vi.waitFor(() => expect(patches().map((request) => request.body)).toContainEqual({ settled: false }));
  });

  it("pins a thread and unpins a pinned one", async () => {
    storeThread(thread("t1"));
    expect(runShellCommand("thread.pin", threadRoute())).toBe(true);
    await vi.waitFor(() => expect(patches().map((request) => request.body)).toContainEqual({ pinned: true }));

    const pinned = thread("t1", {}, { pinned_at: "2026-01-01T00:00:00Z" });
    mock.threads.push(pinned);
    useWorkspace.setState({ threads: { t1: pinned } });
    expect(runShellCommand("thread.pin", threadRoute())).toBe(true);
    await vi.waitFor(() => expect(patches().map((request) => request.body)).toContainEqual({ pinned: false }));
  });

  it("copies the thread's linked pull request, or its own reference when there is none", async () => {
    storeThread(thread("t1", { title: "Fix login" }));
    expect(runShellCommand("thread.copyReference", threadRoute())).toBe(true);
    await vi.waitFor(() =>
      expect(vi.mocked(navigator.clipboard.writeText).mock.calls.map(([text]) => text)).toContain("https://example.com/pull/42"),
    );

    mock.fail("/api/threads/t1/pulls", 1, 500, "internal", "No pulls.");
    expect(runShellCommand("thread.copyReference", threadRoute())).toBe(true);
    await vi.waitFor(() =>
      expect(vi.mocked(navigator.clipboard.writeText).mock.calls.map(([text]) => text)).toContain(
        "[Fix login](orbyn://thread/t1)",
      ),
    );
  });

  it("does nothing for a thread command when the route names another page or there is no thread", () => {
    expect(runShellCommand("terminal.toggle", route("#/usage"))).toBe(false);
    expect(runShellCommand("thread.stop", route("#/threads/missing"))).toBe(false);
    expect(runShellCommand("thread.settle", route("#/threads/missing"))).toBe(false);
    expect(runShellCommand("thread.pin", route("#/threads/missing"))).toBe(false);
    expect(runShellCommand("thread.copyReference", route("#/threads/missing"))).toBe(false);
    expect(runShellCommand("thread.unknown", threadRoute())).toBe(false);
  });
});
