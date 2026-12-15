// @vitest-environment node
import { expect, it } from "vitest";
import type { Thread } from "../../../api/types";
import type { ExplorerWorktree } from "../../../generated/ExplorerWorktree";
import { moveSourceOf, moveTargetOf, planMove, renameMoveOf, type MoveSource, type MoveTarget } from "./fileDragModel";
import type { FolderPlace } from "./fileOpsModel";
import type { Row, ThreadCheckout } from "./model";

const thread = { id: "t1", project_id: "p", cwd: "/task" } as Thread;
const worktree = { id: "w", path: "/repo" } as ExplorerWorktree;
const folder = (over: Partial<FolderPlace> = {}): FolderPlace => ({
  kind: "worktree",
  projectId: "p",
  worktree,
  levelPath: "docs",
  parentKey: "d:p:w:docs",
  opFolder: "docs",
  displayPath: "/repo/docs",
  depth: 3,
  ...over,
});
const source = (over: Partial<MoveSource> = {}): MoveSource => ({
  rowKey: "f:p:w:docs/old.ts",
  name: "old.ts",
  isFolder: false,
  path: "docs/old.ts",
  folder: folder(),
  opPath: "docs/old.ts",
  ...over,
});
const target = (over: Partial<MoveTarget> = {}): MoveTarget => ({ rowKey: "d:p:w:src", folder: folder({ levelPath: "src", opFolder: "src", displayPath: "/repo/src" }), ...over });

const primaryCheckout: ThreadCheckout = {
  threadId: "t1",
  readRepoId: undefined,
  repoId: "p",
  primary: true,
  name: "app",
  repoName: "orbyn-app",
  branch: "main",
  trusted: true,
};
const secondaryCheckout: ThreadCheckout = {
  threadId: "t1",
  readRepoId: "planner",
  repoId: "planner",
  primary: false,
  name: "planner",
  repoName: "orbyn-planner",
  branch: "main",
  trusted: true,
};

it("plans one move to the target folder and its whole new path", () => {
  expect(planMove(source(), target())).toEqual({ destination: "src/old.ts", nextPath: "src/old.ts" });
});

it("sends nothing for the folder that already holds the item, or a folder over itself", () => {
  expect(planMove(source(), target({ folder: folder() }))).toBeNull();
  const dir = source({ rowKey: "d:p:w:docs", name: "docs", isFolder: true, path: "docs", opPath: "docs", folder: folder({ levelPath: "", opFolder: "", displayPath: "/repo", depth: 2 }) });
  expect(planMove(dir, target({ folder: folder({ levelPath: "docs" }) }))).toBeNull();
});

it("lets the service refuse a folder sent into its own subfolder", () => {
  const dir = source({ rowKey: "d:p:w:src", name: "src", isFolder: true, path: "src", opPath: "src", folder: folder({ levelPath: "", opFolder: "", displayPath: "/repo", depth: 2 }) });
  expect(planMove(dir, target({ folder: folder({ levelPath: "src/auth", opFolder: "src/auth" }) }))).toEqual({ destination: "src/auth/src", nextPath: "src/auth/src" });
});

it("refuses cross-repository and cross-worktree drops", () => {
  const inPrimary = source({
    rowKey: "f-primary",
    name: "a.ts",
    path: "docs/a.ts",
    opPath: "docs/a.ts",
    folder: folder({ kind: "checkout", worktree: undefined, checkout: primaryCheckout, levelPath: "docs", opFolder: "docs" }),
  });
  const ontoSecondary = target({
    rowKey: "d-secondary",
    folder: folder({ kind: "checkout", worktree: undefined, checkout: secondaryCheckout, levelPath: "plans", opFolder: "plans" }),
  });
  const ontoSecondaryRoot = target({
    rowKey: "r-secondary",
    folder: folder({ kind: "checkout", worktree: undefined, checkout: secondaryCheckout, levelPath: "", opFolder: "" }),
  });
  const ontoWorktree = target({ rowKey: "d-wt", folder: folder({ kind: "worktree", worktree: { id: "w2", path: "/other" } as ExplorerWorktree }) });
  expect(planMove(inPrimary, ontoSecondary)).toBeNull();
  expect(planMove(inPrimary, ontoSecondaryRoot)).toBeNull();
  expect(planMove(inPrimary, ontoWorktree)).toBeNull();
  expect(planMove(source(), ontoSecondary)).toBeNull();
  expect(planMove(source(), ontoWorktree)).toBeNull();

  // Same secondary repository succeeds with repo-relative paths.
  const inSecondary = source({
    rowKey: "f-secondary",
    name: "plan.md",
    path: "plan.md",
    opPath: "plan.md",
    folder: folder({ kind: "checkout", worktree: undefined, checkout: secondaryCheckout, levelPath: "", opFolder: "" }),
  });
  expect(planMove(inSecondary, ontoSecondary)).toEqual({ destination: "plans/plan.md", nextPath: "plans/plan.md" });
});

