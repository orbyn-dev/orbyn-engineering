import { act, cleanup, fireEvent, render, renderHook, screen, waitFor } from "@testing-library/react";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import { CodeQuitGuard } from "../../../app/shell/quit/CodeQuitGuard";
import { useWorkspace } from "../../../product/state/workspace";
import { OrphanedDraftsBanner } from "../workbench/OrphanedDraftsBanner";
import { remember } from "./codeRecovery";
import { hasUnsavedCode, pendingCodeChanges, pruneProjectSessions, pruneWorktreeSessions, rootKey, sessionFor } from "./codeSession";
import { orphanedDrafts } from "./orphanedDrafts";
import { useCodeRoots } from "./useCodeRoots";

const mocks = vi.hoisted(() => ({ read: vi.fn(), save: vi.fn(), codeRoots: vi.fn(), invoke: vi.fn() }));
vi.mock("../api", () => ({ checkoutApi: () => ({ read: mocks.read, save: mocks.save }), codeRoots: mocks.codeRoots }));
vi.mock("../../../api/bridge", () => ({ bridge: () => ({ invoke: mocks.invoke }) }));

const file = (path: string, content = "base", revision = "r1") => ({ path, content, revision, read_only: false, size: 4, max_bytes: 1024, binary: false, truncated: false });
const click = async (name: string) => act(async () => { fireEvent.click(screen.getByRole("button", { name })); });
const openDirty = async (projectId: string, worktreeId: string, revision: string, path: string, text: string) => {
  const s = sessionFor({ projectId, worktreeId, revision }); await s.open(path); s.update(path, { text }); return s;
};

beforeEach(() => {
  vi.resetAllMocks();
  mocks.invoke.mockResolvedValue(undefined);
  mocks.read.mockImplementation(async (path: string) => file(path));
  mocks.save.mockImplementation(async ({ path, content }: { path: string; content: string }) => file(path, content, "r2"));
  useWorkspace.setState({ projects: { data: [{ id: "p1", name: "Atlas", path: "/p1", trusted: true, is_git: true, created_at: "", managed: false, scratch: false }], loading: false, error: null } });
});
afterEach(() => { cleanup(); pruneProjectSessions(new Set()); });

it("preserves sensitive, saving, and restoring drafts in memory without sessionStorage, and blocks save after dispose", async () => {
  await openDirty("p1", "wt-a", "rev11111111", ".env", "API_KEY=supersecret123");
  await openDirty("p1", "wt-b", "rev22222222", ".env", "API_KEY=secondsecret");
  const restoreRoot = { projectId: "p2", worktreeId: "wt-restoring", revision: "rev33333333" };
  remember(rootKey(restoreRoot), { tabs: [{ path: "notes.ts", text: "restoring draft", base: "b0" }] });
  let resolveRead!: (v: ReturnType<typeof file>) => void;
  mocks.read.mockImplementationOnce(() => new Promise(r => { resolveRead = r; }));
  const s3 = sessionFor(restoreRoot);
  void s3.restore();
  await waitFor(() => expect(s3.restoringDrafts()).toHaveLength(1));

  const savingSession = await openDirty("p3", "wt-save", "rev44444444", "saving.ts", "in-flight save");
  let resolveSave!: (v: ReturnType<typeof file>) => void;
  mocks.save.mockImplementationOnce(() => new Promise(r => { resolveSave = r; }));
  const pendingSave = savingSession.save("saving.ts");

  pruneWorktreeSessions("p1", undefined, []);
  pruneProjectSessions(new Set(["p1"]));
  resolveRead(file("notes.ts"));
  resolveSave(file("saving.ts", "in-flight save", "r2"));
  await pendingSave;
  expect(await savingSession.save("saving.ts")).toBe(false);
  expect(mocks.save).toHaveBeenCalledTimes(1);
  expect(pendingCodeChanges()).toHaveLength(0);
  expect(hasUnsavedCode()).toBe(true);
  expect(orphanedDrafts()).toMatchObject([{ path: ".env", text: "API_KEY=supersecret123", reason: "worktree_removed", restoring: false }, { path: ".env", text: "API_KEY=secondsecret", reason: "worktree_removed", restoring: false }, { path: "notes.ts", text: "restoring draft", reason: "project_removed", restoring: true }, { path: "saving.ts", text: "in-flight save", reason: "project_removed", restoring: false }]);
  expect(sessionStorage.length).toBe(0);
});

