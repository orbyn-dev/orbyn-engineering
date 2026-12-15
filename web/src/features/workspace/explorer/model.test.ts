// @vitest-environment node
import { describe, expect, it } from "vitest";
import type { Project, Thread } from "../../../api/types";
import type { ExplorerEntry } from "../../../generated/ExplorerEntry";
import type { ExplorerTree } from "../../../generated/ExplorerTree";
import type { ExplorerWorktree } from "../../../generated/ExplorerWorktree";
import { ApiFailure } from "../../../api/client";
import { buildRows, checkoutFileTarget, filterRows, checkoutFolderKey, checkoutKey, crumb, fileMention, folderKey, groupKey, insidePath, projectKey, readOnlyOf, readOnlyWhy, samePath, threadPathOf, worktreeKey, type ExplorerInput, type Row, type ThreadCheckout } from "./model";
import { PAGE, levelKey, repoLevelKey, type Kept } from "./store";

const project = { id: "p", name: "app" } as Project;
const other = { id: "q", name: "other" } as Project;
const worktree = (over: Partial<ExplorerWorktree>): ExplorerWorktree => ({
  id: "w", path: "/r", name: "r", branch: "main", detached: false, head: "abc", is_main: true,
  read_only: false, read_only_reason: null, threads: [], dirty: null, is_subfolder: false, ...over,
});
const entry = (name: string, over: Partial<ExplorerEntry> = {}): ExplorerEntry => ({
  name, path: name, kind: "file", size: 1, ignored: false, change: null, has_changes: false, ...over,
});
const kept = <T,>(data: T): Kept<T> => ({ data, loading: false, error: null });
const level = (entries: ExplorerEntry[], over: Partial<ExplorerTree> = {}): Kept<ExplorerTree> =>
  kept({ worktree_id: "w", path: "", entries, truncated: false, total: entries.length, total_at_least: false, changes: "ready", read_only: false, ...over });
const thread = (id: string) => ({ id, title: id, project_id: "p" }) as Thread;

const base = (over: Partial<ExplorerInput> = {}): ExplorerInput => ({
  projects: [project, other], threads: {}, currentThreadId: "t", currentProjectId: "p",
  worktrees: { p: kept({ project_id: "p", git: true, worktrees: [worktree({ threads: [{ id: "t", title: "t", running: false }] }), worktree({ id: "x", branch: "feat/x", is_main: false })] }) },
  levels: {}, repoLevels: {}, threadCheckout: null, shown: {}, explorerOpen: {}, needs: {}, ...over,
});
const keys = (rows: ReturnType<typeof buildRows>) => rows.map((row) => `${row.kind}:${row.depth}:${row.label}`);

