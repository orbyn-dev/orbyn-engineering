import { readFileSync } from "node:fs";
import { join } from "node:path";
import { render, screen, waitFor } from "@testing-library/react";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import userEvent from "@testing-library/user-event";
import { useComposerChips } from "../../../product/state/composerChipStore";
import { fileTabId, useUi } from "../../../product/state/ui";
import { useWorkspace } from "../../../product/state/workspace";
import { useEditorSessions } from "../editor/editorSessions";
import { useExplorer } from "../../workspace";
import { SidebarNav } from "../../workspace/sidebar/SidebarChrome";
import { api } from "../../../api/client";
import { installMockFetch, setViewportWidth } from "../../../test-support";
import { App } from "../../../app/App";
import { WithFilePanel } from "../FilePanel";
import { PanelHost } from "../PanelHost";
import { FileTab } from "./FileTab";
import { Viewer } from "./FileViewer";

const openLocation = vi.hoisted(() => vi.fn(async () => undefined));
vi.mock("../../../product/state/navigation/codeNavigation", async (original) => ({
  ...(await original<typeof import("../../../product/state/navigation/codeNavigation")>()),
  openCodeLocation: openLocation,
}));

// #1581: a task-folder reference names a repository by its first segment, and the answer's repo_id is that
// repository, so the file opens as that repository's tab, whose read carries its repo_id.
const REPO = "planner";

beforeEach(() => {
  window.location.hash = "#/threads/t";
  useEditorSessions.setState({ sessions: {}, locked: {} });
  useExplorer.setState({ worktrees: {}, levels: {} } as never);
  useUi.setState({ fileReveal: null });
  useWorkspace.setState({ threads: { t: { id: "t", project_id: "p", cwd: "/task" } as never } });
});
afterEach(() => {
  vi.restoreAllMocks();
});

/** Answers the resolution with the repository given, the worktree list empty and the file's bytes. */
function serve(repoId: string) {
  const asked: string[] = [];
  vi.stubGlobal("fetch", vi.fn(async (input: string) => {
    const url = String(input);
    asked.push(url);
    if (url.endsWith("/paths/resolve")) {
      return new Response(JSON.stringify({ cwd: "/task", checkout_path: "notes.ts", repository_path: "notes.ts", repo_id: repoId }));
    }
    if (url.includes("worktrees")) return new Response(JSON.stringify({ worktrees: [] }));
    if (url.includes("/api/editors")) return new Response("[]");
    return new Response(JSON.stringify({ path: "notes.ts", revision: "r1", content: "export {};\n", size: 10, binary: false, truncated: false }));
  }));
  return asked;
}

const readPath = (asked: string[]) => new URL(asked.find((url) => url.includes("/files/content"))!, "http://127.0.0.1").searchParams;

it("opens the repository's tab for a task-folder reference that names another repository", async () => {
  const target = { kind: "thread", path: `${REPO}/notes.ts` } as const;
  const taskFolderTab = fileTabId(target);
  const repoTab = fileTabId({ kind: "thread", path: "notes.ts", repoId: REPO });
  serve(REPO);
  // The task-folder tab is open, so its removal is what the handoff does and not an empty order.
  useUi.getState().openFileTab(target);
  expect(useUi.getState().panelTabOrder).toContain(taskFolderTab);
  const view = render(<FileTab id={taskFolderTab} threadId="t" />);

  // The tab that opens is that repository's, at the path inside its worktree, and the task-folder tab is gone.
  await waitFor(() => expect(useUi.getState().panelTab).toBe(repoTab));
  expect(useUi.getState().panelTabOrder).toContain(repoTab);
  expect(useUi.getState().panelTabOrder).not.toContain(taskFolderTab);
  view.unmount();

  // Its read names the repository, so the bytes are that worktree's file and never the primary's.
  const asked = serve(REPO);
  render(<FileTab id={repoTab} threadId="t" />);
  expect(await screen.findByRole("textbox", { name: "Edit notes.ts" })).toBeInTheDocument();
  expect(readPath(asked).get("repo_id")).toBe(REPO);
  expect(readPath(asked).get("path")).toBe("notes.ts");
});