it("keeps missing worktrees without revision, changed-revision dirty sessions, and failed refreshes unpruned", async () => {
  await openDirty("p1", "wt-missing", "rev-keep", "a.ts", "still active");
  await openDirty("p1", "wt-chg", "rev-old", "b.ts", "dirty rev");
  mocks.codeRoots.mockRejectedValueOnce(new Error("offline"));
  const { result } = renderHook(() => useCodeRoots("p1", undefined, true));
  await waitFor(() => expect(result.current.message).toBe("offline"));
  pruneWorktreeSessions("p1", undefined, [{ id: "wt-missing", checkout_revision: undefined }, { id: "wt-chg", checkout_revision: "rev-new" }]);
  expect(pendingCodeChanges()).toHaveLength(2);
  expect(orphanedDrafts()).toHaveLength(0);
});

it("exposes copy and discard controls in OrphanedDraftsBanner with distinct revision labels", async () => {
  const writeText = vi.fn(async (_text: string) => undefined);
  Object.defineProperty(navigator, "clipboard", { configurable: true, value: { writeText } });
  await openDirty("p1", "wt-1", "aaaa11119999", "dup.ts", "first");
  await openDirty("p1", "wt-1", "bbbb22229999", "dup.ts", "second");
  pruneProjectSessions(new Set());
  render(<OrphanedDraftsBanner />);
  fireEvent.click(screen.getByRole("button", { name: "Review drafts" }));
  const dialog = screen.getByRole("dialog", { name: "Recovered unsaved edits" });
  expect(dialog).toHaveTextContent("rev aaaa1111");
  expect(dialog).toHaveTextContent("rev bbbb2222");
  await click("Copy all");
  expect(writeText.mock.calls[0]?.[0]).toContain("first");
  expect(writeText.mock.calls[0]?.[0]).toContain("second");
  fireEvent.click(screen.getAllByRole("button", { name: "Discard" })[0]!);
  expect(orphanedDrafts()).toHaveLength(1);
  fireEvent.click(screen.getByRole("button", { name: "Discard all" }));
  expect(orphanedDrafts()).toHaveLength(0);
});

it("honors orphaned and late-arriving orphaned drafts across Quit, Reload, and Reconnect", async () => {
  await openDirty("p1", "wt-live", "live123456", "live.ts", "live text");
  await openDirty("p2", "wt-late", "late123456", "late.ts", "late text");
  render(<CodeQuitGuard />);
  act(() => { window.dispatchEvent(new CustomEvent("orbyn:code-quit", { detail: 1 })); });
  pruneProjectSessions(new Set(["p1"]));
  await click("Save all");
  expect(screen.getByRole("alert")).toHaveTextContent("edited files changed");
  expect(mocks.save).not.toHaveBeenCalled();
  await click("Save all");
  expect(mocks.save).toHaveBeenCalledTimes(1);
  expect(screen.getByRole("alert")).toHaveTextContent("read-only and cannot be saved");
  expect(screen.queryByRole("button", { name: "Save all" })).toBeNull();
  await click("Cancel");

  act(() => { window.dispatchEvent(new CustomEvent("orbyn:code-reload", { detail: { id: 2, force: false } })); });
  expect(screen.queryByRole("button", { name: "Save & Reload" })).toBeNull();
  mocks.invoke.mockRejectedValueOnce(new Error("Window busy"));
  await click("Discard & Reload");
  expect(screen.getByRole("alert")).toHaveTextContent("Window busy");
  expect(orphanedDrafts()).toHaveLength(1);
  await click("Cancel");

  await openDirty("p1", "wt-live2", "live222222", "live2.ts", "live2");
  act(() => { window.dispatchEvent(new CustomEvent("orbyn:code-reconnect", { detail: 3 })); });
  expect(screen.queryByRole("button", { name: "Reconnect & reapply drafts" })).toBeNull();
  await openDirty("p3", "wt-late2", "late222222", "late2.ts", "late2");
  pruneProjectSessions(new Set(["p1"]));
  mocks.invoke.mockRejectedValueOnce(new Error("reconnect busy"));
  await click("Discard edits and reconnect");
  expect(screen.getByRole("alert")).toHaveTextContent("edited files changed");
  await click("Discard edits and reconnect");
  expect(screen.getByRole("alert")).toHaveTextContent("Couldn’t reconnect");
  expect(orphanedDrafts()).toHaveLength(2);
  await click("Discard edits and reconnect");
  expect(mocks.invoke).toHaveBeenLastCalledWith("code_quit_guard", { action: "resume", request: 3 });
  expect(orphanedDrafts()).toHaveLength(0);
  expect(mocks.save).toHaveBeenCalledTimes(1);
});