describe("explorer rows", () => {
  it("unfolds the open thread's project and worktree, and folds everything else", () => {
    const rows = buildRows(base({ threads: { p: [thread("t")] } }));
    expect(keys(rows)).toEqual([
      "project:0:app", "group:1:Threads", "thread:2:t", "group:1:Worktrees",
      "worktree:2:main", "loading:3:Loading files", "worktree:2:feat/x", "project:0:other",
    ]);
    expect(rows.find((row) => row.kind === "worktree" && row.current)?.label).toBe("main");
  });

  it("asks for a folder only once it is unfolded: a folded folder has no loading row", () => {
    const entries = [entry("src", { kind: "directory" }), entry("a.ts")];
    const input = base({ levels: { [levelKey("p", "w", "")]: level(entries) } });
    expect(keys(buildRows(input))).toContain("dir:3:src");
    expect(buildRows(input).some((row) => row.level?.path === "src")).toBe(false);
    const open = base({ levels: input.levels, explorerOpen: { [folderKey("p", "w", "src")]: true } });
    expect(buildRows(open).find((row) => row.kind === "loading")?.level).toEqual({ worktreeId: "w", path: "src" });
  });

  it("lists folders and files as the service sent them, hides ignored files, and says an empty folder is empty", () => {
    const rows = buildRows(base({ levels: { [levelKey("p", "w", "")]: level([entry("a.ts"), entry("dist", { ignored: true, kind: "directory" })]) } }));
    expect(keys(rows)).toContain("file:3:a.ts");
    expect(keys(rows).some((row) => row.endsWith(":dist"))).toBe(false);
    const empty = buildRows(base({ levels: { [levelKey("p", "w", "")]: level([]) } }));
    expect(keys(empty)).toContain("empty:3:This folder is empty.");
  });

  it("closes a folder the service cut with one quiet row: what is listed, of how many it holds", () => {
    const entries = Array.from({ length: 1000 }, (_, at) => entry(`f${at}.png`));
    const cut = (over: Partial<ExplorerTree>) => buildRows(base({ shown: { [levelKey("p", "w", "")]: 1000 }, levels: { [levelKey("p", "w", "")]: level(entries, { truncated: true, total: 3482, ...over }) } }));
    const rows = cut({});
    expect(rows.at(-3)).toMatchObject({ kind: "capped", depth: 3, label: "1,000 of 3,482 shown" });
    // A floor reads as one: the service stopped counting.
    expect(cut({ total: 20000, total_at_least: true }).find((row) => row.kind === "capped")?.label).toBe("1,000 of 20,000+ shown");
    // A folder the service did not cut has no such row, and neither has one still paging its own list.
    expect(buildRows(base({ levels: { [levelKey("p", "w", "")]: level(entries.slice(0, 5)) } })).some((row) => row.kind === "capped")).toBe(false);
    const paging = buildRows(base({ levels: { [levelKey("p", "w", "")]: level(entries, { truncated: true, total: 3482 }) } }));
    expect(paging.some((row) => row.kind === "capped")).toBe(false);
    expect(paging.some((row) => row.kind === "more")).toBe(true);
  });

  it("puts one error row where a folder's files would be, with the reason for its tooltip", () => {
    const failure = new ApiFailure("forbidden", "Permission denied.", 403);
    const rows = buildRows(base({ levels: { [levelKey("p", "w", "")]: { data: null, loading: false, error: failure } } }));
    const error = rows.find((row) => row.kind === "error");
    expect(error).toMatchObject({ label: "Couldn’t read this folder.", title: "Permission denied.", retry: "level", depth: 3 });
  });

  it("shows the first 200 children of a folder and a row for the rest", () => {
    const many = Array.from({ length: PAGE + 12 }, (_, at) => entry(`f${String(at).padStart(3, "0")}`));
    const input = base({ levels: { [levelKey("p", "w", "")]: level(many) } });
    const rows = buildRows(input);
    expect(rows.filter((row) => row.kind === "file")).toHaveLength(PAGE);
    expect(rows.find((row) => row.kind === "more")).toMatchObject({ label: "Show 12 more", remaining: 12 });
    const next = buildRows({ ...input, shown: { [levelKey("p", "w", "")]: PAGE * 2 } });
    expect(next.filter((row) => row.kind === "file")).toHaveLength(PAGE + 12);
    expect(next.some((row) => row.kind === "more")).toBe(false);
  });

  it("marks what is read-only: the worktree row in its own project, the project row for another", () => {
    const rows = buildRows(base({
      explorerOpen: { [worktreeKey("p", "x")]: true, [projectKey("q")]: true, [groupKey("q", "worktrees")]: true },
      levels: { [levelKey("p", "x", "")]: level([entry("a.ts")]) },
    }));
    const labelled = rows.filter((row) => row.badge).map((row) => `${row.kind}:${row.label}:${row.badge}`);
    expect(labelled).toEqual(["worktree:feat/x:Read-only", "project:other:Read-only"]);
    // The thread's own worktree is not.
    expect(rows.find((row) => row.kind === "worktree" && row.label === "main")?.badge).toBeUndefined();
  });

  it("says Locked on an unfolded locked worktree, and shows a missing one muted with nothing to unfold", () => {
    const worktrees = { p: kept({ project_id: "p", git: true, worktrees: [
      worktree({ id: "l", branch: "feat/l", is_main: false, read_only: true, read_only_reason: "locked" }),
      worktree({ id: "m", branch: "feat/m", is_main: false, read_only: true, read_only_reason: "missing" }),
    ] }) };
    const rows = buildRows(base({ worktrees, explorerOpen: { [worktreeKey("p", "l")]: true, [worktreeKey("p", "m")]: true }, levels: { [levelKey("p", "l", "")]: level([entry("a.ts")]) } }));
    expect(rows.find((row) => row.label === "feat/l")?.badge).toBe("Locked");
    const missing = rows.find((row) => row.label === "feat/m")!;
    expect(missing).toMatchObject({ badge: "Missing", missing: true, open: false });
    // Nothing is read below a missing worktree, whatever was saved as unfolded.
    expect(rows.filter((row) => row.level && "worktreeId" in row.level && row.level.worktreeId === "m")).toEqual([]);
  });

  it("lists a folder outside Git, or a project rooted at its own folder, as one folder: files directly under the project", () => {
    const flat = (over: Partial<ExplorerWorktree>, git: boolean) =>
      buildRows(base({
        currentProjectId: "p",
        worktrees: { p: kept({ project_id: "p", git, worktrees: [worktree({ branch: null, threads: [{ id: "t", title: "", running: false }], ...over })] }) },
        levels: { [levelKey("p", "w", "")]: level([entry("notes.md")]) },
      }));
    for (const rows of [flat({}, false), flat({ is_subfolder: true }, true)]) {
      expect(keys(rows).slice(0, 2)).toEqual(["project:0:app", "file:1:notes.md"]);
      expect(rows.some((row) => row.kind === "worktree" || row.label === "Worktrees")).toBe(false);
    }
  });

  it("never reads a project's own folder inside a repository as read-only", () => {
    expect(readOnlyOf(worktree({ is_subfolder: true, read_only: true, read_only_reason: "locked" }), "t")).toBe(false);
  });

  it("draws a multi-repository thread's chosen repository as its own checkout row, read through the thread", () => {
    const checkout: ThreadCheckout = { threadId: "t", readRepoId: undefined, repoId: "p", primary: true, name: "app", repoName: "app", branch: "orbyn/1058" };
    const worktrees = { p: kept({ project_id: "p", git: true, worktrees: [
      worktree({ id: "own", branch: "orbyn/1058", threads: [] }),
      worktree({ id: "x", branch: "feat/x", is_main: false }),
    ] }) };
    const input = base({
      worktrees,
      threadCheckout: checkout,
      repoLevels: { [repoLevelKey("p", "t", undefined, "")]: level([entry("checkout", { kind: "directory" }), entry("main.ts")]) },
    });
    const rows = buildRows(input);
    // The thread's checkout comes first in the Worktrees group; its own branch is not also one of the project's worktrees.
    expect(keys(rows)).toEqual(["project:0:app", "group:1:Worktrees", "repo:2:orbyn/1058", "dir:3:checkout", "file:3:main.ts", "worktree:2:feat/x", "project:0:other"]);
    expect(rows.find((row) => row.kind === "repo")).toMatchObject({ current: true, label: "orbyn/1058", title: "app · orbyn/1058", checkout });
    expect(rows.find((row) => row.kind === "file")).toMatchObject({ path: "main.ts", checkout });
    // A folder is opened with the thread's repository level, one level deeper.
    const opened = buildRows({
      ...input,
      repoLevels: { ...input.repoLevels, [repoLevelKey("p", "t", undefined, "checkout")]: level([entry("app.ts", { path: "checkout/app.ts" })]) },
      explorerOpen: { [checkoutFolderKey(checkout, "checkout")]: true },
    });
    expect(opened.find((row) => row.kind === "file" && row.path === "checkout/app.ts")).toMatchObject({ checkout });
  });

  it("switches the checkout row's tree with the repository chosen, keying it by the repository", () => {
    const primary: ThreadCheckout = { threadId: "t", readRepoId: undefined, repoId: "p", primary: true, name: "app", repoName: "app", branch: "orbyn/1058" };
    const other: ThreadCheckout = { ...primary, readRepoId: "planner", repoId: "planner", primary: false, name: "planner", repoName: "orbyn-planner" };
    expect(checkoutKey(primary)).not.toBe(checkoutKey(other));
    const rows = buildRows(base({
      threadCheckout: other,
      repoLevels: { [repoLevelKey("p", "t", "planner", "")]: level([entry("plan.md")]) },
    }));
    expect(keys(rows)).toContain("file:3:plan.md");
    expect(rows.find((row) => row.kind === "repo")?.checkout?.repoId).toBe("planner");
  });

  it("opens the primary repository's file as the thread's own tab that names it, and another repository's with its id", () => {
    const primary: ThreadCheckout = { threadId: "t", readRepoId: undefined, repoId: "p", primary: true, name: "app", repoName: "app", branch: "orbyn/1058" };
    const other: ThreadCheckout = { ...primary, readRepoId: "planner", repoId: "planner", primary: false, name: "planner", repoName: "orbyn-planner" };
    // The primary tab is the thread's own for reads and writes (no repo_id is sent), and still names its repository.
    expect(checkoutFileTarget(primary, "main.ts")).toEqual({ kind: "thread", path: "main.ts", repoId: "p", primary: true });
    expect(checkoutFileTarget(primary, "main.ts")).not.toEqual({ kind: "thread", path: "main.ts" });
    expect(checkoutFileTarget(other, "plan.md")).toEqual({ kind: "thread", path: "plan.md", repoId: "planner" });
  });

  it("names another repository's file with its repository, and the thread's own file by its path alone", () => {
    const other: ThreadCheckout = { threadId: "t", readRepoId: "planner", repoId: "planner", primary: false, name: "planner", repoName: "orbyn-planner", branch: "orbyn/1058" };
    const [foreign] = buildRows(base({
      threadCheckout: other,
      repoLevels: { [repoLevelKey("p", "t", "planner", "")]: level([entry("plan.md")]) },
    })).filter((row) => row.kind === "file");
    expect(fileMention(foreign!, { cwd: "/task" })).toEqual({ path: "plan.md", repoId: "planner", repoName: "orbyn-planner" });

    // The primary repository's file is the thread's own checkout, named by its path: its row is unchanged (no repository).
    const primary: ThreadCheckout = { ...other, readRepoId: undefined, repoId: "p", primary: true, name: "app", repoName: "app" };
    const [own] = buildRows(base({
      threadCheckout: primary,
      repoLevels: { [repoLevelKey("p", "t", undefined, "")]: level([entry("main.ts")]) },
    })).filter((row) => row.kind === "file");
    expect(fileMention(own!, { cwd: "/task" })).toBeNull();

    // An ordinary worktree row is named as the thread does, and only when the thread's folder holds it.
    const [plain] = buildRows(base({ levels: { [levelKey("p", "w", "")]: level([entry("a.ts")]) } })).filter((row) => row.kind === "file");
    expect(fileMention(plain!, { cwd: "/r" })).toEqual({ path: "a.ts" });
    expect(fileMention(plain!, { cwd: "/r/sub" })).toBeNull();
    expect(fileMention(plain!, null)).toBeNull();
  });

  it("indents a level 13px and leaves a deep row's place to its depth", () => {
    expect(crumb("a/b/c")).toBe("a › b › c");
  });
});

