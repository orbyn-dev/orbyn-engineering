import { act, cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import { pendingCodeChanges, sessionFor } from "../../../features/ide/session/codeSession";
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
  cleanup();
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