it("keeps the thread's own tab when the reference resolves in its own checkout", async () => {
  // The primary repository is the thread's own checkout, so its coordinates open the tab it always has.
  const taskFolderTab = fileTabId({ kind: "thread", path: "notes.ts" });
  const asked = serve("p");
  render(<FileTab id={taskFolderTab} threadId="t" />);

  expect(await screen.findByRole("textbox", { name: "Edit notes.ts" })).toBeInTheDocument();
  expect(useUi.getState().panelTabOrder).not.toContain(fileTabId({ kind: "thread", path: "notes.ts", repoId: "p" }));
  expect(readPath(asked).has("repo_id")).toBe(false);
});

it("names the primary repository on a file chip as Changes names it, so one file is one key in Send all", async () => {
  // The repository's folder name arrives with a stray control character; Changes shows it without, and so must the chip.
  const tab = fileTabId({ kind: "thread", path: "README.md", repoId: "p", primary: true });
  vi.stubGlobal("fetch", vi.fn(async (input: string) => {
    const url = String(input);
    if (url.endsWith("/paths/resolve")) return new Response(JSON.stringify({ cwd: "/task", checkout_path: "README.md", repository_path: "README.md" }));
    if (url.includes("worktrees")) return new Response(JSON.stringify({ worktrees: [] }));
    if (url.includes("/api/editors")) return new Response("[]");
    return new Response(JSON.stringify({ path: "README.md", revision: "r1", content: "# app\n", size: 6, binary: false, truncated: false }));
  }));
  render(<FileTab id={tab} threadId="t" repoName={"orbyn\u0007-app"} />);
  await userEvent.click(await screen.findByRole("button", { name: "Add file to message" }));
  expect(useComposerChips.getState().chips.t![0]).toMatchObject({ kind: "file", path: "README.md", repoName: "orbyn -app" });
});

it("dedupes a read-only preview and exposes Open in Code inside an active thread", async () => {
  useWorkspace.setState({ threads: { t: { id: "t", project_id: "p", cwd: "/task", worktree: null } as never } });
  useExplorer.setState({
    worktrees: {
      p: {
        data: {
          project_id: "p", git: true,
          worktrees: [{ id: "w-other", path: "/other", name: "other", branch: "main", detached: false, head: "abc", is_main: false, is_subfolder: false, read_only: false, read_only_reason: null, dirty: null, threads: [] }],
        },
        loading: false, error: null,
      },
    },
  } as never);
  vi.stubGlobal("fetch", vi.fn(async (input: string) => {
    const url = String(input);
    if (url.includes("/file?")) return new Response(JSON.stringify({ worktree_id: "w-other", path: "src/a.ts", kind: "text", content: "const a = 1;\n", size: 13, read_only: false }));
    return new Response("{}");
  }));
  openLocation.mockClear();
  const tab = fileTabId({ kind: "explorer", projectId: "p", worktreeId: "w-other", path: "src/a.ts" });
  render(<FileTab id={tab} threadId="t" />);
  const open = await screen.findByRole("button", { name: "Open in Code" });
  expect(screen.getAllByText(/Read-only/)).toHaveLength(1);
  expect(screen.queryByText("Read-only", { selector: ".ed-end" })).toBeNull();
  expect(screen.queryByText("a.ts")).toBeNull();
  expect(await screen.findByRole("textbox", { name: "Read src/a.ts" })).toBeInTheDocument();
  await userEvent.click(open);
  expect(openLocation).toHaveBeenCalledWith(expect.objectContaining({
    project_id: "p", worktreeId: "w-other", path: "src/a.ts", switch_to_ide: true,
  }));
});

