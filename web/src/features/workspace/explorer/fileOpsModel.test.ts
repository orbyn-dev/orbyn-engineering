// @vitest-environment node
import { expect, it } from "vitest";
import type { Thread } from "../../../api/types";
import type { ExplorerWorktree } from "../../../generated/ExplorerWorktree";
import {
  checkoutRootPlace,
  childOpPath,
  currentRootPlace,
  filePlaceOf,
  folderPlaceOf,
  mutateRepoId,
  parentPlaceOf,
} from "./fileOpsModel";
import { checkoutFileKey, checkoutFolderKey, checkoutKey, type Row, type ThreadCheckout } from "./model";

const thread = { id: "t1", project_id: "p1", cwd: "/task" } as Thread;

const primaryCheckout: ThreadCheckout = {
  threadId: "t1",
  readRepoId: undefined,
  repoId: "p1",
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

const repoRow = (checkout: ThreadCheckout): Row => ({
  key: checkoutKey(checkout),
  kind: "repo",
  depth: 2,
  projectId: "p1",
  label: checkout.branch,
  current: true,
  checkout,
});

const dirRow = (checkout: ThreadCheckout, path: string): Row => ({
  key: checkoutFolderKey(checkout, path),
  kind: "dir",
  depth: 3,
  projectId: "p1",
  label: path,
  path,
  checkout,
});

const fileRow = (checkout: ThreadCheckout, path: string): Row => ({
  key: checkoutFileKey(checkout, path),
  kind: "file",
  depth: 4,
  projectId: "p1",
  label: path,
  path,
  checkout,
});

it("keeps multi-repo primary checkout paths repo-relative without repoName prefix and omits repoId", () => {
  const rows = [repoRow(primaryCheckout), dirRow(primaryCheckout, "src"), fileRow(primaryCheckout, "src/main.ts")];
  const root = checkoutRootPlace(rows, thread, primaryCheckout)!;
  expect(root).not.toBeNull();
  expect(root.opFolder).toBe("");
  expect(root.displayPath).toBe("/task/orbyn-app");
  expect(childOpPath(root, "new.ts")).toBe("new.ts");
  expect(mutateRepoId(root)).toBeUndefined();

  const dir = folderPlaceOf(rows[1]!, thread)!;
  expect(dir.opFolder).toBe("src");
  expect(dir.displayPath).toBe("/task/orbyn-app/src");
  expect(childOpPath(dir, "app.ts")).toBe("src/app.ts");
  expect(mutateRepoId(dir)).toBeUndefined();

  const file = filePlaceOf(rows[2]!, thread)!;
  expect(file.folder.opFolder).toBe("src");
  expect(childOpPath(file.folder, file.name)).toBe("src/main.ts");
  expect(mutateRepoId(file.folder)).toBeUndefined();
});

it("enables multi-repo secondary checkout mutations with readRepoId and repo-relative paths", () => {
  const rows = [repoRow(secondaryCheckout), dirRow(secondaryCheckout, "plans"), fileRow(secondaryCheckout, "plans/plan.md")];
  const root = currentRootPlace(rows, thread, secondaryCheckout)!;
  expect(root).not.toBeNull();
  expect(root.opFolder).toBe("");
  expect(root.displayPath).toBe("/task/orbyn-planner");
  expect(mutateRepoId(root)).toBe("planner");

  const dir = folderPlaceOf(rows[1]!, thread)!;
  expect(dir.opFolder).toBe("plans");
  expect(childOpPath(dir, "draft.md")).toBe("plans/draft.md");
  expect(mutateRepoId(dir)).toBe("planner");
  expect(parentPlaceOf(dir, thread)?.opFolder).toBe("");

  const file = filePlaceOf(rows[2]!, thread)!;
  expect(file.folder.opFolder).toBe("plans");
  expect(childOpPath(file.folder, file.name)).toBe("plans/plan.md");
  expect(mutateRepoId(file.folder)).toBe("planner");
});

it("refuses mutations on untrusted, foreign-thread, or readRepoId-less secondary checkouts", () => {
  const untrusted: ThreadCheckout = { ...secondaryCheckout, trusted: false };
  const untrustedRows = [repoRow(untrusted), dirRow(untrusted, "plans"), fileRow(untrusted, "plans/plan.md")];
  expect(checkoutRootPlace(untrustedRows, thread, untrusted)).toBeNull();
  expect(folderPlaceOf(untrustedRows[1]!, thread)).toBeNull();
  expect(filePlaceOf(untrustedRows[2]!, thread)).toBeNull();

  const missingId: ThreadCheckout = { ...secondaryCheckout, readRepoId: undefined };
  const missingRows = [repoRow(missingId), dirRow(missingId, "plans"), fileRow(missingId, "plans/plan.md")];
  expect(checkoutRootPlace(missingRows, thread, missingId)).toBeNull();
  expect(folderPlaceOf(missingRows[1]!, thread)).toBeNull();
  expect(filePlaceOf(missingRows[2]!, thread)).toBeNull();

  const otherThread = { ...thread, id: "t-other" };
  expect(folderPlaceOf(dirRow(secondaryCheckout, "plans"), otherThread)).toBeNull();
  expect(filePlaceOf(fileRow(secondaryCheckout, "plans/plan.md"), otherThread)).toBeNull();
});

it("keeps single-repo worktree paths relative to thread cwd with no repoId", () => {
  const worktree = { id: "w1", path: "/repo" } as ExplorerWorktree;
  const rootThread = { id: "t1", project_id: "p1", cwd: "/repo" } as Thread;
  const rootFileRow: Row = { key: "f:p1:w1:src/a.ts", kind: "file", depth: 4, projectId: "p1", label: "a.ts", path: "src/a.ts", worktree };
  const rootFile = filePlaceOf(rootFileRow, rootThread)!;
  expect(rootFile.folder.opFolder).toBe("src");
  expect(childOpPath(rootFile.folder, rootFile.name)).toBe("src/a.ts");
  expect(mutateRepoId(rootFile.folder)).toBeUndefined();

  const subThread = { id: "t1", project_id: "p1", cwd: "/repo/packages/web" } as Thread;
  const subFileRow: Row = { key: "f:p1:w1:packages/web/sub/a.ts", kind: "file", depth: 4, projectId: "p1", label: "a.ts", path: "packages/web/sub/a.ts", worktree };
  const subFile = filePlaceOf(subFileRow, subThread)!;
  expect(subFile.folder.opFolder).toBe("sub");
  expect(childOpPath(subFile.folder, subFile.name)).toBe("sub/a.ts");
  expect(mutateRepoId(subFile.folder)).toBeUndefined();
});
