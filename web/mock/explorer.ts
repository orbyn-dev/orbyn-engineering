/**
 * The mock's left explorer and Code checkout routes (`/api/projects/{id}/worktrees*`).
 * Every worktree has its own isolated copy of files, staging state, and checkout terminals,
 * and resets cleanly when the mock API resets.
 */
import type { ExplorerWorktree } from "../src/generated/ExplorerWorktree.ts";
import type { ExplorerWorktrees } from "../src/generated/ExplorerWorktrees.ts";
import type { Project, Thread } from "../src/api/types.ts";
import { err, type MockResponse } from "./api/types.ts";
import { createCheckoutFilesStore, type CheckoutContext } from "./ide/checkoutFiles.ts";
import { createCheckoutTerminalsStore } from "./ide/checkoutTerminals.ts";

export interface ExplorerMockRoute {
  (method: string, seg: string[], query: URLSearchParams, data?: Record<string, unknown>): MockResponse | null;
  reset(): void;
}

export function createExplorerMock(getProjects: () => Project[], getThreads: () => Thread[]): ExplorerMockRoute {
  const files = createCheckoutFilesStore();
  const terminals = createCheckoutTerminalsStore();

  const worktreesOf = (project: Project): ExplorerWorktrees => {
    const live = (predicate: (thread: Thread) => boolean) =>
      getThreads()
        .filter((thread) => thread.project_id === project.id && predicate(thread))
        .map((thread) => ({ id: thread.id, title: thread.title, running: thread.active_run !== null }));
    const base = {
      detached: false,
      head: "a1b2c3d",
      read_only: false,
      read_only_reason: null,
      dirty: null,
      is_subfolder: false,
    } as const;
    if (!project.is_git) {
      return {
        project_id: project.id,
        git: false,
        worktrees: [
          {
            ...base,
            id: `${project.id}-folder`,
            path: project.path,
            name: project.name,
            branch: null,
            is_main: true,
            threads: live(() => true),
          },
        ],
      };
    }
    // `t-tools-live` is a background demo thread; keep it off `p-app-main` so the primary
    // mock checkout stays editable while `p-app-approval` exercises the running-thread lock.
    const main: ExplorerWorktree = {
      ...base,
      id: `${project.id}-main`,
      path: project.path,
      name: project.name,
      branch: "main",
      is_main: true,
      threads: live((thread) => thread.worktree === null && !(project.id === "p-app" && thread.id === "t-tools-live")),
    };
    if (project.id !== "p-app") return { project_id: project.id, git: true, worktrees: [main] };
    const wt = "/Users/dev/code/orbyn-engineering-app-wt";
    return {
      project_id: project.id,
      git: true,
      worktrees: [
        { ...main, dirty: { changed: 4, untracked: 0, conflicted: 0 } },
        {
          ...base,
          id: "p-app-approval",
          path: `${wt}/approval-timeout`,
          name: "approval-timeout",
          branch: "approval-timeout",
          is_main: false,
          threads: live((thread) => thread.worktree?.branch === "approval-timeout"),
        },
        {
          ...base,
          id: "p-app-locked",
          path: `${wt}/locked`,
          name: "locked",
          branch: "feat/locked",
          is_main: false,
          read_only: true,
          read_only_reason: "locked",
          threads: [],
        },
        {
          ...base,
          id: "p-app-gone",
          path: `${wt}/gone`,
          name: "gone",
          branch: "feat/gone",
          is_main: false,
          read_only: true,
          read_only_reason: "missing",
          threads: [],
        },
      ],
    };
  };

  function explorerRoute(
    method: string,
    seg: string[],
    query: URLSearchParams,
    data: Record<string, unknown> = {},
  ): MockResponse | null {
    if (seg[0] !== "api" || seg[1] !== "projects" || seg[3] !== "worktrees") return null;

    const project = getProjects().find((one) => one.id === seg[2]);
    if (!project) return err(404, "not_found", "Project not found.");

    const all = worktreesOf(project);
    for (const row of all.worktrees) {
      if (row.read_only_reason !== "missing") row.checkout_revision = `mock-${row.id}`;
    }

    if (seg.length === 4) {
      return method === "GET" ? { status: 200, body: all } : null;
    }

    const worktree = all.worktrees.find((one) => one.id === seg[4]);
    if (!worktree) return err(404, "not_found", "That worktree isn't in this project.");
    if (worktree.read_only_reason === "missing") return err(404, "not_found", "That worktree's folder is gone.");

    const rev = query.get("checkout_revision");
    const repoId = query.get("repo_id") || null;
    const ensureCodeCheckout = (): MockResponse | null => {
      if (!project.trusted) return err(403, "folder_untrusted", "Trust this folder before using Code.");
      if (rev !== worktree.checkout_revision) return err(404, "not_found", "Checkout not found.");
      return null;
    };
    const locked = worktree.read_only || worktree.threads.some((thread) => thread.running);
    const ctx: CheckoutContext = {
      projectId: project.id,
      repoId,
      git: all.git,
      trusted: project.trusted,
      worktree,
      locked,
    };

    if (seg.length === 6 && seg[5] === "diff" && method === "GET") {
      const blocked = ensureCodeCheckout();
      if (blocked) return blocked;
      if (!all.git) return err(400, "invalid_input", "Open a Git checkout to use source control.");
      return files.diff(ctx, query.get("scope"));
    }

    if (seg.length === 6 && seg[5] === "stage" && method === "POST") {
      const blocked = ensureCodeCheckout();
      if (blocked) return blocked;
      if (!all.git) return err(400, "invalid_input", "Open a Git checkout to use source control.");
      return files.stage(ctx, data);
    }

    if (seg.length === 7 && seg[5] === "files" && seg[6] === "content") {
      const blocked = ensureCodeCheckout();
      if (blocked) return blocked;
      if (method === "GET") {
        const rawFull = query.get("full");
        const full = rawFull === "true" || rawFull === "1";
        return files.readContent(ctx, query.get("path") ?? "", full);
      }
      if (method === "PUT") {
        return files.saveContent(ctx, data);
      }
      return null;
    }

    if (seg.length === 7 && seg[5] === "files" && seg[6] === "search" && method === "GET") {
      const blocked = ensureCodeCheckout();
      if (blocked) return blocked;
      const rawContent = query.get("content");
      const contentSearch = rawContent === "true" || rawContent === "1";
      return files.search(ctx, query.get("q") ?? "", contentSearch);
    }

    if (seg.length === 6 && seg[5] === "file-actions" && method === "POST") {
      if (rev !== null) {
        const blocked = ensureCodeCheckout();
        if (blocked) return blocked;
      } else {
        if (repoId !== null) return err(400, "invalid_input", "Reopen the checkout before changing files.");
        if (!project.trusted) return err(403, "folder_untrusted", "Trust this folder before making changes.");
      }
      return files.fileAction(ctx, data);
    }

    if (seg.length === 6 && seg[5] === "tree" && method === "GET") {
      if (rev !== null) {
        const blocked = ensureCodeCheckout();
        if (blocked) return blocked;
      }
      return files.tree(ctx, query.get("path") ?? "", query.get("filter"));
    }

    if (seg.length === 6 && seg[5] === "file" && method === "GET") {
      return files.readLegacyFile(ctx, query.get("path") ?? "");
    }

    if (seg[5] === "terminals") {
      const blocked = ensureCodeCheckout();
      if (blocked) return blocked;
      if (seg.length === 6) {
        if (method === "GET") return terminals.list(ctx, repoId);
        if (method === "POST") return terminals.open(ctx, data, repoId);
        return null;
      }
      const terminalId = seg[6];
      if (!terminalId) return null;
      if (seg.length === 7) {
        if (method === "PATCH") return terminals.rename(ctx, terminalId, data, repoId);
        if (method === "DELETE") return terminals.close(ctx, terminalId, repoId);
        return null;
      }
      if (seg.length === 8 && seg[7] === "scrollback" && method === "GET") {
        return terminals.scrollback(ctx, terminalId, repoId);
      }
      return null;
    }

    return null;
  }

  return Object.assign(explorerRoute, {
    reset() {
      files.reset();
      terminals.reset();
    },
  });
}
