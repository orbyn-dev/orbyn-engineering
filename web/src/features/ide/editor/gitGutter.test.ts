import { EditorState } from "@codemirror/state";
import { EditorView } from "@codemirror/view";
import { describe, expect, it } from "vitest";
import { gitGutterExtension, mergeFileDiffMarks, parseUnifiedDiffLines } from "./gitGutter";

describe("gitGutter", () => {
  it("parses added, modified, and deleted hunks accurately from unified diffs", () => {
    const patch = [
      "diff --git a/app.ts b/app.ts",
      "--- a/app.ts",
      "+++ b/app.ts",
      "@@ -1,5 +1,6 @@",
      " line1",
      "-oldLine2",
      "+newLine2",
      "+addedLine3",
      " line4",
      "-removedLine5",
      " line6",
      "@@ -10,1 +11,2 @@",
      " tail",
      "+pureAdded",
    ].join("\n");

    const marks = parseUnifiedDiffLines(patch);
    expect(marks.get(2)).toBe("modified");
    expect(marks.get(3)).toBe("modified");
    expect(marks.get(4)).toBe("deleted");
    expect(marks.get(12)).toBe("added");
    expect(marks.has(1)).toBe(false);
  });

  it("merges staged and worktree diffs for the same file cleanly", () => {
    const merged = mergeFileDiffMarks([
      { path: "a.ts", status: "modified", additions: 1, deletions: 0, patch: "@@ -1,1 +1,2 @@\n top\n+stagedAdd" },
      { path: "a.ts", status: "modified", additions: 1, deletions: 1, patch: "@@ -5,1 +5,1 @@\n-old\n+new" },
    ]);
    const fileMarks = merged.get("a.ts")!;
    expect(fileMarks.get(2)).toBe("added");
    expect(fileMarks.get(5)).toBe("modified");
  });

  it("keeps active hunks intact across deleted --- / added +++ lines and anchors -U0 pure deletions accurately", () => {
    const sqlAndCppPatch = [
      "diff --git a/ops.sql b/ops.sql",
      "--- a/ops.sql",
      "+++ b/ops.sql",
      "@@ -1,4 +1,4 @@",
      " SELECT 1;",
      "--- note",
      "---i;",
      "+++i;",
      "+SELECT 2;",
      " SELECT 3;",
      "@@ -10,2 +9,0 @@",
      "-removedA",
      "-removedB",
    ].join("\n");

    const marks = parseUnifiedDiffLines(sqlAndCppPatch);
    expect(marks.get(2)).toBe("modified");
    expect(marks.get(3)).toBe("modified");
    expect(marks.get(4)).toBeUndefined();
    // Zero-count pure deletion hunk `@@ -10,2 +9,0 @@` anchors on line 9 (not line 8).
    expect(marks.get(9)).toBe("deleted");
    expect(marks.get(8)).toBeUndefined();
  });

  it("renders crisp git gutter markers inside a CodeMirror 6 view", () => {
    const marks = new Map<number, "added" | "modified" | "deleted">([
      [1, "added"],
      [2, "modified"],
      [3, "deleted"],
    ]);
    const parent = document.createElement("div");
    document.body.append(parent);
    const view = new EditorView({
      parent,
      state: EditorState.create({
        doc: "one\ntwo\nthree\nfour",
        extensions: [gitGutterExtension(marks)],
      }),
    });
    try {
      expect(parent.querySelector(".cm-git-gutter")).not.toBeNull();
      expect(parent.querySelector('[data-git-change="added"]')).not.toBeNull();
      expect(parent.querySelector('[data-git-change="modified"]')).not.toBeNull();
      expect(parent.querySelector('[data-git-change="deleted"]')).not.toBeNull();
    } finally {
      view.destroy();
      parent.remove();
    }
  });
});
