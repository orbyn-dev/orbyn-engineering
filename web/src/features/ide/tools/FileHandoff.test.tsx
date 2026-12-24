import { act, cleanup, fireEvent, render, renderHook, screen, waitFor } from "@testing-library/react";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import { api } from "../../../api/client";
import * as personKey from "../../../api/personKey";
import type { Thread } from "../../../api/types";
import type { ExplorerWorktree } from "../../../generated/ExplorerWorktree";
import { useComposerChips } from "../../../product/state/composerChipStore";
import { useWorkspace } from "../../../product/state/workspace";
import { reposApi } from "../../repos";
import { IdeModeSwitch } from "../IdeModeSwitch";
import { useIdeMode } from "../ideModeStore";
import { sessionFor } from "../session/codeSession";
import { ExplorerTool } from "./CodeTools";
import { activeChatDropHint, offerToChat, useChatDropOffer } from "./chatDrop";
import { matchingChat, sendSelectionToThread, useFileHandoff } from "./useFileHandoff";

const mocks = vi.hoisted(() => ({ codeRoots: vi.fn(), tree: vi.fn(), fileAction: vi.fn() }));
vi.mock("../api", () => ({ checkoutApi: () => mocks, codeRoots: mocks.codeRoots, ideApi: {} }));
const root = { projectId: "atlas", worktreeId: "main", revision: "rev" };
const row: ExplorerWorktree = {
  id: "main", checkout_revision: "rev", path: "/atlas", is_main: true, is_subfolder: false,
  name: "Atlas", branch: "main", detached: false, head: "abc", read_only: false, read_only_reason: null,
  dirty: null, threads: [{ id: "t", title: "Current", running: false }],
};
const thread = { id: "t", project_id: "atlas", cwd: "/atlas" } as Thread;
const session = sessionFor(root);

beforeEach(() => {
  vi.resetAllMocks();
  mocks.tree.mockResolvedValue({ entries: [{ path: "a.ts", name: "a.ts", kind: "file" }] });
  mocks.codeRoots.mockResolvedValue({ project_id: root.projectId, worktrees: [row] });
  window.location.hash = "#/threads/t";
  useWorkspace.setState({ threads: { t: thread } });
  useIdeMode.setState({ status: null, localMode: "ide", busy: false });
  session.store.setState({ error: "" });
});

afterEach(() => {
  cleanup();
  vi.restoreAllMocks();
  window.location.hash = "";
  useWorkspace.setState({ threads: {} });
  useComposerChips.setState({ chips: {} });
  useIdeMode.setState({ localMode: "ade" });
});

function Host() {
  const files = useFileHandoff(session, row);
  return <><IdeModeSwitch /><ExplorerTool files={files} session={session} locked={false} reveal={() => {}} /></>;
}

it("requires this thread's exact root, membership, identity and revision", () => {
  expect(matchingChat(root, row)).toBe("t");
  expect(matchingChat(root, { ...row, threads: [] })).toBeUndefined();
  expect(matchingChat(root, { ...row, path: "/atlas/nested" })).toBeUndefined();
  expect(matchingChat(root, { ...row, id: "neighbor" })).toBeUndefined();
  expect(matchingChat(root, { ...row, checkout_revision: "new" })).toBeUndefined();
  expect(matchingChat({ ...root, projectId: "other" }, row)).toBeUndefined();
  window.location.hash = "#/new/atlas";
  expect(matchingChat(root, row)).toBeUndefined();
});

it("does not hand off a selection or launch an editor when the checkout changes during verification", async () => {
  const launch = vi.spyOn(api, "openInEditor").mockResolvedValue(undefined);
  vi.spyOn(api, "editors").mockResolvedValue([{ id: "code", name: "Code", file_manager: false, launch_style: "path" }]);
  mocks.codeRoots.mockResolvedValue({ project_id: "atlas", worktrees: [{ ...row, checkout_revision: "other" }] });
  const { result } = renderHook(() => useFileHandoff(session, row));
  await act(async () => { result.current.attach("a.ts", { line: 1, end: 2, text: "selection" }); });
  expect(session.store.getState().error).toContain("this checkout");
  await act(async () => { result.current.outside("a.ts"); });
  expect(launch).not.toHaveBeenCalled();
  expect(useComposerChips.getState().chips).toEqual({});
  expect(useIdeMode.getState().localMode).toBe("ide");
});