it("gives the docked file aside its requested width token and movement marker", () => {
  serve("p");
  setViewportWidth(1160);
  const tab = fileTabId({ kind: "thread", path: "notes.ts" });
  useUi.setState({
    ideIntegrated: false,
    workspaceLayout: "console",
    panelOpen: true,
    panelTabOrder: [tab],
    panelTab: tab,
    panelWidth: 520,
  });
  const { container } = render(
    <WithFilePanel>
      <div>Page content</div>
    </WithFilePanel>,
  );
  const aside = container.querySelector<HTMLElement>("aside.context")!;
  expect(aside).toHaveAttribute("data-moves", "true");
  expect(aside.style.width).toBe("520px");
  expect(aside.style.getPropertyValue("--panel-request")).toBe("520px");
});

it("shows a Read-only banner for a permission read-only file", async () => {
  vi.stubGlobal("fetch", vi.fn(async (input: string) => {
    const url = String(input);
    if (url.includes("/files/content")) return new Response(JSON.stringify({ path: "notes.ts", revision: "r1", content: "one\n", size: 4, binary: false, truncated: false, read_only: true }));
    return new Response("{}");
  }));
  render(<Viewer threadId="t" tabId="tab" path="notes.ts" line={null} />);
  expect(await screen.findByRole("textbox", { name: "Read notes.ts" })).toBeInTheDocument();
  expect(screen.getByText("Read-only. This file cannot be written here.")).toBeVisible();
});

it("opens a foreign repository's read-only preview in Code", async () => {
  vi.stubGlobal("fetch", vi.fn(async (input: string) => {
    const url = String(input);
    if (url.includes("/files/content")) return new Response(JSON.stringify({ path: "notes.ts", revision: "r1", content: "one\n", size: 4, binary: false, truncated: false, read_only: true }));
    return new Response("{}");
  }));
  openLocation.mockClear();
  render(<Viewer threadId="t" tabId="planner" path="notes.ts" repoId={REPO} repoName="orbyn-planner" line={null} />);
  expect(await screen.findByRole("textbox", { name: "Read notes.ts" })).toBeInTheDocument();
  expect(screen.getByText("Read-only. This file cannot be written here.")).toBeVisible();
  await userEvent.click(screen.getByRole("button", { name: "Open in Code" }));
  expect(openLocation).toHaveBeenCalledWith(expect.objectContaining({
    project_id: "p", path: "notes.ts", repoId: REPO, worktreePath: "/task/orbyn-planner", switch_to_ide: true,
  }));
});

it("keeps the cited standalone controls at the 24px hit target minimum", () => {
  const checks: [string, RegExp][] = [
    ["ui/native/native.css", /\.native-toggle-track \{[^}]*height:\s*24px;/s],
    ["features/thread/styles/thread-core.css", /\.text-action \{[^}]*min-width:\s*24px;[^}]*min-height:\s*24px;/s],
    ["features/settings/ProviderInstances.css", /\.inst-chip-remove \{[^}]*width:\s*24px;[^}]*height:\s*24px;/s],
    ["styles/thread-panels.css", /\.surface-tab \.icon-btn \{[^}]*width:\s*24px;[^}]*height:\s*24px;/s],
    ["features/pulls/pulls.css", /\.pull-slot \{[^}]*height:\s*24px;/s],
    ["features/pulls/pulls.css", /\.pull-skel-circles i \{[^}]*width:\s*24px;[^}]*height:\s*24px;/s],
    ["features/pulls/pulls.css", /\.pull-mine\[data-tone="act"\] \{[^}]*height:\s*24px;/s],
    ["features/pulls/pulls.css", /\.pull-av \{[^}]*width:\s*24px;[^}]*height:\s*24px;/s],
    ["features/pulls/pullsToolbar.css", /\.pulls-x \{[^}]*width:\s*24px;[^}]*height:\s*24px;/s],
    ["features/pulls/pullsToolbar.css", /\.pulls-clear \{[^}]*width:\s*24px;[^}]*height:\s*24px;/s],
  ];
  for (const [path, pattern] of checks) expect(readFileSync(join(process.cwd(), "src", path), "utf8"), path).toMatch(pattern);
});