it("allows move sources and targets on both primary and secondary trusted checkouts, and refuses untrusted or missing readRepoId", () => {
  const fileRow = (checkout: ThreadCheckout, path: string): Row => ({ key: `f:${checkout.repoId}:${path}`, kind: "file", depth: 3, projectId: "p", label: path, path, checkout });
  const dirRow = (checkout: ThreadCheckout, path: string): Row => ({ key: `d:${checkout.repoId}:${path}`, kind: "dir", depth: 3, projectId: "p", label: path, path, checkout });
  const repoRow = (checkout: ThreadCheckout): Row => ({ key: `r:${checkout.repoId}`, kind: "repo", depth: 2, projectId: "p", label: checkout.branch, current: true, checkout });

  const primarySrc = moveSourceOf(fileRow(primaryCheckout, "src/a.ts"), thread);
  expect(primarySrc).toMatchObject({ opPath: "src/a.ts", path: "src/a.ts" });
  expect(primarySrc?.folder.opFolder).toBe("src");
  expect(moveTargetOf(repoRow(primaryCheckout), thread, [repoRow(primaryCheckout)])?.folder.opFolder).toBe("");

  const secondarySrc = moveSourceOf(fileRow(secondaryCheckout, "plans/plan.md"), thread);
  expect(secondarySrc).toMatchObject({ opPath: "plans/plan.md", path: "plans/plan.md" });
  expect(secondarySrc?.folder.checkout?.readRepoId).toBe("planner");
  expect(moveTargetOf(dirRow(secondaryCheckout, "docs"), thread, [])?.folder.opFolder).toBe("docs");
  expect(moveTargetOf(repoRow(secondaryCheckout), thread, [repoRow(secondaryCheckout)])?.folder.opFolder).toBe("");

  const untrusted: ThreadCheckout = { ...secondaryCheckout, trusted: false };
  expect(moveSourceOf(fileRow(untrusted, "plans/plan.md"), thread)).toBeNull();
  expect(moveTargetOf(dirRow(untrusted, "docs"), thread, [])).toBeNull();
  expect(moveTargetOf(repoRow(untrusted), thread, [repoRow(untrusted)])).toBeNull();

  const missingRepoId: ThreadCheckout = { ...secondaryCheckout, readRepoId: undefined };
  expect(moveSourceOf(fileRow(missingRepoId, "plans/plan.md"), thread)).toBeNull();
  expect(moveTargetOf(repoRow(missingRepoId), thread, [repoRow(missingRepoId)])).toBeNull();
});

it("sends a typed path containing a slash as it is, from the checkout root", () => {
  const place = folder({ levelPath: "", opFolder: "", displayPath: "/repo", depth: 2 });
  expect(renameMoveOf("web/redirect.ts", place, "/repo")).toEqual({ destination: "web/redirect.ts", nextPath: "web/redirect.ts", folderPath: "web", relative: true });
  // An empty segment, a leading slash and a parent segment are not read by the web: the service answers.
  expect(renameMoveOf("web//redirect.ts", place, "/repo").destination).toBe("web//redirect.ts");
  expect(renameMoveOf("/web/redirect.ts", place, "/repo").destination).toBe("/web/redirect.ts");
  expect(renameMoveOf("../outside.ts", place, "/repo").destination).toBe("../outside.ts");
});

it("keeps a multi-repository typed rename path relative to that repository's root", () => {
  const place = folder({
    kind: "checkout",
    worktree: undefined,
    checkout: secondaryCheckout,
    levelPath: "plans",
    opFolder: "plans",
    displayPath: "/task/orbyn-planner/plans",
    depth: 3,
  });
  expect(renameMoveOf("orbyn-planner/moved.md", place, "/task")).toEqual({
    destination: "orbyn-planner/moved.md",
    nextPath: "orbyn-planner/moved.md",
    folderPath: "orbyn-planner",
    relative: true,
  });
  expect(renameMoveOf("renamed.md", place, "/task")).toEqual({
    destination: "plans/renamed.md",
    nextPath: "plans/renamed.md",
    folderPath: "plans",
    relative: false,
  });
});

it("keeps a plain name as a same-folder rename", () => {
  expect(renameMoveOf("session.md", folder(), "/repo")).toEqual({
    destination: "docs/session.md",
    nextPath: "docs/session.md",
    folderPath: "docs",
    relative: false,
  });
});