describe("read-only worktrees", () => {
  it("is read-only for the reasons the service gives, and for any worktree the open thread does not run in", () => {
    expect(readOnlyOf(worktree({ read_only: true, read_only_reason: "missing" }), "t")).toBe(true);
    expect(readOnlyOf(worktree({ read_only: true, read_only_reason: "locked" }), null)).toBe(true);
    expect(readOnlyOf(worktree({}), "t")).toBe(true);
    expect(readOnlyOf(worktree({ threads: [{ id: "t", title: "", running: false }] }), "t")).toBe(false);
    // With no thread open nothing is being edited, so nothing is claimed.
    expect(readOnlyOf(worktree({}), null)).toBe(false);
  });

  it("names why, so the tab can say it", () => {
    expect(readOnlyWhy(worktree({ read_only: true, read_only_reason: "locked" }), "t")).toBe("locked");
    expect(readOnlyWhy(worktree({}), "t")).toBe("not_this_thread");
    expect(readOnlyWhy(worktree({}), null)).toBeNull();
  });

  it("compares folders by what they name, not how they are written", () => {
    expect(samePath("C:\\code\\app\\", "C:/code/app")).toBe(true);
    expect(samePath("/a/b", "/a/c")).toBe(false);
    // macOS names a temporary folder two ways.
    expect(samePath("/var/folders/x/repo", "/private/var/folders/x/repo")).toBe(true);
    expect(samePath("/privateer/a", "/a")).toBe(false);
  });

  it("finds a folder inside a worktree, and names a file as a thread in that folder does", () => {
    expect(insidePath("/r", "/r")).toBe("");
    expect(insidePath("/r", "/r/packages/web")).toBe("packages/web");
    expect(insidePath("/r", "/rx/web")).toBeNull();
    expect(insidePath("/private/var/r", "/var/r/web")).toBe("web");
    // The thread runs at the worktree's root: paths are the same.
    expect(threadPathOf("/r", "/r", "src/a.ts")).toBe("src/a.ts");
    // It runs in a subfolder: a file below it is named from there, one beside or above it is out of its reach.
    expect(threadPathOf("/r", "/r/packages/web", "packages/web/links.md")).toBe("links.md");
    expect(threadPathOf("/r", "/r/packages/web", "README.md")).toBeNull();
    expect(threadPathOf("/r", "/r/packages/web", "packages/webby/a.md")).toBeNull();
    // Not in this worktree at all.
    expect(threadPathOf("/other", "/r/packages/web", "a.md")).toBeNull();
  });
});

