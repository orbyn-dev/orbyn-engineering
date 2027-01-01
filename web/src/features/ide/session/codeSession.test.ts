import { afterEach, expect, it, vi } from "vitest";
import type { FileContent } from "../../../api/types";
import { previousView, remember } from "./codeRecovery";
import { orphanedDrafts } from "./orphanedDrafts";
import {
  activeSessionCount,
  dirty,
  evictSession,
  pendingCodeChanges,
  pruneProjectSessions,
  pruneWorktreeSessions,
  rootKey,
  sessionFor,
} from "./codeSession";

const api = vi.hoisted(() => ({ read: vi.fn(), save: vi.fn() }));
vi.mock("../api", () => ({ checkoutApi: () => api }));
const file: FileContent = {
  path: "src/a.ts", content: "base", revision: "original", size: 4, max_bytes: 1024,
  read_only: false, binary: false, truncated: false,
};
let revision = 0;
function nextRoot(projectId = "app", worktreeId = "main") {
  return { projectId, worktreeId, revision: String(++revision) };
}
afterEach(() => {
  vi.resetAllMocks();
  sessionStorage.clear();
  pruneProjectSessions(new Set());
});

it("does not replace an unsaved editor when a link resolves to its canonical path", async () => {
  const session = sessionFor(nextRoot());
  api.read.mockResolvedValue(file);
  await session.open(file.path);
  session.update(file.path, { text: "local edits" });
  await session.open("./src//a.ts", true, { line: 3, column: 1 });
  expect(session.store.getState().docs).toHaveLength(1);
  expect(session.find(file.path)).toMatchObject({ text: "local edits", pinned: true, jump: { line: 3, column: 1 } });
  await session.open(file.path, true, undefined, true);
  expect(session.find(file.path)?.text).toBe("local edits");
});

it.each(["local edits", ""])("keeps a failed recovery read-only through persistence and retries on reopen (%s)", async (text) => {
  const root = nextRoot();
  const id = rootKey(root);
  const tab = { path: file.path, text, base: file.revision };
  remember(id, { tabs: [tab] });
  api.read.mockRejectedValueOnce(new Error("offline")).mockResolvedValueOnce({ ...file, content: "on disk", revision: "new" });
  const session = sessionFor(root);
  await session.restore();
  expect(api.read).toHaveBeenCalledWith(file.path, undefined, true);
  const recovered = session.find(file.path)!;
  expect(recovered.file.read_only).toBe(true);
  expect(dirty(recovered)).toBe(true);
  expect(await session.save(file.path)).toBe(false);
  session.persist();
  expect(previousView(id)?.tabs).toEqual([tab]);
  await session.open(file.path);
  expect(session.find(file.path)).toMatchObject({ text, conflict: { revision: "new" } });
  expect(api.save).not.toHaveBeenCalled();
  session.close(file.path);
  session.persist();
  expect(previousView(id)?.tabs).toEqual([]);
});

it("retains the draft if the original file became binary", async () => {
  const root = nextRoot();
  const tab = { path: file.path, text: "unsaved", base: file.revision };
  remember(rootKey(root), { tabs: [tab] });
  api.read.mockResolvedValueOnce({ ...file, binary: true, content: "" });
  const session = sessionFor(root);
  await session.restore();
  session.persist();
  expect(previousView(rootKey(root))?.tabs).toEqual([tab]);
  expect(session.find(file.path)?.file.read_only).toBe(true);
});

it.each([
  { label: "direct 404", error: { status: 404, code: "not_found", message: "Not found" } },
  { label: "file_conflict with null revision", error: { code: "file_conflict", detail: { revision: null } } },
  { label: "file_conflict followed by 404 read", error: { code: "file_conflict" }, readError: { status: 404, code: "not_found" } },
])("marks deleted-on-disk save errors as structured deleted_on_disk conflict ($label)", async ({ error, readError }) => {
  const session = sessionFor(nextRoot());
  api.read.mockResolvedValueOnce(file);
  await session.open(file.path, true);
  session.update(file.path, { text: "keep my content" });

  api.save.mockRejectedValueOnce(error);
  if (readError) api.read.mockRejectedValueOnce(readError);
  expect(await session.save(file.path)).toBe(false);

  expect(session.store.getState().error).toBe("");
  expect(session.find(file.path)).toMatchObject({ conflictKind: "deleted_on_disk", text: "keep my content" });
  expect(dirty(session.find(file.path)!)).toBe(true);

  // Normal save refuses without explicit null base_revision; save(path, null) recreates the file.
  expect(await session.save(file.path)).toBe(false);
  expect(api.save).toHaveBeenCalledTimes(1);

  api.save.mockResolvedValueOnce({ ...file, content: "keep my content", revision: "recreated" });
  expect(await session.save(file.path, null)).toBe(true);
  expect(api.save).toHaveBeenLastCalledWith({ path: file.path, content: "keep my content", base_revision: null });
  expect(session.find(file.path)?.conflictKind).toBeUndefined();
});

