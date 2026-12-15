// @vitest-environment node
import { expect, it } from "vitest";
import type { EditorSession } from "./editorSessions";
import { affectedEdits } from "./worktreeEdits";

const edit = (cwd: string, patch: Partial<EditorSession> = {}): EditorSession => ({
  key: cwd, threadId: "hidden-thread", cwd, path: "src/main.ts", tabs: [], text: "edit", saved: "base",
  line: null, eol: "LF", mixed: false, revision: "r", saving: false, trouble: null, ...patch,
});

it("guards only affected worktrees including hidden edits, nested worktrees and pending saves", () => {
  const edits = {
    hidden: edit("/repo/one/src"),
    sibling: edit("/repo/one-other"),
    saved: edit("/repo/two", { text: "base" }),
    pending: edit("/repo/three", { text: "base", saving: true }),
    otherRepo: edit("/task", { repoId: "r", repoName: "web" }),
  };
  expect(affectedEdits(["/repo/one/", "/repo/two", "/repo/three", "/task/web"], edits))
    .toEqual(["/repo/one/src/src/main.ts", "/repo/three/src/main.ts", "/task/web/src/main.ts"]);
  expect(affectedEdits(["/task/api", "/elsewhere/one"], edits)).toEqual([]);
  expect(affectedEdits(["C:\\Work\\ONE"], { win: edit("c:/work/one") })).toHaveLength(1);
});