it("offers the file through the keyboard menu and drops only its own drag on Chat", async () => {
  render(<Host />);
  const file = await screen.findByRole("button", { name: "a.ts" });
  fireEvent.keyDown(file, { key: "F10", shiftKey: true });
  expect(screen.getByRole("menuitem", { name: "Open in an outside editor" })).toBeEnabled();
  expect(screen.getByRole("menuitem", { name: "Add to Chat" })).toBeEnabled();
  fireEvent.keyDown(screen.getByRole("menu"), { key: "Escape" });
  const values = new Map<string, string>();
  const dataTransfer = {
    get types() { return [...values.keys()]; },
    setData(type: string, data: string) { values.set(type, data); },
    getData(type: string) { return values.get(type) ?? ""; },
  };
  fireEvent.dragStart(file, { dataTransfer });
  const chat = screen.getByRole("button", { name: "Chat" });
  fireEvent.drop(chat, { dataTransfer: { ...dataTransfer, getData: () => "foreign" } });
  expect(mocks.codeRoots).not.toHaveBeenCalled();
  expect(fireEvent.dragOver(chat, { dataTransfer })).toBe(false);
  fireEvent.drop(chat, { dataTransfer });
  await waitFor(() => expect(useIdeMode.getState().localMode).toBe("ade"));
  expect(useComposerChips.getState().chips.t).toMatchObject([{ kind: "file", path: "a.ts", excerpt: null }]);
  expect(mocks.fileAction).not.toHaveBeenCalled();
});

const managed = { ...row, id: "owned", path: "/tasks/t/client", is_main: false, threads: [] };
const child = { repo_id: "web", name: "client", branch: "topic", trusted: true, added: 0, deleted: 0 };
const folder = { root: "/tasks/t", branch: "topic", max_per_thread: 8, repos: [child] };

it.each(["atlas", "web"])("checks the owner of managed repository %s again before attaching its file", async repoId => {
  const owned = sessionFor({ ...root, worktreeId: managed.id, ...(repoId === "atlas" ? {} : { repoId }) });
  useWorkspace.setState({ threads: { t: { ...thread, cwd: folder.root, active_run: {} as NonNullable<Thread["active_run"]> } } });
  mocks.codeRoots.mockResolvedValue({ project_id: root.projectId, worktrees: [managed] });
  const read = vi.spyOn(reposApi(), "taskFolder").mockResolvedValue({ ...folder, repos: [{ ...child, repo_id: repoId }] });
  const { result } = renderHook(() => useFileHandoff(owned, managed));
  await waitFor(() => expect(result.current.target).toBe("t"));
  expect(result.current.running).toBe(true);
  await act(async () => { result.current.attach("a.ts"); });
  expect(read).toHaveBeenCalledTimes(2);
  const chip = useComposerChips.getState().chips.t?.[0];
  expect(chip).toMatchObject({ kind: "file", path: "a.ts", repoName: "client" });
  expect(chip?.kind === "file" && chip.repoId).toBe(repoId === "atlas" ? undefined : repoId);
});

it("refuses a managed selection after trust is withdrawn or a sibling replaces its folder", async () => {
  const owned = sessionFor({ ...root, worktreeId: managed.id, repoId: "web" });
  useWorkspace.setState({ threads: { t: { ...thread, cwd: folder.root } } });
  mocks.codeRoots.mockResolvedValue({ project_id: root.projectId, worktrees: [managed] });
  const read = vi.spyOn(reposApi(), "taskFolder").mockResolvedValue(folder);
  const { result } = renderHook(() => useFileHandoff(owned, managed));
  await waitFor(() => expect(result.current.target).toBe("t"));
  for (const repo of [{ ...child, trusted: false }, { ...child, name: "other" }, { ...child, repo_id: "other" }]) {
    read.mockResolvedValueOnce({ ...folder, repos: [repo] });
    await act(async () => { result.current.attach("a.ts", { line: 1, end: 1, text: "private" }); });
    expect(owned.store.getState().error).toContain("this checkout");
  }
  expect(useComposerChips.getState().chips).toEqual({});
  expect(useIdeMode.getState().localMode).toBe("ide");
});

it("allows Chat and outside-editor handoff on a secondary-repo main checkout", async () => {
  const secondaryRoot = { ...root, repoId: "web", worktreeId: "web-main" };
  const secondaryRow: ExplorerWorktree = { ...row, id: "web-main", path: "/web", is_main: true, threads: [] };
  const secondarySession = sessionFor(secondaryRoot);
  mocks.codeRoots.mockResolvedValue({ project_id: "atlas", worktrees: [secondaryRow] });
  expect(matchingChat(secondaryRoot, secondaryRow)).toBe("t");

  const { result } = renderHook(() => useFileHandoff(secondarySession, secondaryRow));
  expect(result.current.target).toBe("t");
  expect(result.current.canOpenOutside).toBe(true);
  await act(async () => {
    await result.current.sendSelectionToChat("src/index.ts", { line: 4, end: 8, text: "export const x = 1;" });
  });
  expect(useComposerChips.getState().chips.t?.[0]).toMatchObject({
    kind: "file",
    path: "src/index.ts",
    repoId: "web",
    line: 4,
    endLine: 8,
    excerpt: "export const x = 1;",
  });
});