it("never overwrites or evicts an unresolved conflict tab when opening files", async () => {
  const session = sessionFor(nextRoot());
  const other: FileContent = { ...file, path: "src/b.ts", content: "other", revision: "b1" };
  api.read.mockResolvedValueOnce(file);
  await session.open(file.path, false);
  session.update(file.path, { text: "local", conflictKind: "deleted_on_disk" });

  // Opening an unpinned preview tab does not evict the conflicted tab.
  api.read.mockResolvedValueOnce(other);
  await session.open(other.path, false);
  expect(session.find(file.path)).toMatchObject({ text: "local", conflictKind: "deleted_on_disk" });

  // Reopening via canonical alias keeps the conflict and text intact.
  api.read.mockResolvedValueOnce({ ...file, content: "fresh" });
  await session.open("./src//a.ts", true);
  expect(session.find(file.path)).toMatchObject({ text: "local", conflictKind: "deleted_on_disk" });
});

it("prunes orphaned sessions for closed projects and deleted worktrees so they cannot block quit", async () => {
  const p1Main = nextRoot("p1", "wt-main");
  const p1Deleted = nextRoot("p1", "wt-deleted");
  const p2Main = nextRoot("p2", "wt-main");
  api.read.mockResolvedValue(file);

  for (const r of [p1Main, p1Deleted, p2Main]) {
    const s = sessionFor(r);
    await s.open(file.path, true);
    s.update(file.path, { text: "dirty-" + r.projectId + "-" + r.worktreeId });
  }
  expect(pendingCodeChanges()).toHaveLength(3);

  pruneProjectSessions(new Set(["p1"]));
  expect(pendingCodeChanges().map(c => c.session.root.projectId)).toEqual(["p1", "p1"]);
  expect(orphanedDrafts()).toMatchObject([
    { path: file.path, text: "dirty-p2-wt-main", reason: "project_removed", root: p2Main },
  ]);

  pruneWorktreeSessions("p1", undefined, [{ id: "wt-main", checkout_revision: p1Main.revision }]);
  expect(pendingCodeChanges().map(c => c.session.root.worktreeId)).toEqual(["wt-main"]);
  expect(orphanedDrafts()).toMatchObject([
    { path: file.path, text: "dirty-p2-wt-main", reason: "project_removed", root: p2Main },
    { path: file.path, text: "dirty-p1-wt-deleted", reason: "worktree_removed", root: p1Deleted },
  ]);
});

it("evicts oldest clean sessions beyond LRU cap without evicting dirty sessions, and supports reopenClosed + saveAll", async () => {
  api.read.mockImplementation(async (path: string) => ({ ...file, path }));
  const dirtySession = sessionFor(nextRoot("keep", "dirty"));
  await dirtySession.open("src/a.ts", true);
  await dirtySession.open("src/b.ts", true);
  dirtySession.update("src/a.ts", { text: "edit-a" });
  dirtySession.update("src/b.ts", { text: "edit-b" });

  // Create 15 additional clean sessions; LRU cap (12) evicts oldest clean ones while preserving the dirty one.
  for (let i = 0; i < 15; i++) {
    sessionFor(nextRoot("clean-" + i, "main"));
  }
  expect(activeSessionCount()).toBe(12);
  expect(pendingCodeChanges().map(c => c.session)).toContain(dirtySession);

  // saveAll saves all dirty savable tabs cleanly.
  api.save.mockImplementation(async ({ path, content }) => ({ ...file, path, content, revision: "saved" }));
  expect(await dirtySession.saveAll()).toBe(true);
  expect(api.save).toHaveBeenCalledTimes(2);

  // close + reopenClosed restores tabs in LIFO order.
  dirtySession.close("src/a.ts");
  dirtySession.close("src/b.ts");
  expect(dirtySession.store.getState().docs).toHaveLength(0);
  expect(await dirtySession.reopenClosed()).toBe(true);
  expect(dirtySession.store.getState().active).toBe("src/b.ts");
  expect(await dirtySession.reopenClosed()).toBe(true);
  expect(dirtySession.store.getState().active).toBe("src/a.ts");
  expect(await dirtySession.reopenClosed()).toBe(false);

  evictSession(dirtySession.root);
});
