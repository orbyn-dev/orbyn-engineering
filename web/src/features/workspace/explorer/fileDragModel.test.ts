import { expect, it } from "vitest";
import type { ExplorerWorktree } from "../../../generated/ExplorerWorktree";
import { renameMoveOf, planMove, type MoveSource, type MoveTarget } from "./fileDragModel";
import type { FolderPlace } from "./fileOpsModel";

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

it("sends a typed path containing a slash as it is, from the checkout root", () => {
  const place = folder({ levelPath: "", opFolder: "", displayPath: "/repo", depth: 2 });
  expect(renameMoveOf("web/redirect.ts", place, "/repo")).toEqual({ destination: "web/redirect.ts", nextPath: "web/redirect.ts", folderPath: "web", relative: true });
  // An empty segment, a leading slash and a parent segment are not read by the web: the service answers.
  expect(renameMoveOf("web//redirect.ts", place, "/repo").destination).toBe("web//redirect.ts");
  expect(renameMoveOf("/web/redirect.ts", place, "/repo").destination).toBe("/web/redirect.ts");
  expect(renameMoveOf("../outside.ts", place, "/repo").destination).toBe("../outside.ts");
});

it("keeps a plain name as a same-folder rename", () => {
  expect(renameMoveOf("session.md", folder(), "/repo")).toEqual({
    destination: "docs/session.md",
    nextPath: "docs/session.md",
    folderPath: "docs",
    relative: false,
  });
});
