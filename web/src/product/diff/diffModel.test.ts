// @vitest-environment node
import { expect, it } from "vitest";
import {
  changeOf, diffCommentDraftKey, diffCommentRange, diffSelectionAnchor, findHits, gutterNumber, hunkLabel, isBinaryPatch, isLockFile,
  isSelectableDiffRow, numberRows, parsePatch, renameOf, splitRows, updateCommentDraft, withoutWhitespaceChanges,
} from "./diffModel";

const PATCH = "diff --git a/n.txt b/n.txt\nindex 1..2 100644\n--- a/n.txt\n+++ b/n.txt\n@@ -1,3 +1,3 @@ fn()\n one\n-two\n+TWO\n three\n";

it("numbers a removal on the old side, an addition on the new side and a context line on both", () => {
  const rows = numberRows(parsePatch(PATCH));
  expect(rows.map((row) => [row.line.kind, row.oldNo, row.newNo])).toEqual([
    ["hunk", null, null], ["ctx", 1, 1], ["del", 2, null], ["add", null, 2], ["ctx", 3, 3],
  ]);
  expect(rows.map(gutterNumber)).toEqual([null, 1, 2, 2, 3]);
  expect(rows.map((row) => row.at)).toEqual([0, 1, 2, 3, 4]);
});

it("names a hunk by the code it sits in, or by its range when git names none", () => {
  expect(hunkLabel("@@ -1,3 +1,3 @@ fn()")).toBe("@@ fn()");
  expect(hunkLabel("@@ -0,0 +1,26 @@")).toBe("@@ -0,0 +1,26 @@");
});

it("pairs removals with the additions after them for a split view", () => {
  const pairs = splitRows(numberRows(parsePatch(PATCH)));
  expect(pairs.map((pair) => [pair.left?.line.kind ?? null, pair.right?.line.kind ?? null])).toEqual([
    ["hunk", "hunk"], ["ctx", "ctx"], ["del", "add"], ["ctx", "ctx"],
  ]);
});

it("a comment range covers the shown new-side rows, skips removals, and stays within the chip limit", () => {
  const rows = numberRows(parsePatch(PATCH));
  expect(diffCommentRange(rows, 3, 1)).toEqual({ line: 1, endLine: 2, excerpt: "one\nTWO" });
  expect(diffCommentRange(rows, 2, 2)).toBeNull();
  const long = numberRows(parsePatch(`@@ -0,0 +1 @@\n+${"x".repeat(5000)}\n`));
  expect(diffCommentRange(long, 0, 1)).toBeNull();
});

it("anchors a selection to the last numbered row in range and omits anchors for deletions alone", () => {
  const rows = numberRows(parsePatch(PATCH));
  expect(rows.map((row) => isSelectableDiffRow(row))).toEqual([false, true, true, true, true]);
  expect(isSelectableDiffRow(undefined)).toBe(false);

  // Context 1 through deletion 2 (both directions) anchors on row 1 and keeps row 1's excerpt.
  expect(diffSelectionAnchor(rows, 1, 2)).toBe(1);
  expect(diffSelectionAnchor(rows, 2, 1)).toBe(1);
  expect(diffCommentRange(rows, 1, 2)).toEqual({ line: 1, endLine: 1, excerpt: "one" });
  expect(diffCommentRange(rows, 2, 1)).toEqual({ line: 1, endLine: 1, excerpt: "one" });

  // Deletion 2 through addition 3 (both directions) anchors on row 3.
  expect(diffSelectionAnchor(rows, 2, 3)).toBe(3);
  expect(diffSelectionAnchor(rows, 3, 2)).toBe(3);
  expect(diffCommentRange(rows, 2, 3)).toEqual({ line: 2, endLine: 2, excerpt: "TWO" });

  // Deletion alone has no anchor and no range, while an over-limit numbered row keeps its anchor.
  expect(diffSelectionAnchor(rows, 2, 2)).toBeNull();
  const twoDeletes = numberRows(parsePatch("@@ -1,3 +1,1 @@\n one\n-two\n-three\n"));
  expect(diffSelectionAnchor(twoDeletes, 2, 3)).toBeNull();
  expect(diffCommentRange(twoDeletes, 2, 3)).toBeNull();
  const long = numberRows(parsePatch(`@@ -1,2 +1,1 @@\n+${"x".repeat(5000)}\n-removed\n`));
  expect(diffSelectionAnchor(long, 1, 2)).toBe(1);
  expect(diffCommentRange(long, 1, 2)).toBeNull();
});

