import { expect, it } from "vitest";
import { cleanupSummary, onlyKinds } from "./maintenance.ts";

it("the default preview lists every eligible worktree its group counts, across two projects", () => {
  const preview = cleanupSummary();
  const group = preview.groups.find((one) => one.kind === "worktree")!;
  const eligible = preview.entries.filter((entry) => entry.kind === "worktree" && entry.eligible === true);
  expect(eligible).toHaveLength(Number(group.count));
  expect(eligible.every((entry) => entry.reason)).toBe(true);
  expect(new Set(eligible.map((entry) => entry.project?.id)).size).toBe(2);
  expect(eligible.reduce((sum, entry) => sum + Number(entry.bytes), 0)).toBe(Number(group.bytes));
});

it("the worktree-only preview keeps those entries", () => {
  expect(onlyKinds(cleanupSummary(), ["worktree"]).entries).toHaveLength(2);
});

it("a configured cleanup run still honours the kinds limit", async () => {
  const { createMockApi } = await import("./api.ts");
  const mock = createMockApi({ stepMs: 0 });
  mock.setCleanupRun([
    { kind: "worktree", path: "/work/a", removed: true, reason: "Merged into main", eligible: true },
    { kind: "artifact", path: "/art/b", removed: true, reason: "Old", eligible: true },
  ]);
  const res = mock.handle("POST", "/api/storage/cleanup", { kinds: ["worktree"] });
  expect((res.body as { entries: { kind: string }[] }).entries.map((entry) => entry.kind)).toEqual(["worktree"]);
});