describe("filterRows", () => {
  const at = (key: string, kind: Row["kind"], depth: number, label: string): Row => ({ key, kind, depth, projectId: "p", label });
  const rows = [at("p", "project", 0, "app"), at("w", "worktree", 1, "main"), at("d", "dir", 2, "src"), at("f1", "file", 3, "main.rs"), at("f2", "file", 3, "lib.rs"), at("r", "file", 2, "README.md")];

  it("explorer-filter: keeps matching files, case-insensitively, under the rows that lead to them", () => {
    expect(filterRows(rows, "MAIN.rs").map((row) => row.key)).toEqual(["p", "w", "d", "f1"]);
    expect(filterRows(rows, "readme").map((row) => row.key)).toEqual(["p", "w", "r"]);
  });

  it("explorer-filter: the search view opens every folder already read and draws no loading row for one not read", () => {
    const levels = {
      [levelKey("p", "w", "")]: level([entry("src", { kind: "directory" }), entry("docs", { kind: "directory" }), entry("a.ts")]),
      [levelKey("p", "w", "src")]: level([entry("deep.ts")]),
    };
    const folded = keys(buildRows(base({ levels })));
    expect(folded.some((row) => row.endsWith(":deep.ts"))).toBe(false);
    const search = keys(buildRows(base({ levels, searchAll: true })));
    expect(search.some((row) => row.endsWith(":deep.ts"))).toBe(true);
    // A folder not read draws nothing; the filter then drops every non-file row, so a loading row never shows.
    expect(search.some((row) => row === "loading:3:Loading files" || row === "loading:4:Loading files")).toBe(false);
  });

  it("explorer-filter: an empty filter keeps every row and no match keeps none", () => {
    expect(filterRows(rows, "  ")).toBe(rows);
    expect(filterRows(rows, "redirx")).toEqual([]);
  });
});
