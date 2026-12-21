import { act, render, screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { ExplorerWorktree } from "../../../../generated/ExplorerWorktree";
import type { ThreadRestorePreview } from "../../../../generated/ThreadRestorePreview";
import { api } from "../../../../api/client";
import { fileTabId, useUi } from "../../../../product/state/ui";
import { useWorkspace } from "../../../../product/state/workspace";
import { useExplorer } from "../../../workspace";
import { PanelHost } from "../../PanelHost";
import { FileTab } from "../FileTab";

let personKeyAllowed = true;
vi.mock("../../../../api/personKey", async (original) => ({
  ...(await original<typeof import("../../../../api/personKey")>()),
  canSendPersonKey: () => personKeyAllowed,
}));

const PREVIEW: ThreadRestorePreview = {
  thread_id: "t-1",
  project_id: "p-1",
  path: "/workspace/Atlas-wt/notifications",
  branch: "feat/notifications",
  revision: "a41c9e2b7d104e8f9a1234567890abcdef123456",
  warning: "Only committed files at this revision can be restored. Uncommitted work cannot be recovered. Setup will not run.",
};

const WORKTREE_TAB = fileTabId({ kind: "worktree", projectId: "p-1", worktreeId: "wt-1" });

const RESTORED_WORKTREE = {
  id: "wt-1",
  path: PREVIEW.path,
  name: "notifications",
  branch: PREVIEW.branch,
  detached: false,
  head: "a41c9e2",
  is_main: false,
  is_subfolder: false,
  read_only: false,
  read_only_reason: null,
  dirty: null,
  threads: [{ id: "t-1", title: "Notifications", running: false }],
};

const RESTORED_WORKTREES_JSON = JSON.stringify({
  project_id: "p-1",
  git: true,
  worktrees: [RESTORED_WORKTREE],
});

function seedManagedThread() {
  useWorkspace.setState({
    threads: {
      "t-1": {
        id: "t-1",
        project_id: "p-1",
        cwd: PREVIEW.path,
        worktree: { path: PREVIEW.path, branch: PREVIEW.branch, base: "main" },
      } as never,
    },
  });
}

const MISSING: ExplorerWorktree = { ...RESTORED_WORKTREE, read_only: true, read_only_reason: "missing" };

function seedMissingExplorerWorktree(worktrees: ExplorerWorktree[] = [MISSING]) {
  useExplorer.setState({
    worktrees: {
      "p-1": { data: { project_id: "p-1", git: true, worktrees }, loading: false, error: null },
    },
    levels: {},
    repoLevels: {},
    shown: {},
  });
}

function seedPanelThread() {
  const thread = {
    id: "t-1",
    project_id: "p-1",
    cwd: PREVIEW.path,
    engine: "claude",
    worktree: { path: PREVIEW.path, branch: PREVIEW.branch, base: "main" },
  };
  useWorkspace.setState({
    threads: { "t-1": thread as never },
    projects: { data: [{ id: "p-1", name: "Atlas", is_git: true, trusted: true } as never], loading: false, error: null },
  });
  return thread;
}

function showPanel(thread: ReturnType<typeof seedPanelThread>) {
  render(
    <PanelHost
      thread={thread as never}
      mode="docked"
      closing={false}
      moves={false}
      maximized={false}
      onToggleMaximize={() => undefined}
      onReturn={() => undefined}
    />,
  );
}

function mockRestoredFile() {
  const resolvePath = vi.fn(() => Response.json({ cwd: PREVIEW.path, checkout_path: "src/settings.ts", repository_path: "src/settings.ts" }));
  vi.stubGlobal("fetch", vi.fn(async (url: string) => {
    if (url.endsWith("/api/threads/t-1/worktree/restore")) return Response.json(PREVIEW);
    if (url.includes("/api/projects/p-1/worktrees")) return new Response(RESTORED_WORKTREES_JSON);
    if (url.endsWith("/paths/resolve")) return resolvePath();
    if (url.includes("/files/content")) {
      return Response.json({ path: "src/settings.ts", revision: "r1", content: "export const ok = true;\n", size: 24, binary: false, truncated: false });
    }
    return Response.json([]);
  }));
  return resolvePath;
}

beforeEach(() => {
  personKeyAllowed = true;
  window.location.hash = "#/threads/t-1";
  useExplorer.getState().reset();
  useWorkspace.setState({ threads: {} } as never);
});

afterEach(() => {
  vi.restoreAllMocks();
});

describe("MissingWorktreeRestore", () => {
  it("fetches and displays the restore preview without auto-restoring", async () => {
    seedManagedThread();
    seedMissingExplorerWorktree();

    const calls: { method: string; url: string }[] = [];
    vi.stubGlobal(
      "fetch",
      vi.fn(async (input: string, init?: RequestInit) => {
        const method = (init?.method ?? "GET").toUpperCase();
        const url = String(input);
        calls.push({ method, url });
        if (url.endsWith("/api/threads/t-1/worktree/restore") && method === "GET") {
          return new Response(JSON.stringify(PREVIEW), { status: 200 });
        }
        return new Response("{}", { status: 200 });
      }),
    );

    render(<FileTab id={WORKTREE_TAB} threadId="t-1" />);

    const region = await screen.findByRole("region", { name: "Missing managed worktree" });
    expect(region).toHaveAttribute("data-worktree-state", "missing");
    expect(region).toHaveAttribute("data-restore-preview", "true");
    expect(screen.getByText("feat/notifications · a41c9e2")).toBeVisible();
    expect(screen.getByText(PREVIEW.path)).toBeVisible();
    expect(screen.getByText(/Uncommitted work cannot be recovered/)).toBeVisible();
    expect(screen.getByRole("button", { name: "Restore worktree" })).toBeVisible();

    expect(calls.filter((call) => call.url.endsWith("/worktree/restore"))).toEqual([
      { method: "GET", url: expect.stringContaining("/api/threads/t-1/worktree/restore") },
    ]);
  });

  it("invokes restore on explicit confirmation, refreshes Files Explorer, and moves focus cleanly", async () => {
    seedManagedThread();
    seedMissingExplorerWorktree();

    let postBody: ThreadRestorePreview | null = null;
    let worktreeRefreshCount = 0;

    vi.stubGlobal(
      "fetch",
      vi.fn(async (input: string, init?: RequestInit) => {
        const method = (init?.method ?? "GET").toUpperCase();
        const url = String(input);
        if (url.endsWith("/api/threads/t-1/worktree/restore") && method === "GET") {
          return new Response(JSON.stringify(PREVIEW), { status: 200 });
        }
        if (url.endsWith("/api/threads/t-1/worktree/restore") && method === "POST") {
          postBody = JSON.parse(String(init?.body)) as ThreadRestorePreview;
          return new Response(JSON.stringify(PREVIEW), { status: 200 });
        }
        if (url.includes("/api/projects/p-1/worktrees")) {
          worktreeRefreshCount += 1;
          return new Response(RESTORED_WORKTREES_JSON, { status: 200 });
        }
        return new Response("{}", { status: 200 });
      }),
    );

    const user = userEvent.setup();
    render(<FileTab id={WORKTREE_TAB} threadId="t-1" />);

    const restoreBtn = await screen.findByRole("button", { name: "Restore worktree" });
    restoreBtn.focus();
    await user.keyboard("{Enter}");

    const status = await screen.findByRole("status");
    expect(status).toHaveAttribute("data-worktree-state", "restored");
    expect(screen.getByText("Worktree restored")).toBeVisible();
    expect(screen.queryByText("This worktree is missing from disk.")).toBeNull();
    expect(status).toHaveFocus();

    expect(postBody).toEqual(PREVIEW);
    expect(worktreeRefreshCount).toBe(1);
    expect(useExplorer.getState().worktrees["p-1"]?.data?.worktrees[0]?.read_only_reason).toBeNull();
  });

  it("keeps a successful receipt separate from failed list reads across tab visits", async () => {
    seedManagedThread();
    seedMissingExplorerWorktree();
    let reads = 0;
    let release!: (response: Response) => void;
    const calls: string[] = [];
    vi.stubGlobal("fetch", vi.fn(async (url: string, init?: RequestInit) => {
      if (!url.includes("/worktrees")) {
        calls.push(init?.method ?? "GET");
        return Response.json(PREVIEW);
      }
      if (++reads === 2) return new Promise<Response>((resolve) => { release = resolve; });
      if (reads === 1) return Response.json({ code: "git_error", message: "Explorer unavailable" }, { status: 503 });
      return new Response(RESTORED_WORKTREES_JSON);
    }));
    const user = userEvent.setup();
    const tab = <FileTab id={WORKTREE_TAB} threadId="t-1" />;
    const view = render(tab);
    await user.click(await screen.findByRole("button", { name: "Restore worktree" }));
    expect(await screen.findByText("Worktree restored")).toBeVisible();
    expect(screen.queryByText("Explorer ready")).toBeNull();
    expect(await screen.findByText("Explorer unavailable")).toBeVisible();
    await user.click(screen.getByRole("button", { name: "Refresh explorer" }));
    expect(screen.getByText("Worktree restored")).toBeVisible();
    expect(screen.getByRole("button", { name: "Refresh explorer" })).toBeDisabled();
    expect(screen.queryByText("Explorer ready")).toBeNull();
    release(Response.json({ code: "git_error", message: "Explorer unavailable" }, { status: 503 }));
    expect(await screen.findByText("Explorer unavailable")).toBeVisible();
    view.unmount();
    render(tab);
    await user.click(await screen.findByRole("button", { name: "Retry" }));
    expect(await screen.findByText("Explorer ready")).toBeVisible();
    expect(calls).toEqual(["GET", "POST"]);
    expect(reads).toBe(3);
  });

  it("retires the old preview during Refresh and confirms only the new tip", async () => {
    seedManagedThread();
    seedMissingExplorerWorktree();
    const next = { ...PREVIEW, revision: "b".repeat(40) };
    const writes: ThreadRestorePreview[] = [];
    let release!: (response: Response) => void;
    let reads = 0;
    vi.stubGlobal("fetch", vi.fn(async (url: string, init?: RequestInit) => {
      if (url.includes("/worktrees")) {
        if (writes.length) return new Response(RESTORED_WORKTREES_JSON);
        return new Promise<Response>((resolve) => { release = resolve; });
      }
      if (init?.method === "POST") {
        writes.push(JSON.parse(String(init.body)));
        return Response.json(next);
      }
      return Response.json(reads++ ? next : PREVIEW);
    }));
    const user = userEvent.setup();
    render(<FileTab id={WORKTREE_TAB} threadId="t-1" />);
    await user.click(await screen.findByRole("button", { name: "Refresh" }));
    expect(screen.queryByRole("button", { name: "Restore worktree" })).toBeNull();
    expect(reads).toBe(1);
    release(Response.json({ project_id: "p-1", git: true, worktrees: [{ ...MISSING, head: "bbbbbbb" }] }));
    expect(await screen.findByTitle(next.revision)).toBeVisible();
    expect(writes).toEqual([]);
    await user.click(screen.getByRole("button", { name: "Restore worktree" }));
    expect(await screen.findByText("Worktree restored")).toBeVisible();
    expect(writes).toEqual([next]);
  });

  it("keeps typing focus on late failure and retries a failed list refresh without a write", async () => {
    seedManagedThread();
    seedMissingExplorerWorktree();
    let release!: (response: Response) => void;
    let lists = 0;
    let previews = 0;
    const fetch = vi.fn(async (url: string, _init?: RequestInit) => {
      if (url.includes("/worktrees")) {
        if (++lists === 1) return Response.json({ code: "git_error", message: "Explorer unavailable" }, { status: 503 });
        return Response.json({ project_id: "p-1", git: true, worktrees: [MISSING] });
      }
      if (++previews === 1) return new Promise<Response>((resolve) => { release = resolve; });
      return Response.json(PREVIEW);
    });
    vi.stubGlobal("fetch", fetch);
    const user = userEvent.setup();
    render(<><textarea aria-label="Message" /><FileTab id={WORKTREE_TAB} threadId="t-1" /></>);
    const composer = screen.getByRole("textbox");
    composer.focus();
    await waitFor(() => expect(previews).toBe(1));
    release(Response.json({ code: "git_error", message: "Preview unavailable" }, { status: 400 }));
    expect(await screen.findByRole("alert")).toBeVisible();
    expect(composer).toHaveFocus();
    await user.click(screen.getByRole("button", { name: "Refresh" }));
    expect(await screen.findByText("Explorer unavailable")).toBeVisible();
    expect(screen.queryByRole("button", { name: "Refresh" })).toBeNull();
    expect(screen.queryByRole("button", { name: "Restore worktree" })).toBeNull();
    expect(previews).toBe(1);
    await user.click(screen.getByRole("button", { name: "Retry" }));
    expect(await screen.findByRole("button", { name: "Restore worktree" })).toBeEnabled();
    expect(lists).toBe(2);
    expect(previews).toBe(2);
    expect(fetch.mock.calls.every(([, init]) => init?.method === "GET")).toBe(true);
  });

  it("stops at the Explorer refresh if the folder has returned", async () => {
    seedManagedThread();
    seedMissingExplorerWorktree();
    const request = vi.fn(async (url: string) => url.includes("/worktrees")
      ? new Response(RESTORED_WORKTREES_JSON) : Response.json(PREVIEW));
    vi.stubGlobal("fetch", request);
    const user = userEvent.setup();
    render(<FileTab id={WORKTREE_TAB} threadId="t-1" />);
    await user.click(await screen.findByRole("button", { name: "Refresh" }));
    expect(await screen.findByText("Explorer ready")).toBeVisible();
    expect(request).toHaveBeenCalledTimes(2);
    act(() => seedMissingExplorerWorktree());
    expect(await screen.findByRole("button", { name: "Restore worktree" })).toBeEnabled();
    expect(request).toHaveBeenCalledTimes(3);
  });

  it("handles occupied-path restore refusal and recovers after Retry", async () => {
    seedManagedThread();
    seedMissingExplorerWorktree();

    let getCount = 0;
    let postCount = 0;

    vi.stubGlobal(
      "fetch",
      vi.fn(async (input: string, init?: RequestInit) => {
        const method = (init?.method ?? "GET").toUpperCase();
        const url = String(input);
        if (url.endsWith("/api/threads/t-1/worktree/restore") && method === "GET") {
          getCount += 1;
          return new Response(JSON.stringify(PREVIEW), { status: 200 });
        }
        if (url.endsWith("/api/threads/t-1/worktree/restore") && method === "POST") {
          postCount += 1;
          if (postCount === 1) {
            return new Response(
              JSON.stringify({ code: "stale", message: "Destination path is occupied by another folder. Move it aside and retry." }),
              { status: 409 },
            );
          }
          return new Response(JSON.stringify(PREVIEW), { status: 200 });
        }
        if (url.includes("/api/projects/p-1/worktrees")) {
          return new Response(RESTORED_WORKTREES_JSON, { status: 200 });
        }
        return new Response("{}", { status: 200 });
      }),
    );

    const user = userEvent.setup();
    render(<FileTab id={WORKTREE_TAB} threadId="t-1" />);

    await user.click(await screen.findByRole("button", { name: "Restore worktree" }));

    const alert = await screen.findByRole("alert");
    expect(alert).toHaveAttribute("data-worktree-state", "error");
    expect(screen.getByText("Couldn’t restore worktree")).toBeVisible();
    expect(screen.getByText(/Destination path is occupied/)).toBeVisible();

    const retryBtn = screen.getByRole("button", { name: "Retry" });
    expect(retryBtn).toHaveFocus();

    await user.click(retryBtn);

    await screen.findByRole("region", { name: "Missing managed worktree" });
    expect(getCount).toBe(2);
    const restoreBtnAfterRetry = screen.getByRole("button", { name: "Restore worktree" });
    expect(restoreBtnAfterRetry).toHaveFocus();

    await user.click(restoreBtnAfterRetry);
    expect(await screen.findByText("Worktree restored")).toBeVisible();
    expect(postCount).toBe(2);
  });

  it("handles deleted-branch preview refusal and recovers on Retry", async () => {
    seedManagedThread();
    seedMissingExplorerWorktree();

    let getCount = 0;
    vi.stubGlobal(
      "fetch",
      vi.fn(async (input: string) => {
        const url = String(input);
        if (url.endsWith("/api/threads/t-1/worktree/restore")) {
          getCount += 1;
          if (getCount === 1) {
            return new Response(
              JSON.stringify({ code: "git_error", message: "The missing checkout no longer matches its registration or branch." }),
              { status: 400 },
            );
          }
          return new Response(JSON.stringify(PREVIEW), { status: 200 });
        }
        return new Response("{}", { status: 200 });
      }),
    );

    const user = userEvent.setup();
    render(<FileTab id={WORKTREE_TAB} threadId="t-1" />);

    expect(await screen.findByRole("alert")).toBeVisible();
    expect(screen.getByText("Couldn’t load restore preview")).toBeVisible();
    expect(screen.getByText(/no longer matches its registration or branch/)).toBeVisible();

    const retryBtn = screen.getByRole("button", { name: "Retry" });
    expect(retryBtn).toHaveFocus();

    await user.click(retryBtn);
    expect(await screen.findByRole("region", { name: "Missing managed worktree" })).toBeVisible();
    expect(getCount).toBe(2);
  });

  it("keeps the plain refresh fallback when no managed thread owns the missing worktree", async () => {
    useWorkspace.setState({
      threads: {
        "t-plain": { id: "t-plain", project_id: "p-1", cwd: "/workspace/Atlas", worktree: null } as never,
      },
    });
    const fetchSpy = vi.fn(async () => new Response("{}", { status: 200 }));
    vi.stubGlobal("fetch", fetchSpy);

    render(<FileTab id={WORKTREE_TAB} threadId="t-plain" />);

    expect(screen.getByText("Nothing to browse")).toBeVisible();
    expect(screen.getByRole("button", { name: "Refresh" })).toBeVisible();
    await waitFor(() => expect(fetchSpy).not.toHaveBeenCalled());
  });

  it("falls back to plain refresh without fetching preview for an unowned missing worktree", async () => {
    seedManagedThread();
    seedMissingExplorerWorktree([{
      ...MISSING, path: "/workspace/Atlas-wt/other-branch", name: "other-branch",
      branch: "feat/other", head: "deadbee", threads: [],
    }]);
    const fetchSpy = vi.fn(async () => new Response("{}", { status: 200 }));
    vi.stubGlobal("fetch", fetchSpy);

    render(<FileTab id={WORKTREE_TAB} threadId="t-1" />);

    expect(screen.getByText("Nothing to browse")).toBeVisible();
    expect(screen.getByRole("button", { name: "Refresh" })).toBeVisible();
    await waitFor(() => expect(fetchSpy).not.toHaveBeenCalled());
  });

  it("shows preview without Restore worktree button when person key is unavailable", async () => {
    personKeyAllowed = false;
    seedManagedThread();
    seedMissingExplorerWorktree();

    vi.stubGlobal(
      "fetch",
      vi.fn(async (input: string) => {
        if (String(input).endsWith("/api/threads/t-1/worktree/restore")) {
          return new Response(JSON.stringify(PREVIEW), { status: 200 });
        }
        return new Response("{}", { status: 200 });
      }),
    );

    render(<FileTab id={WORKTREE_TAB} threadId="t-1" />);

    expect(await screen.findByRole("region", { name: "Missing managed worktree" })).toBeVisible();
    expect(screen.queryByRole("button", { name: "Restore worktree" })).toBeNull();
    expect(screen.getByText("Open the desktop app to restore this worktree.")).toBeVisible();
  });

  it("shows restore UI for an open ExplorerFile tab whose worktree is missing and reloads the file after restore", async () => {
    seedManagedThread();
    seedMissingExplorerWorktree();

    mockRestoredFile();

    const user = userEvent.setup();
    const explorerTab = fileTabId({ kind: "explorer", projectId: "p-1", worktreeId: "wt-1", path: "src/settings.ts" });
    render(<FileTab id={explorerTab} threadId="t-1" />);

    expect(await screen.findByRole("region", { name: "Missing managed worktree" })).toBeVisible();
    await user.click(screen.getByRole("button", { name: "Restore worktree" }));
    expect(await screen.findByRole("textbox", { name: "Edit src/settings.ts" })).toBeInTheDocument();
  });

  it("PanelHost keeps the active thread's missing managed worktree tab reachable while hiding unrelated missing worktrees", async () => {
    const thread = seedPanelThread();
    seedMissingExplorerWorktree([MISSING, {
      ...MISSING, id: "wt-other", path: "/workspace/Atlas-wt/unrelated",
      name: "unrelated", branch: "feat/unrelated", threads: [],
    }]);

    vi.spyOn(api, "diff").mockResolvedValue([]);
    vi.spyOn(api, "keybindings").mockResolvedValue({ rules: [], issues: [] } as never);
    let previewGets = 0;
    let restores = 0;
    let confirm!: (response: Response) => void;
    const lists: Array<(response: Response) => void> = [];
    vi.stubGlobal("fetch", vi.fn(async (url: string, init?: RequestInit) => {
      if (url.endsWith("/api/threads/t-1/worktree/restore")) {
        if (init?.method === "POST") {
          restores += 1;
          return new Promise<Response>((resolve) => { confirm = resolve; });
        }
        previewGets += 1;
        return Response.json(PREVIEW);
      }
      if (url.includes("/api/projects/p-1/worktrees")) return new Promise<Response>((resolve) => lists.push(resolve));
      return Response.json(url.endsWith("/jj") ? null : []);
    }));

    const unrelatedTab = fileTabId({ kind: "worktree", projectId: "p-1", worktreeId: "wt-other" });
    useUi.setState({
      panelOpen: true,
      panelTab: WORKTREE_TAB,
      panelTabOrder: ["diff", WORKTREE_TAB, unrelatedTab],
      panelTabsClosed: [],
    });

    const user = userEvent.setup();
    showPanel(thread);

    expect(await screen.findByRole("region", { name: "Missing managed worktree" })).toBeVisible();
    expect(screen.getAllByRole("tab", { name: "Worktree" })).toHaveLength(1);
    expect(previewGets).toBe(1);

    await user.click(screen.getByRole("button", { name: "Restore worktree" }));
    await waitFor(() => expect(restores).toBe(1));
    let older!: Promise<void>;
    act(() => { older = useExplorer.getState().loadWorktrees("p-1", { thread: "t-1", refresh: true }); });
    await waitFor(() => expect(lists).toHaveLength(1));
    confirm(Response.json(PREVIEW));
    await screen.findByText("Worktree restored");
    await act(async () => {
      lists[0]!(Response.json({ project_id: "p-1", git: true, worktrees: [MISSING] }));
      await older;
    });
    expect(previewGets).toBe(1);
    expect(useExplorer.getState().worktrees["p-1"]?.loading).toBe(true);
    await waitFor(() => expect(lists).toHaveLength(2));
    lists[1]!(new Response(RESTORED_WORKTREES_JSON));
    await screen.findByText("Explorer ready");
    const restored = await screen.findByText("Worktree restored");
    expect(restored.closest("[data-worktree-state]")).toHaveAttribute("data-worktree-state", "restored");
    expect(previewGets).toBe(1);
    await user.click(screen.getByRole("tab", { name: "Changes" }));
    expect(screen.queryByText("Worktree restored")).toBeNull();
    await user.click(screen.getByRole("tab", { name: "Worktree" }));
    expect(previewGets).toBe(1);
    expect(restores).toBe(1);
    expect(screen.getByText("Explorer ready")).toBeVisible();
    expect(screen.queryByText("This worktree is missing from disk.")).toBeNull();
    expect(screen.queryByRole("button", { name: "Restore worktree" })).toBeNull();
    expect(screen.queryByRole("alert")).toBeNull();

    act(() => seedMissingExplorerWorktree());
    expect(await screen.findByRole("button", { name: "Restore worktree" })).toBeEnabled();
    expect(previewGets).toBe(2);
    expect(restores).toBe(1);
  });

  it("PanelHost renders MissingWorktree for a thread file tab without resolving paths until restored", async () => {
    const thread = seedPanelThread();
    seedMissingExplorerWorktree();

    vi.spyOn(api, "diff").mockResolvedValue([]);
    vi.spyOn(api, "keybindings").mockResolvedValue({ rules: [], issues: [] } as never);
    const resolvePath = mockRestoredFile();

    const threadFileTab = fileTabId({ kind: "thread", path: "src/settings.ts" });
    useUi.setState({
      panelOpen: true,
      panelTab: threadFileTab,
      panelTabOrder: ["diff", threadFileTab],
      panelTabsClosed: [],
    });

    const user = userEvent.setup();
    showPanel(thread);

    expect(await screen.findByRole("region", { name: "Missing managed worktree" })).toBeVisible();
    expect(resolvePath).not.toHaveBeenCalled();

    await user.click(screen.getByRole("button", { name: "Restore worktree" }));
    expect(await screen.findByRole("textbox", { name: "Edit src/settings.ts" })).toBeInTheDocument();
    expect(resolvePath).toHaveBeenCalledTimes(1);
  });
});
