/**
 * The mock's left explorer: the same three reads as the service (`/api/projects/{id}/worktrees`, `.../tree`,
 * `.../file`), with a few worktrees and one folder large enough to page. Every worktree has its own copy of
 * the files, so a read in another worktree shows that worktree's version.
 */
import type { FileDiff } from "../src/generated/FileDiff.ts";
import type { ExplorerChange } from "../src/generated/ExplorerChange.ts";
import type { ExplorerEntry } from "../src/generated/ExplorerEntry.ts";
import type { ExplorerTree } from "../src/generated/ExplorerTree.ts";
import type { ExplorerWorktree } from "../src/generated/ExplorerWorktree.ts";
import type { ExplorerWorktrees } from "../src/generated/ExplorerWorktrees.ts";
import type { Project, Thread } from "../src/api/types.ts";
import type { MockResponse } from "./api.ts";

const err = (status: number, code: string, message: string): MockResponse => ({ status, body: { code, message } });

const CAPPED_DIR = "src/renders";
const CAPPED_SHOWN = 1000;
const CAPPED_TOTAL = 3482;

/** Files of the app project: a path and the change Git reports for it. A path ending in `/` is a folder with nothing in it. */
const APP_FILES: [string, ExplorerChange | null][] = [
  ["README.md", "modified"],
  ["Cargo.toml", null],
  ["docs/guide.md", null],
  ["empty/", null],
  ["src/main.rs", "modified"],
  ["src/lib.rs", null],
  ["src/auth/redirect.ts", "modified"],
  ["src/auth/redirect.test.ts", "modified"],
  ["src/auth/session.ts", null],
  ["src/auth/token.ts", "conflicted"],
  ["src/auth/login.ts", "renamed"],
  ["src/auth/legacy.ts", "deleted"],
  ["scratch.md", "untracked"],
  ...Array.from({ length: 260 }, (_, at): [string, ExplorerChange | null] => [`src/generated/file-${String(at).padStart(3, "0")}.ts`, null]),
  // A folder the service cuts at 1,000 of 3,482 entries.
  ...Array.from({ length: CAPPED_SHOWN }, (_, at): [string, ExplorerChange | null] => [`${CAPPED_DIR}/frame-${String(at + 1).padStart(4, "0")}.png`, null]),
];
const SITE_FILES: [string, ExplorerChange | null][] = [["index.html", null], ["styles/site.css", "added"]];

const sorted = (entries: ExplorerEntry[]) =>
  entries.sort((a, b) => (a.kind === b.kind ? a.name.localeCompare(b.name) : a.kind === "directory" ? -1 : 1));

function level(files: [string, ExplorerChange | null][], path: string): ExplorerEntry[] {
  const base = path ? `${path}/` : "";
  const seen = new Map<string, ExplorerEntry>();
  for (const [file, change] of files) {
    if (!file.startsWith(base)) continue;
    const [first, ...rest] = file.slice(base.length).split("/");
    if (!first) continue;
    const dir = rest.length > 0;
    const entryPath = `${base}${first}`;
    const held = seen.get(first);
    if (!held) seen.set(first, { name: first, path: entryPath, kind: dir ? "directory" : "file", size: dir ? null : 120, ignored: false, change: dir ? null : change, has_changes: dir && change !== null });
    else if (dir && change !== null) held.has_changes = true;
  }
  return sorted([...seen.values()].filter((entry) => entry.name !== ""));
}

/** What the service says of a folder's size: the whole, or the cut and the true total for the one big folder. */
function count(projectId: string, path: string, listed: number): Pick<ExplorerTree, "truncated" | "total" | "total_at_least"> {
  const capped = projectId === "p-app" && path === CAPPED_DIR;
  return { truncated: capped, total: capped ? CAPPED_TOTAL : listed, total_at_least: false };
}

