import { act, cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import { pendingCodeChanges, sessionFor } from "../../../features/ide/codeSession";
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