it("updates matchingChat target live when window hash switches threads", async () => {
  const t2 = { id: "t2", project_id: "atlas", cwd: "/atlas" } as Thread;
  const bothRow: ExplorerWorktree = {
    ...row,
    threads: [
      { id: "t", title: "First", running: false },
      { id: "t2", title: "Second", running: false },
    ],
  };
  useWorkspace.setState({ threads: { t: thread, t2 } });
  const { result } = renderHook(() => useFileHandoff(session, bothRow));
  expect(result.current.target).toBe("t");

  act(() => {
    window.location.hash = "#/threads/t2";
    window.dispatchEvent(new HashChangeEvent("hashchange"));
  });
  await waitFor(() => expect(result.current.target).toBe("t2"));
});

it("opens outside editor and reveals in Finder/Explorer via checkout open-outside route with no Chat thread open", async () => {
  window.location.hash = "#/projects/atlas";
  const calls: { url: string; body: unknown }[] = [];
  vi.stubGlobal(
    "fetch",
    vi.fn(async (input: string, init?: RequestInit) => {
      calls.push({ url: String(input), body: init?.body ? JSON.parse(String(init.body)) : undefined });
      return new Response(null, { status: 202 });
    }),
  );
  vi.spyOn(api, "editors").mockResolvedValue([
    { id: "vscode", name: "VS Code", file_manager: false, launch_style: "goto" },
    { id: "finder", name: "Finder", file_manager: true, launch_style: "reveal" },
  ]);
  const { result } = renderHook(() => useFileHandoff(session, row));
  expect(result.current.target).toBeUndefined();
  expect(result.current.canOpenOutside).toBe(true);

  await act(async () => {
    await result.current.outside("a.ts", { line: 12, column: 3 });
  });
  await act(async () => {
    await result.current.reveal("a.ts");
  });

  expect(calls).toHaveLength(2);
  expect(calls[0]!.url).toContain("/api/projects/atlas/worktrees/main/files/open-outside?checkout_revision=rev");
  expect(calls[0]!.body).toEqual({ path: "a.ts", editor: "vscode", line: 12, column: 3 });
  expect(calls[1]!.url).toContain("/api/projects/atlas/worktrees/main/files/open-outside?checkout_revision=rev");
  expect(calls[1]!.body).toEqual({ path: "a.ts", reveal: true });
});

it("disables open-outside and reveal in plain browser sessions without a person key", async () => {
  vi.spyOn(personKey, "canSendPersonKey").mockReturnValue(false);
  const fetchSpy = vi.fn();
  vi.stubGlobal("fetch", fetchSpy);
  const { result } = renderHook(() => useFileHandoff(session, row));
  expect(result.current.canOpenOutside).toBe(false);

  await act(async () => {
    await result.current.outside("a.ts");
  });
  expect(fetchSpy).not.toHaveBeenCalled();
  expect(session.store.getState().error).toContain("desktop app");

  await act(async () => {
    await result.current.reveal("a.ts");
  });
  expect(fetchSpy).not.toHaveBeenCalled();
});

it("exposes reactive chat drop hints and standalone sendSelectionToThread helper", () => {
  const { result } = renderHook(() => useChatDropOffer());
  expect(result.current).toEqual({ active: false, label: "" });
  expect(activeChatDropHint()).toEqual({ active: false, label: "" });

  let stop!: () => void;
  act(() => {
    stop = offerToChat("tok-1", () => true, () => undefined, "Drop on Chat to attach src/app.ts");
  });
  expect(result.current).toEqual({ active: true, label: "Drop on Chat to attach src/app.ts" });
  expect(activeChatDropHint()).toEqual({ active: true, label: "Drop on Chat to attach src/app.ts" });

  act(() => stop());
  expect(result.current).toEqual({ active: false, label: "" });

  sendSelectionToThread("t", {
    path: "src/app.ts",
    selection: { line: 2, end: 5, text: "hello" },
    switchToChat: false,
  });
  expect(useComposerChips.getState().chips.t?.[0]).toMatchObject({
    kind: "file",
    path: "src/app.ts",
    line: 2,
    endLine: 5,
    excerpt: "hello",
  });
});