export function createExplorerMock(getProjects: () => Project[], getThreads: () => Thread[]) {
  const worktreesOf = (project: Project): ExplorerWorktrees => {
    const live = (predicate: (thread: Thread) => boolean) =>
      getThreads().filter((thread) => thread.project_id === project.id && predicate(thread)).map((thread) => ({ id: thread.id, title: thread.title, running: thread.active_run !== null }));
    const base = { detached: false, head: "a1b2c3d", read_only: false, read_only_reason: null, dirty: null, is_subfolder: false } as const;
    if (!project.is_git) {
      return { project_id: project.id, git: false, worktrees: [{ ...base, id: `${project.id}-folder`, path: project.path, name: project.name, branch: null, is_main: true, threads: live(() => true) }] };
    }
    const main: ExplorerWorktree = { ...base, id: `${project.id}-main`, path: project.path, name: project.name, branch: "main", is_main: true, threads: live((thread) => thread.worktree === null) };
    if (project.id !== "p-app") return { project_id: project.id, git: true, worktrees: [main] };
    const wt = "/Users/dev/code/orbyn-engineering-app-wt";
    return {
      project_id: project.id,
      git: true,
      worktrees: [
        { ...main, dirty: { changed: 4, untracked: 0, conflicted: 0 } },
        { ...base, id: "p-app-approval", path: `${wt}/approval-timeout`, name: "approval-timeout", branch: "approval-timeout", is_main: false, threads: live((thread) => thread.worktree?.branch === "approval-timeout") },
        { ...base, id: "p-app-locked", path: `${wt}/locked`, name: "locked", branch: "feat/locked", is_main: false, read_only: true, read_only_reason: "locked", threads: [] },
        { ...base, id: "p-app-gone", path: `${wt}/gone`, name: "gone", branch: "feat/gone", is_main: false, read_only: true, read_only_reason: "missing", threads: [] },
      ],
    };
  };

  const filesOf = (projectId: string) => (projectId === "p-app" ? APP_FILES : SITE_FILES);

  const stagedByCheckout = new Map<string, Set<string>>();
  return function explorerRoute(method: string, seg: string[], query: URLSearchParams, data: Record<string, unknown> = {}): MockResponse | null {
    if (seg[1] !== "projects" || seg[3] !== "worktrees") return null;
    if (method !== "GET" && !(method === "POST" && seg[5] === "stage")) return null;
    const project = getProjects().find((one) => one.id === seg[2]);
    if (!project) return err(404, "not_found", "Project not found.");
    const all = worktreesOf(project);
    for (const row of all.worktrees) {
      if (row.read_only_reason !== "missing") row.checkout_revision = "mock-" + row.id;
    }
    if (!seg[4]) return { status: 200, body: all };
    const worktree = all.worktrees.find((one) => one.id === seg[4]);
    if (!worktree) return err(404, "not_found", "That worktree isn't in this project.");
    if (worktree.read_only_reason === "missing") return err(404, "not_found", "That worktree's folder is gone.");
    if (seg[5] === "diff" || seg[5] === "stage") {
      if (!all.git || query.get("checkout_revision") !== worktree.checkout_revision) return err(409, "checkout_changed", "Reopen this checkout.");
      const files = filesOf(project.id).filter(([, change]) => change !== null);
      const staged = stagedByCheckout.get(worktree.id) ?? new Set(project.id === "p-app" ? ["src/main.rs"] : []);
      if (method === "POST") {
        if (worktree.read_only || worktree.threads.some(thread => thread.running)) return err(409, "locked", "Checkout is locked.");
        if (typeof data.path !== "string" || typeof data.staged !== "boolean" || !files.some(([name]) => name === data.path)) {
          return err(400, "invalid", "Choose a changed file.");
        }
        if (data.staged) staged.add(data.path);
        else staged.delete(data.path);
        stagedByCheckout.set(worktree.id, staged);
        return { status: 200, body: null };
      }
      const scope = query.get("scope");
      if (scope !== "staged" && scope !== "worktree") return err(400, "invalid", "Choose a diff scope.");
      const body: FileDiff[] = [];
      for (const [path, change] of files) {
        if (!change || staged.has(path) !== (scope === "staged")) continue;
        const status = change === "untracked" ? "added" : change;
        const patch = status === "renamed" ? "rename from src/auth/signin.ts\nrename to " + path
          : status === "conflicted" ? "diff --cc " + path + "\n++<<<<<<< HEAD\n++local\n++=======\n++incoming\n++>>>>>>> branch"
          : status === "deleted" ? "@@ -1 +0,0 @@\n-previous"
          : status === "added" ? "@@ -0,0 +1 @@\n+new file" : "@@ -1 +1 @@\n-previous\n+updated";
        body.push({ path, status, patch, additions: status === "deleted" || status === "renamed" ? 0 : 1,
          deletions: status === "modified" || status === "deleted" ? 1 : 0 });
      }
      return { status: 200, body };
    }
    const path = query.get("path") ?? "";
    if (seg[5] === "files" && seg[6] === "content") {
      const file = filesOf(project.id).find(([name]) => name === path);
      if (!file || file[1] === "deleted") return err(404, "not_found", "File not found.");
      const content = `// ${path}\n// ${worktree.branch ?? worktree.name}\nexport const answer = 42\n`;
      return { status: 200, body: { path, content, size: content.length, revision: "mock", binary: false, truncated: false, read_only: worktree.read_only } };
    }
    if (seg[5] === "tree") {
      const filter = query.get("filter")?.toLowerCase();
      const entries = level(filesOf(project.id), path).filter(entry => !filter || entry.name.toLowerCase().includes(filter));
      const body: ExplorerTree = { worktree_id: worktree.id, path, entries, ...count(project.id, filter ? "" : path, entries.length), changes: "ready", read_only: worktree.read_only };
      return { status: 200, body };
    }
    if (seg[5] === "file") {
      const found = filesOf(project.id).find(([file]) => file === path);
      if (!found) return err(404, "not_found", "File not found.");
      const content = `// ${path}\n// ${worktree.branch ?? worktree.name}\nexport const answer = 42\n`;
      return { status: 200, body: { worktree_id: worktree.id, path, kind: "text", content, size: content.length, revision: "mock", change: found[1], read_only: worktree.read_only } };
    }
    return null;
  };
}
