import { afterEach, expect, it, vi } from "vitest";
import type { FileContent, Thread } from "../../../api/types";
import type { ReviewChip } from "../../../product/composer/composerContext";
import { useComposerChips } from "../../../product/state/composerChipStore";
import { useWorkspace } from "../../../product/state/workspace";
import { evictSession, sessionFor } from "./codeSession";
import { noteCodeSave } from "./noteCodeSave";

const api = vi.hoisted(() => ({ read: vi.fn(), save: vi.fn(), taskFolder: vi.fn() }));
vi.mock("../api", () => ({ checkoutApi: () => api }));
vi.mock("../../repos", () => ({ reposApi: () => api }));

const root = { projectId: "app", worktreeId: "work", worktreePath: "/work", revision: "dir" };
const before: FileContent = {
  path: "a.ts", content: "first\noriginal", revision: "r1", size: 14, max_bytes: 1024,
  read_only: false, binary: false, truncated: false,
};
const after = { ...before, content: "new\nfirst\noriginal", revision: "r2" };

function annotate(id: string, cwd = "/work", project = "app", fields: Partial<ReviewChip> = {}) {
  const thread = { id, project_id: project, cwd } as Thread;
  useWorkspace.setState(state => ({ threads: { ...state.threads, [id]: thread } }));
  const chip: ReviewChip = { id, kind: "review", path: before.path, line: 2, excerpt: "original",
    comment: "Explain", sourceCwd: cwd, sourceRevision: before.revision, ...fields };
  useComposerChips.getState().add(id, chip);
  return chip;
}

afterEach(() => {
  evictSession(root);
  useWorkspace.setState({ threads: {} });
  useComposerChips.setState({ chips: {} });
  vi.resetAllMocks();
});

it("moves only pending comments for the saved checkout and revision, then marks edited text stale", async () => {
  annotate("current");
  const others = [
    annotate("other-project", "/work", "other"),
    annotate("other-checkout", "/work-2"),
    annotate("other-repo", "/work", "app", { repoId: "foreign" }),
    annotate("other-snapshot", "/work", "app", { sourceRevision: "older" }),
  ];
  const session = sessionFor(root);
  api.read.mockResolvedValue(before);
  await session.open(before.path);
  session.update(before.path, { text: after.content });
  api.save.mockResolvedValueOnce(after);
  expect(await session.save(before.path)).toBe(true);
  const chips = () => useComposerChips.getState().chips;
  expect(chips().current).toMatchObject([{ line: 3, sourceRevision: "r2" }]);
  const changed = { ...after, content: "new\nfirst\nchanged", revision: "r3" };
  session.update(before.path, { text: changed.content });
  api.save.mockResolvedValueOnce(changed);
  expect(await session.saveAll()).toBe(true);
  expect(chips().current).toMatchObject([{ line: 3, sourceRevision: "r3", stale: true, excerpt: "original" }]);
  for (const chip of others) expect(chips()[chip.id]?.[0]).toBe(chip);
  expect(api.taskFolder).not.toHaveBeenCalled();
});

it.each([
  ["CRLF to LF", "\r\n", "\n"],
  ["LF to CRLF", "\n", "\r\n"],
  ["CR to LF", "\r", "\n"],
  ["LF to CR", "\n", "\r"],
])("keeps the comment on its displayed line after an insertion and %s conversion", async (_, from, to) => {
  const chip = annotate("current");
  await noteCodeSave(root,
    { ...before, content: ["first", "original", "last"].join(from) },
    { ...after, content: ["new", "first", "original", "last"].join(to) },
  );
  expect(useComposerChips.getState().chips.current).toEqual([{ ...chip, line: 3, sourceRevision: "r2" }]);
});

it("does not move comments after a conflict or use the wrong base on explicit overwrite", async () => {
  const original = annotate("current");
  const session = sessionFor(root);
  const disk = { ...before, revision: "external", content: "external" };
  api.read.mockResolvedValueOnce(before).mockResolvedValueOnce(disk);
  await session.open(before.path);
  session.update(before.path, { text: after.content });
  api.save.mockRejectedValueOnce({ code: "file_conflict" }).mockResolvedValueOnce(after);
  expect(await session.save(before.path)).toBe(false);
  expect(useComposerChips.getState().chips.current?.[0]).toBe(original);
  expect(await session.save(before.path, disk.revision)).toBe(true);
  expect(useComposerChips.getState().chips.current?.[0]).toBe(original);
});

it("requires a trusted task checkout for the saved repository, regardless of its display name", async () => {
  const taskRoot = { ...root, repoId: "lib", worktreePath: "/task/lib" };
  const pending = annotate("task", "/task", "app", { repoId: "lib", repoName: "lib" });
  const primary = annotate("primary", "/task");
  const folder = { root: "/task", repos: [{ repo_id: "lib", name: "lib", trusted: true }] };
  api.taskFolder.mockResolvedValueOnce(null).mockResolvedValueOnce(folder);
  await noteCodeSave(taskRoot, before, after);
  expect(useComposerChips.getState().chips.task?.[0]).toBe(pending);
  await noteCodeSave(taskRoot, before, after);
  expect(useComposerChips.getState().chips.task).toMatchObject([{ line: 3, sourceRevision: "r2" }]);
  expect(useComposerChips.getState().chips.primary?.[0]).toBe(primary);
});

it("applies consecutive saves in order while checking a task checkout only once", async () => {
  const taskRoot = { ...root, worktreePath: "/task/app" };
  annotate("task", "/task");
  api.taskFolder.mockResolvedValueOnce({ root: "/task", repos: [{ repo_id: "app", name: "app", trusted: true }] });
  const first = noteCodeSave(taskRoot, before, after);
  const second = noteCodeSave(taskRoot, after, { ...after, content: "again\n" + after.content, revision: "r3" });
  await Promise.all([first, second]);
  expect(api.taskFolder).toHaveBeenCalledTimes(1);
  expect(useComposerChips.getState().chips.task).toMatchObject([{ line: 4, sourceRevision: "r3" }]);
});