it("drops a pair that differs only in spacing, as git diff -w would", () => {
  const lines = withoutWhitespaceChanges(parsePatch("@@ -1 +1 @@\n-a  b\n+a b\n"));
  expect(lines.map((line) => line.kind)).toEqual(["hunk", "ctx"]);
});

it("reads a rename's old path and similarity from its header, and knows binary patches and lock files", () => {
  expect(renameOf("similarity index 94%\nrename from a/b.ts\nrename to c.ts\n@@ -1 +1 @@\n-x\n+y\n")).toEqual({ from: "a/b.ts", similarity: 94 });
  expect(renameOf("@@ -1 +1 @@\n-rename from nowhere\n+x\n")).toBeNull();
  expect(isBinaryPatch("diff --git a/x.png b/x.png\nBinary files a/x.png and b/x.png differ\n")).toBe(true);
  expect(isBinaryPatch("@@ -1 +1 @@\n-a\n+b\n")).toBe(false);
  expect(isLockFile("web/package-lock.json")).toBe(true);
  expect(isLockFile("src/lock.ts")).toBe(false);
});

it("maps a file's status to its letter's kind", () => {
  expect(["added", "copied", "deleted", "renamed", "conflicted", "modified", "weird"].map((status) => changeOf({ status }))).toEqual([
    "added", "added", "deleted", "renamed", "conflicted", "modified", "modified",
  ]);
});

it("finds every occurrence, in list order and without regard to case, never in a hunk header", () => {
  const files = [
    { path: "a", lines: parsePatch("@@ -1 +1 @@ next()\n-Next next\n+x\n") },
    { path: "b", lines: parsePatch("@@ -1 +1 @@\n y next\n") },
  ];
  expect(findHits(files, "next")).toEqual([
    { path: "a", row: 1, start: 0 }, { path: "a", row: 1, start: 5 }, { path: "b", row: 1, start: 2 },
  ]);
  expect(findHits(files, "")).toEqual([]);
});

it("keys comment drafts by scope and target line range and prunes cleared drafts", () => {
  const k2 = diffCommentDraftKey("t-1", "worktree", "/repo-a", undefined, "src/app.ts", 3, 3, { line: 2, endLine: 2 });
  const k3 = diffCommentDraftKey("t-1", "worktree", "/repo-a", undefined, "src/app.ts", 4, 4, { line: 3, endLine: 3 });
  const kRange = diffCommentDraftKey("t-1", "worktree", "/repo-a", undefined, "src/app.ts", 3, 4, { line: 2, endLine: 3 });
  const kOtherOrigin = diffCommentDraftKey("t-1", "staged", "/repo-a", undefined, "src/app.ts", 3, 3, { line: 2, endLine: 2 });
  const kOtherCwd = diffCommentDraftKey("t-1", "worktree", "/repo-b", undefined, "src/app.ts", 3, 3, { line: 2, endLine: 2 });
  const kNoRange = diffCommentDraftKey("t-1", "worktree", "/repo-a", undefined, "src/app.ts", 4, 2, null);

  expect(new Set([k2, k3, kRange, kOtherOrigin, kOtherCwd, kNoRange]).size).toBe(6);
  expect(kNoRange).toContain("row:2-4");

  const d1 = updateCommentDraft({}, k2, "Only about line two");
  expect(d1).toEqual({ [k2]: "Only about line two" });
  const d2 = updateCommentDraft(d1, k3, "About line three");
  expect(d2).toEqual({ [k2]: "Only about line two", [k3]: "About line three" });
  const d3 = updateCommentDraft(d2, k2, "");
  expect(d3).toEqual({ [k3]: "About line three" });
  expect(updateCommentDraft(d3, null, "ignored")).toBe(d3);
});
