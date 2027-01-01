import { act, cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import { RECONNECT_DRAFT_TTL_MS } from "../../../features/ide/session/codeRecovery";
import { evictSession, pendingCodeChanges, sessionFor } from "../../../features/ide/session/codeSession";
import { registerDirtyBuffer, resetCodeBufferBridge, unregisterDirtyBuffer } from "../../../product/state/navigation/codeBufferBridge";
import { CodeQuitGuard } from "./CodeQuitGuard";

const { invoke, save, read } = vi.hoisted(() => ({ invoke: vi.fn(), save: vi.fn(), read: vi.fn() }));
vi.mock("../../../api/bridge", () => ({ bridge: () => ({ invoke }) }));
vi.mock("../../../features/ide/api", () => ({ checkoutApi: () => ({ read, save }), ideApi: {} }));

let id = 0;
const file = (path: string, content = "disk", revision = "original") => ({
  path, content, revision, read_only: false, size: 4, max_bytes: 1024, binary: false, truncated: false,
});
async function edit(worktreeId: string, path: string) {
  const session = sessionFor({ projectId: "example" + ++id, worktreeId, revision: "checkout" });
  await session.open(path);
  session.update(path, { text: worktreeId + " edit" });
  return session;
}
const ask = () => act(() => { window.dispatchEvent(new CustomEvent("orbyn:code-quit", { detail: 7 })); });
const choose = async (name: string) => {
  await act(async () => { fireEvent.click(screen.getByRole("button", { name })); });
};
const confirmed = () => expect(invoke).toHaveBeenCalledWith("code_quit_guard", { action: "confirm", request: 7 });

beforeEach(() => {
  vi.resetAllMocks();
  invoke.mockResolvedValue(undefined);
  read.mockImplementation(async (path: string) => file(path));
  save.mockImplementation(async ({ path, content }) => file(path, content, "new"));
});
afterEach(() => {
  vi.useRealTimers();
  cleanup();
  sessionStorage.clear();
  resetCodeBufferBridge();
  for (const { session, doc } of pendingCodeChanges()) session.close(doc.file.path);
});

it("allows a clean quit without opening the hidden main window", async () => {
  render(<CodeQuitGuard />);
  ask();
  await waitFor(confirmed);
  expect(screen.queryByRole("dialog")).toBeNull();
  expect(invoke).not.toHaveBeenCalledWith("code_quit_guard", { action: "show", request: 7 });
});

it("saves both foreground and detached sessions using their checked revisions", async () => {
  await edit("main", "one.ts");
  await edit("feature", "two.ts");
  render(<CodeQuitGuard />);
  ask();
  ask();
  expect(screen.getAllByRole("dialog")).toHaveLength(1);
  expect(screen.getByRole("button", { name: "Cancel" })).toHaveFocus();
  expect(screen.getByText("one.ts")).toBeVisible();
  expect(screen.getByText("two.ts")).toBeVisible();
  await choose("Save all");
  confirmed();
  expect(save.mock.calls.map(([request]) => request)).toEqual([
    { path: "one.ts", content: "main edit", base_revision: "original" },
    { path: "two.ts", content: "feature edit", base_revision: "original" },
  ]);
  expect(pendingCodeChanges()).toHaveLength(0);
});

it("keeps a conflicted document editable and never retries by overwriting", async () => {
  const session = await edit("branch", "shared.ts");
  save.mockRejectedValueOnce({ code: "file_conflict" });
  read.mockResolvedValueOnce(file("shared.ts", "changed", "external"));
  render(<CodeQuitGuard />);
  ask();
  await choose("Save all");
  expect(screen.getByRole("alert")).toHaveTextContent("Changed on disk");
  await choose("Save all");
  expect(save).toHaveBeenCalledTimes(1);
  expect(session.find("shared.ts")?.text).toBe("branch edit");
  await choose("Cancel");
  expect(invoke).toHaveBeenLastCalledWith("code_quit_guard", { action: "cancel", request: 7 });
  expect(pendingCodeChanges()).toHaveLength(1);
});

it("restores a staged discard if the shell refuses, then discards without writing on retry", async () => {
  const session = await edit("main", "draft.ts");
  render(<CodeQuitGuard />);
  ask();
  invoke.mockRejectedValueOnce(new Error("Window is busy"));
  await choose("Discard");
  expect(screen.getByRole("alert")).toHaveTextContent("Window is busy");
  expect(session.find("draft.ts")?.text).toBe("main edit");
  await choose("Discard");
  confirmed();
  expect(save).not.toHaveBeenCalled();
  expect(pendingCodeChanges()).toHaveLength(0);
});

it("will not silently discard an edit that arrived after the dialog opened", async () => {
  const session = await edit("main", "draft.ts");
  render(<CodeQuitGuard />);
  ask();
  session.update("draft.ts", { text: "later" });
  await choose("Discard");
  expect(screen.getByRole("alert")).toHaveTextContent("changed");
  expect(session.find("draft.ts")?.text).toBe("later");
  expect(invoke).not.toHaveBeenCalledWith("code_quit_guard", { action: "confirm", request: 7 });
});

function lifecycle(type: "install" | "release" | "reconnect", id: number) {
  act(() => { window.dispatchEvent(new CustomEvent("orbyn:code-" + type, { detail: id })); });
}

it("checks at installation time and refuses an update after a late edit", async () => {
  render(<CodeQuitGuard />);
  const session = await edit("detached", "draft.ts");
  lifecycle("install", 21);
  expect(invoke).toHaveBeenLastCalledWith("code_quit_guard", { action: "block", request: 21 });
  expect(session.find("draft.ts")?.text).toBe("detached edit");
  expect(screen.queryByRole("dialog")).toBeNull();
  expect(save).not.toHaveBeenCalled();
});

it("holds an installation modal until that installer releases the document", () => {
  render(<CodeQuitGuard />);
  lifecycle("install", 22);
  expect(invoke).toHaveBeenLastCalledWith("code_quit_guard", { action: "install", request: 22 });
  lifecycle("release", 21);
  expect(screen.getByRole("dialog", { name: "Installing update" })).toBeVisible();
  lifecycle("release", 22);
  expect(screen.queryByRole("dialog")).toBeNull();
});

it("reconnects a clean window without a destructive confirmation", () => {
  render(<CodeQuitGuard />);
  lifecycle("reconnect", 23);
  expect(invoke).toHaveBeenLastCalledWith("code_quit_guard", { action: "resume", request: 23 });
  expect(screen.queryByRole("button", { name: "Discard edits and reconnect" })).toBeNull();
});

it("preserves memory-only changes across a service crash and a refused reconnect", async () => {
  const session = await edit("branch", ".env");
  render(<CodeQuitGuard />);
  lifecycle("reconnect", 24);
  expect(invoke).not.toHaveBeenCalledWith("code_quit_guard", { action: "resume", request: 24 });
  expect(screen.getByLabelText("Unsaved text in .env")).toHaveValue("branch edit");
  await choose("Stay here");
  expect(session.find(".env")?.text).toBe("branch edit");
  session.update(".env", { text: "edited after crash" });
  await choose("Review and reconnect");
  expect(screen.getByLabelText("Unsaved text in .env")).toHaveValue("edited after crash");
  invoke.mockRejectedValueOnce(new Error("stale reconnect request"));
  await choose("Discard edits and reconnect");
  expect(screen.getByRole("alert")).toHaveTextContent("Couldn’t reconnect");
  expect(session.find(".env")?.text).toBe("edited after crash");
  expect(save).not.toHaveBeenCalled();
  expect(JSON.stringify(invoke.mock.calls)).not.toContain("edited after crash");
  lifecycle("reconnect", 25);
  await choose("Discard edits and reconnect");
  expect(invoke).toHaveBeenLastCalledWith("code_quit_guard", { action: "resume", request: 25 });
  expect(pendingCodeChanges()).toHaveLength(0);
});

it("offers Copy drafts, Download drafts, and Reconnect & reapply drafts without forcing discard", async () => {
  const writeText = vi.fn(async (_text: string) => undefined);
  Object.defineProperty(navigator, "clipboard", { configurable: true, value: { writeText } });
  const blobs: Blob[] = [];
  const createObjectURL = vi.spyOn(URL, "createObjectURL").mockImplementation((value) => {
    blobs.push(value as Blob);
    return "blob:orbyn-drafts";
  });
  const revokeObjectURL = vi.spyOn(URL, "revokeObjectURL").mockImplementation(() => undefined);
  const anchorClick = vi.spyOn(HTMLAnchorElement.prototype, "click").mockImplementation(() => undefined);

  const envSession = await edit("branch", ".env");
  await envSession.open("src/app.ts", true);
  envSession.update("src/app.ts", { text: "app edit" });

  render(<CodeQuitGuard />);
  lifecycle("reconnect", 30);

  // Copy drafts copies every open unsaved buffer.
  await choose("Copy drafts");
  expect(writeText).toHaveBeenCalledTimes(1);
  const copied = writeText.mock.calls[0]?.[0];
  expect(copied).toContain(".env");
  expect(copied).toContain("branch edit");
  expect(copied).toContain("src/app.ts");
  expect(copied).toContain("app edit");
  expect(screen.getByRole("status")).toHaveTextContent("Drafts copied");

  // Download drafts creates a text blob download and defers object URL revocation.
  const setTimeoutSpy = vi.spyOn(window, "setTimeout");
  await choose("Download drafts");
  expect(createObjectURL).toHaveBeenCalledTimes(1);
  expect(anchorClick).toHaveBeenCalledTimes(1);
  expect(revokeObjectURL).not.toHaveBeenCalled();
  const revokeCall = setTimeoutSpy.mock.calls.find(([, delay]) => delay === 1000);
  expect(revokeCall).toBeDefined();
  (revokeCall![0] as () => void)();
  expect(revokeObjectURL).toHaveBeenCalledWith("blob:orbyn-drafts");
  expect(blobs[0]?.type).toContain("text/plain");
  expect(screen.getByRole("status")).toHaveTextContent("Drafts downloaded");
  setTimeoutSpy.mockRestore();

  // If resume fails during reapply, staged handoff is rolled back immediately and memory stays intact.
  invoke.mockRejectedValueOnce(new Error("service starting"));
  await choose("Reconnect & reapply drafts");
  expect(screen.getByRole("alert")).toHaveTextContent("Couldn’t reconnect");
  expect(sessionStorage.getItem("orbyn:code-reconnect-drafts:v1")).toBeNull();
  expect(envSession.find(".env")?.text).toBe("branch edit");

  // Succeeding Reconnect & reapply drafts resumes without sending file text over IPC,
  // keeps controls disabled while reload is pending so a second click cannot wipe staged drafts,
  // and re-applies both normal and protected drafts cleanly when the new session restores.
  await choose("Reconnect & reapply drafts");
  expect(invoke).toHaveBeenLastCalledWith("code_quit_guard", { action: "resume", request: 30 });
  expect(screen.getByRole("button", { name: "Reconnect & reapply drafts" })).toBeDisabled();
  expect(screen.getByRole("button", { name: "Discard edits and reconnect" })).toBeDisabled();
  expect(JSON.stringify(invoke.mock.calls)).not.toContain("branch edit");
  expect(JSON.stringify(invoke.mock.calls)).not.toContain("app edit");

  // Simulate webview reload on new daemon port where src/app.ts changed on disk and .env did not.
  const root = envSession.root;
  evictSession(root);
  read.mockImplementation(async (path: string) =>
    path === "src/app.ts" ? file(path, "disk newer", "disk-v2") : file(path, "disk", "original"),
  );
  const reopened = sessionFor(root);
  await reopened.restore();
  expect(reopened.find(".env")?.text).toBe("branch edit");
  expect(reopened.find("src/app.ts")).toMatchObject({ text: "app edit", conflict: { revision: "disk-v2" } });
  // One-shot reconnect handoff was consumed and removed immediately.
  expect(sessionStorage.getItem("orbyn:code-reconnect-drafts:v1")).toBeNull();

  createObjectURL.mockRestore();
  revokeObjectURL.mockRestore();
  anchorClick.mockRestore();
});

it("gives reconnect precedence over an open quit modal and prevents a superseded quit failure from resurrecting", async () => {
  await edit("main", "draft.ts");
  let rejectSave!: (reason: Error) => void;
  save.mockImplementationOnce(() => new Promise((_, reject) => { rejectSave = reject; }));
  render(<CodeQuitGuard />);
  ask();
  expect(screen.getByRole("dialog", { name: "Save changes before quitting?" })).toBeVisible();

  // Start saving from quit modal, then reconnect arrives while save is in flight.
  fireEvent.click(screen.getByRole("button", { name: "Save all" }));
  lifecycle("reconnect", 41);
  expect(invoke).toHaveBeenCalledWith("code_quit_guard", { action: "cancel", request: 7 });
  expect(screen.queryByRole("dialog", { name: "Save changes before quitting?" })).toBeNull();
  expect(screen.getByRole("dialog", { name: "Keep your edits before reconnecting" })).toBeVisible();
  expect(screen.getByRole("button", { name: "Reconnect & reapply drafts" })).toBeVisible();

  // Late failure from the superseded quit save must NOT resurrect the quit modal.
  await act(async () => {
    rejectSave(new Error("daemon died"));
    await Promise.resolve();
  });
  expect(screen.queryByRole("dialog", { name: "Save changes before quitting?" })).toBeNull();
  expect(screen.getByRole("dialog", { name: "Keep your edits before reconnecting" })).toBeVisible();
});

it("protects external FileViewer/FileEditor dirty buffers across quit, rollback, and update install", async () => {
  let draftText = "# unsaved markdown";
  const saveExternal = vi.fn(async () => {
    unregisterDirtyBuffer("viewer:t1:README.md");
    return true;
  });
  const discardExternal = vi.fn(() => {
    draftText = "# saved markdown";
    unregisterDirtyBuffer("viewer:t1:README.md");
  });
  const restoreExternal = vi.fn((snapshot: { text: string; saved: string; revision: string | null }) => {
    draftText = snapshot.text;
    registerDirtyBuffer({
      id: "viewer:t1:README.md",
      source: "file-viewer",
      projectId: "p1",
      path: "README.md",
      text: snapshot.text,
      saved: snapshot.saved,
      revision: snapshot.revision,
      saving: false,
      save: saveExternal,
      discard: discardExternal,
      restore: restoreExternal,
    });
  });
  registerDirtyBuffer({
    id: "viewer:t1:README.md",
    source: "file-viewer",
    projectId: "p1",
    path: "README.md",
    text: draftText,
    saved: "# saved markdown",
    revision: "r1",
    saving: false,
    save: saveExternal,
    discard: discardExternal,
    restore: restoreExternal,
  });

  render(<CodeQuitGuard />);

  // Update install is blocked when an external FileViewer draft is dirty.
  lifecycle("install", 51);
  expect(invoke).toHaveBeenCalledWith("code_quit_guard", { action: "block", request: 51 });

  // Quit modal shows the external buffer and rolls back discard if native IPC fails.
  ask();
  expect(screen.getByRole("dialog", { name: "Save changes before quitting?" })).toBeVisible();
  expect(screen.getByText("README.md")).toBeVisible();
  invoke.mockRejectedValueOnce(new Error("ipc busy"));
  await choose("Discard");
  expect(discardExternal).toHaveBeenCalledTimes(1);
  expect(restoreExternal).toHaveBeenCalledTimes(1);
  expect(draftText).toBe("# unsaved markdown");

  // Save all saves the external buffer and confirms quit.
  await choose("Save all");
  expect(saveExternal).toHaveBeenCalledTimes(1);
  await waitFor(confirmed);
});

const askReload = (id = 61, force = false) => act(() => {
  window.dispatchEvent(new CustomEvent("orbyn:code-reload", { detail: { id, force } }));
});

it("approves clean reload immediately without showing a guard dialog", async () => {
  render(<CodeQuitGuard />);
  askReload(61, false);
  await waitFor(() => expect(invoke).toHaveBeenCalledWith("resolve_code_reload", { id: 61, approve: true }));
  expect(screen.queryByRole("dialog")).toBeNull();

  askReload(62, true);
  await waitFor(() => expect(invoke).toHaveBeenCalledWith("resolve_code_reload", { id: 62, approve: true }));
  expect(screen.queryByRole("dialog")).toBeNull();
});

it("guards Cmd+R / Cmd+Shift+R reload on dirty drafts with Save & Reload, Discard & Reload, and Cancel", async () => {
  const session = await edit("main", "dirty.ts");
  render(<CodeQuitGuard />);

  // Cancel preserves drafts and notifies Tauri with approve: false.
  askReload(71, false);
  expect(screen.getByRole("dialog", { name: "Save changes before reloading?" })).toBeVisible();
  expect(screen.getByRole("button", { name: "Cancel" })).toHaveFocus();
  expect(screen.getByText("dirty.ts")).toBeVisible();
  await choose("Cancel");
  expect(invoke).toHaveBeenLastCalledWith("resolve_code_reload", { id: 71, approve: false });
  expect(screen.queryByRole("dialog")).toBeNull();
  expect(session.find("dirty.ts")?.text).toBe("main edit");

  // Save failure preserves drafts and refuses to approve reload.
  save.mockRejectedValueOnce(new Error("Disk full"));
  askReload(72, true);
  await choose("Save & Reload");
  expect(screen.getByRole("alert")).toHaveTextContent("Disk full");
  expect(invoke).not.toHaveBeenCalledWith("resolve_code_reload", { id: 72, approve: true });
  expect(session.find("dirty.ts")?.text).toBe("main edit");

  // Retrying Save & Reload saves and approves reload.
  await choose("Save & Reload");
  expect(save).toHaveBeenCalledWith({ path: "dirty.ts", content: "main edit", base_revision: "original" });
  expect(invoke).toHaveBeenLastCalledWith("resolve_code_reload", { id: 72, approve: true });
  expect(pendingCodeChanges()).toHaveLength(0);
});

it("rolls back staged discard if resolve_code_reload fails and allows Discard & Reload on retry", async () => {
  const session = await edit("main", "scratch.ts");
  render(<CodeQuitGuard />);
  askReload(81, false);
  invoke.mockRejectedValueOnce(new Error("Window busy"));
  await choose("Discard & Reload");
  expect(screen.getByRole("alert")).toHaveTextContent("Window busy");
  expect(session.find("scratch.ts")?.text).toBe("main edit");

  await choose("Discard & Reload");
  expect(invoke).toHaveBeenLastCalledWith("resolve_code_reload", { id: 81, approve: true });
  expect(save).not.toHaveBeenCalled();
  expect(pendingCodeChanges()).toHaveLength(0);
});

it("cancels an open reload dialog when reconnect supersedes it", async () => {
  await edit("main", "open.ts");
  render(<CodeQuitGuard />);
  askReload(91, false);
  expect(screen.getByRole("dialog", { name: "Save changes before reloading?" })).toBeVisible();

  lifecycle("reconnect", 92);
  expect(invoke).toHaveBeenCalledWith("resolve_code_reload", { id: 91, approve: false });
  expect(screen.queryByRole("dialog", { name: "Save changes before reloading?" })).toBeNull();
  expect(screen.getByRole("dialog", { name: "Keep your edits before reconnecting" })).toBeVisible();
});

it("ignores duplicate clean reload for the same in-flight nonce and rejects reload during install or reconnect", async () => {
  let finishClean!: () => void;
  invoke.mockImplementation((command: string, args?: { id?: number; approve?: boolean }) => {
    if (command === "resolve_code_reload" && args?.id === 101 && args?.approve === true) {
      return new Promise<void>((resolve) => { finishClean = resolve; });
    }
    return Promise.resolve(undefined);
  });

  render(<CodeQuitGuard />);
  askReload(101, false);
  askReload(101, true);
  expect(invoke).toHaveBeenCalledWith("resolve_code_reload", { id: 101, approve: true });
  expect(invoke).not.toHaveBeenCalledWith("resolve_code_reload", { id: 101, approve: false });

  await act(async () => {
    finishClean();
    await Promise.resolve();
  });

  // Active update install rejects a stale reload event without closing the install modal.
  lifecycle("install", 102);
  askReload(103, false);
  expect(invoke).toHaveBeenCalledWith("resolve_code_reload", { id: 103, approve: false });
  expect(screen.getByRole("dialog", { name: "Installing update" })).toBeVisible();
  lifecycle("release", 102);

  // Active reconnect rejects reload without disturbing reconnect recovery.
  await edit("main", "reconnect.ts");
  lifecycle("reconnect", 104);
  askReload(105, true);
  expect(invoke).toHaveBeenCalledWith("resolve_code_reload", { id: 105, approve: false });
  expect(screen.getByRole("dialog", { name: "Keep your edits before reconnecting" })).toBeVisible();
});

it("does not approve reload if reconnect supersedes an in-flight Save & Reload", async () => {
  await edit("main", "slow.ts");
  let finishSave!: (result: ReturnType<typeof file>) => void;
  save.mockImplementationOnce(() => new Promise((resolve) => { finishSave = resolve; }));

  render(<CodeQuitGuard />);
  askReload(111, false);
  expect(screen.getByRole("dialog", { name: "Save changes before reloading?" })).toBeVisible();

  fireEvent.click(screen.getByRole("button", { name: "Save & Reload" }));
  lifecycle("reconnect", 112);
  expect(invoke).toHaveBeenCalledWith("resolve_code_reload", { id: 111, approve: false });

  await act(async () => {
    finishSave(file("slow.ts", "main edit", "saved"));
    await Promise.resolve();
  });
  expect(invoke).not.toHaveBeenCalledWith("resolve_code_reload", { id: 111, approve: true });
  expect(screen.getByRole("dialog", { name: "Keep your edits before reconnecting" })).toBeVisible();
});

it("does not confirm quit if reconnect supersedes an in-flight Save all", async () => {
  await edit("main", "slow-quit.ts");
  let finishSave!: (result: ReturnType<typeof file>) => void;
  save.mockImplementationOnce(() => new Promise((resolve) => { finishSave = resolve; }));

  render(<CodeQuitGuard />);
  ask();
  expect(screen.getByRole("dialog", { name: "Save changes before quitting?" })).toBeVisible();

  fireEvent.click(screen.getByRole("button", { name: "Save all" }));
  lifecycle("reconnect", 122);
  expect(invoke).toHaveBeenCalledWith("code_quit_guard", { action: "cancel", request: 7 });

  await act(async () => {
    finishSave(file("slow-quit.ts", "main edit", "saved"));
    await Promise.resolve();
  });
  expect(invoke).not.toHaveBeenCalledWith("code_quit_guard", { action: "confirm", request: 7 });
  expect(screen.getByRole("dialog", { name: "Keep your edits before reconnecting" })).toBeVisible();
});

it("preserves unopened oversized drafts across a second reconnect and failed resume undo until their own 5-min expiry", async () => {
  const t0 = 1_700_000_000_000;
  vi.useFakeTimers({ toFake: ["Date"] });
  const oversized = "x".repeat(131_073);

  const stageAndRestoreA = async (tag: string, req1: number, req2: number, failResume: boolean) => {
    vi.setSystemTime(t0);
    const sA = await edit(`${tag}-a`, "a.ts");
    const sB = await edit(`${tag}-b`, "huge.txt");
    sB.update("huge.txt", { text: oversized });
    const [rA, rB] = [sA.root, sB.root];
    const v1 = render(<CodeQuitGuard />);
    lifecycle("reconnect", req1);
    await choose("Reconnect & reapply drafts");
    v1.unmount();
    evictSession(rA);
    evictSession(rB);

    vi.setSystemTime(t0 + 60_000);
    const reopenedA = sessionFor(rA);
    await reopenedA.restore();
    expect(reopenedA.find("a.ts")?.text).toBe(`${tag}-a edit`);
    reopenedA.update("a.ts", { text: `${tag} updated` });

    vi.setSystemTime(t0 + 120_000);
    const v2 = render(<CodeQuitGuard />);
    lifecycle("reconnect", req2);
    if (failResume) {
      invoke.mockRejectedValueOnce(new Error("service starting"));
      await choose("Reconnect & reapply drafts");
      expect(screen.getByRole("alert")).toHaveTextContent("Couldn’t reconnect");
    }
    await choose("Reconnect & reapply drafts");
    expect(invoke).toHaveBeenLastCalledWith("code_quit_guard", { action: "resume", request: req2 });
    v2.unmount();
    evictSession(rA);
    return { rA, rB };
  };

  // At t0 + TTL (exact 5-min boundary for B), B still restores its oversized draft after failed resume + retry.
  const first = await stageAndRestoreA("one", 201, 202, true);
  vi.setSystemTime(t0 + RECONNECT_DRAFT_TTL_MS);
  const a1 = sessionFor(first.rA);
  await a1.restore();
  expect(a1.find("a.ts")?.text).toBe("one updated");
  const b1 = sessionFor(first.rB);
  await b1.restore();
  expect(b1.find("huge.txt")?.text).toBe(oversized);
  evictSession(first.rA);
  evictSession(first.rB);

  // Past t0 + TTL + 1, B expires cleanly while A (re-staged at t0 + 120_000) still restores.
  const second = await stageAndRestoreA("two", 203, 204, false);
  vi.setSystemTime(t0 + RECONNECT_DRAFT_TTL_MS + 1);
  const b2 = sessionFor(second.rB);
  await b2.restore();
  expect(b2.find("huge.txt")?.text).not.toBe(oversized);
  const a2 = sessionFor(second.rA);
  await a2.restore();
  expect(a2.find("a.ts")?.text).toBe("two updated");
  evictSession(second.rA);
  evictSession(second.rB);
});

it("preserves unopened staged drafts across save-on-exit and clears only explicitly discarded roots", async () => {
  const t0 = 1_700_000_000_000;
  vi.useFakeTimers({ toFake: ["Date"] });
  vi.setSystemTime(t0);

  const sA = await edit("save-a", "a.ts");
  const sB = await edit("save-b", "b.ts");
  const sC = await edit("drop-c", "c.ts");
  const [rA, rB, rC] = [sA.root, sB.root, sC.root];
  const view = render(<CodeQuitGuard />);
  lifecycle("reconnect", 210);
  await choose("Reconnect & reapply drafts");
  view.unmount();
  evictSession(rA);
  evictSession(rB);
  evictSession(rC);

  // Reopen A and save-on-exit; unopened B and C remain staged.
  vi.setSystemTime(t0 + 30_000);
  await sessionFor(rA).restore();
  const quitView = render(<CodeQuitGuard />);
  ask();
  await choose("Save all");
  confirmed();
  expect(save).toHaveBeenCalledWith({ path: "a.ts", content: "save-a edit", base_revision: "original" });
  quitView.unmount();

  // Reopen C and exercise UI discard (rejected invoke rollback + retry), while B stays unopened.
  const restoredC = sessionFor(rC);
  await restoredC.restore();
  const discardView = render(<CodeQuitGuard />);
  lifecycle("reconnect", 211);
  invoke.mockRejectedValueOnce(new Error("Window busy"));
  await choose("Discard edits and reconnect");
  expect(screen.getByRole("alert")).toHaveTextContent("Couldn’t reconnect");
  expect(restoredC.find("c.ts")?.text).toBe("drop-c edit");
  await choose("Discard edits and reconnect");
  expect(invoke).toHaveBeenLastCalledWith("code_quit_guard", { action: "resume", request: 211 });
  expect(pendingCodeChanges()).toHaveLength(0);
  discardView.unmount();

  // Unopened B remains restorable before expiry.
  const restoredB = sessionFor(rB);
  await restoredB.restore();
  expect(restoredB.find("b.ts")?.text).toBe("save-b edit");
  evictSession(rA);
  evictSession(rB);
  evictSession(rC);
});