it("hides the duplicate file title and Read-only pill while a preview tab is locked", async () => {
  installMockFetch();
  vi.spyOn(api, "diff").mockResolvedValue([]);
  vi.spyOn(api, "keybindings").mockResolvedValue({ rules: [], issues: [] } as never);
  const thread = { id: "thread-1", project_id: "p", cwd: "/task", engine: "claude" };
  useWorkspace.setState({
    threads: { "thread-1": thread as never },
    projects: { data: [{ id: "p", name: "app", is_git: true, trusted: true } as never], loading: false, error: null },
  });
  useExplorer.setState({
    worktrees: {
      p: {
        data: {
          project_id: "p", git: true,
          worktrees: [{ id: "w", path: "/task", name: "main", branch: "main", detached: false, head: "abc", is_main: true, is_subfolder: false, read_only: false, read_only_reason: null, dirty: null, threads: [] }],
        },
        loading: false, error: null,
      },
    },
    levels: {},
  } as never);
  const FILE = fileTabId({ kind: "explorer", projectId: "p", worktreeId: "w", path: "notes.md" });
  useUi.setState({ panelOpen: true, panelTab: "diff", panelTabOrder: ["diff", FILE], panelTabsClosed: [] });
  useEditorSessions.setState({ sessions: {}, locked: {} });
  useEditorSessions.getState().lock("thread-1", FILE, true);
  render(<PanelHost thread={thread as never} mode="docked" closing={false} moves={false} maximized={false} onToggleMaximize={() => undefined} onReturn={() => undefined} />);
  await userEvent.click(screen.getByRole("tab", { name: "notes.md" }));
  expect(document.querySelector(".ctx-title b")).toBeNull();
  expect(screen.queryByText("Read-only")).toBeNull();
  useEditorSessions.getState().lock("thread-1", FILE, false);
});

it("labels the sidebar return link for a project view", () => {
  render(<SidebarNav route={{ name: "pulls" }} returnTo={{ name: "project", projectId: "p-app" }} />);
  expect(screen.getByRole("link", { name: "Back to project" })).toHaveAttribute("href", "#/projects/p-app");
});

it("puts a visible Exit Focus control in the title bar and returns focus to the composer", async () => {
  useWorkspace.setState(useWorkspace.getInitialState(), true);
  installMockFetch();
  setViewportWidth(1160);
  window.location.hash = "#/threads/t-done";
  useUi.getState().setPrefs({ welcomeDone: true });
  useUi.setState({ panelOpen: false, terminalOpen: false });
  const user = userEvent.setup();
  render(<App />);
  await screen.findByRole("textbox", { name: /^Message/ }, { timeout: 8000 });
  await user.click(await screen.findByRole("button", { name: "Search chats" }, { timeout: 8000 }));
  await user.click(await screen.findByRole("button", { name: /^Focus view/ }));
  expect(screen.queryByRole("navigation", { name: "Workspace" })).toBeNull();
  expect(screen.getByRole("button", { name: "Exit Focus" })).toBeVisible();
  await user.click(screen.getByRole("button", { name: "Exit Focus" }));
  expect(screen.getByRole("navigation", { name: "Workspace" })).toBeVisible();
  expect(screen.getByRole("textbox", { name: /^Message/ })).toHaveFocus();
});

it("keeps Search reachable from the title bar on a narrow window", async () => {
  useWorkspace.setState(useWorkspace.getInitialState(), true);
  installMockFetch();
  setViewportWidth(375);
  window.location.hash = "#/threads/t-done";
  useUi.getState().setPrefs({ welcomeDone: true });
  render(<App />);
  const search = await screen.findByRole("button", { name: "Search chats" }, { timeout: 8000 });
  expect(search).toBeVisible();
  await userEvent.click(search);
  expect(await screen.findByRole("dialog", { name: "Search chats" })).toBeVisible();
});
