import { act, render, screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import { fileTabId, useUi } from "../../../product/state/ui";
import { useDraftPreviewScope, previewFiles } from "../../../product/state/navigation/filePreview";
import { useExplorer } from "../../../features/workspace";
import { useEditorSessions } from "../../../features/panels/editor/editorSessions";
import { useWorkspace } from "../../../product/state/workspace";
import { projects } from "../../../../mock/fixtures";
import { setViewportWidth } from "../../../test-support";
import { FilePanelGate } from "../routes";

const open = vi.hoisted(() => vi.fn(async () => undefined));
vi.mock("../../../product/state/navigation/codeNavigation", async (original) => ({
  ...await original<typeof import("../../../product/state/navigation/codeNavigation")>(), openCodeLocation: open,
}));
const path = "src/index.ts";
const tab = (projectId: string, worktreeId: string) => fileTabId({ kind: "explorer", projectId, worktreeId, path });
const primary = (id: string) => ({
  id, name: id, path: "/code/" + id, branch: "main", is_main: true, read_only: false,
  read_only_reason: null, threads: [], head: "abc", detached: false, is_subfolder: false, dirty: null,
});
const a = tab("p-app", "a");
const b = tab("p-site", "b");
const legacy = fileTabId({ kind: "thread", path });
const tabs = [legacy, a, b, tab("p-app", "linked")];
const file = (id: string) => Response.json({ worktree_id: id, path, kind: "text", content: id + "\nline two", size: 10 });
function Draft({ owner, worktree = null }: { owner: string; worktree?: string | null }) {
  useDraftPreviewScope(owner, worktree, "fix");
  return <main>Draft</main>;
}

beforeEach(() => {
  setViewportWidth(1280);
  useExplorer.getState().reset();
  useWorkspace.setState({ projects: { data: projects, error: null, loading: false } });
  useUi.setState({ ideIntegrated: false, panelOpen: true, panelTabOrder: tabs, panelTab: b });
  open.mockClear();
});
afterEach(() => {
  vi.unstubAllGlobals();
  useEditorSessions.setState({ sessions: {} });
});

it("does not guess ownerless, missing, secondary repository, or ambiguous checkout tabs", () => {
  const linked = { ...primary("linked"), is_main: false, path: "/a/fix" };
  const scope = { projectId: "p-app", reuse: "fix" };
  expect(previewFiles(tabs, scope, [linked])).toEqual([tab("p-app", "linked")]);
  expect(previewFiles(tabs, scope, [linked, { ...linked, id: "other", path: "/b/fix" }])).toEqual([]);
  expect(previewFiles(tabs, scope, [{ ...linked, read_only_reason: "missing" }])).toEqual([]);
  expect(previewFiles([legacy, fileTabId({ kind: "explorer", projectId: "p-app", worktreeId: "a", path, repoId: "other" })],
    { ...scope, reuse: null }, [primary("a")])).toEqual([]);
});

it("rejects late file reads after a draft change and leaves hidden buffers dirty", async () => {
  const user = userEvent.setup();
  const session = { key: "dirty", threadId: "thread", cwd: "/code/b", path, line: null, tabs: [b],
    text: "unsaved", saved: "saved", eol: "LF" as const, mixed: false, revision: "abc", saving: false, trouble: null };
  useEditorSessions.getState().put(session);
  let finish!: (response: Response) => void;
  const request = vi.fn(async (input: RequestInfo | URL) => {
    const url = String(input);
    const id = url.includes("/p-app/") ? "a" : "b";
    if (url.includes("/file?")) return id === "b" ? new Promise<Response>((resolve) => { finish = resolve; }) : file(id);
    return Response.json({ project_id: id === "a" ? "p-app" : "p-site", worktrees: [primary(id)], git: true });
  });
  vi.stubGlobal("fetch", request);
  const view = render(<FilePanelGate><Draft owner="p-site" /></FilePanelGate>);
  await waitFor(() => expect(finish).toBeDefined(), { timeout: 5000 });
  view.rerender(<FilePanelGate><Draft owner="p-app" /></FilePanelGate>);
  const box = await screen.findByRole("textbox", { name: "Read src/index.ts" });
  expect(box).toHaveValue("a\nline two");
  await act(async () => finish(file("b")));
  expect(box).toHaveValue("a\nline two");
  expect(screen.getAllByRole("tab")).toHaveLength(1);
  expect(screen.getAllByText("index.ts")).toHaveLength(1);
  expect(screen.getAllByText(/Read-only/)).toHaveLength(1);
  await user.click(box);
  await user.keyboard("{Control>}{End}{/Control}");
  await user.click(screen.getByRole("button", { name: "Open in Code" }));
  expect(open).toHaveBeenCalledWith(expect.objectContaining({
    project_id: "p-app", worktreeId: "a", worktreePath: "/code/a", path, line: 2, switch_to_ide: true,
  }));
  expect(request.mock.calls.every(([url]) => !String(url).includes("/threads"))).toBe(true);
  view.rerender(<FilePanelGate><Draft owner="p-app" worktree="" /></FilePanelGate>);
  expect(screen.queryByRole("complementary", { name: "Files" })).toBeNull();
  expect(useUi.getState().panelTabOrder).toEqual(tabs);
  expect(useEditorSessions.getState().sessions.dirty).toEqual(session);
});

it("waits for the second visit to A even when its old checkout request is still pending", async () => {
  const arrivals: ((response: Response) => void)[] = [];
  const request = vi.fn(async (input: RequestInfo | URL) => {
    const url = String(input);
    if (url.includes("/file?")) return file("a");
    if (url.includes("/p-app/")) return new Promise<Response>((resolve) => arrivals.push(resolve));
    return Response.json({ project_id: "p-site", git: true, worktrees: [] });
  });
  vi.stubGlobal("fetch", request);
  const view = render(<FilePanelGate projectId="p-app">A</FilePanelGate>);
  await waitFor(() => expect(arrivals).toHaveLength(1));
  view.rerender(<FilePanelGate projectId="p-site">B</FilePanelGate>);
  view.rerender(<FilePanelGate projectId="p-app">A</FilePanelGate>);
  await act(async () => arrivals[0]!(Response.json({ project_id: "p-app", git: true, worktrees: [primary("a")] })));
  await waitFor(() => expect(arrivals).toHaveLength(2));
  await act(async () => arrivals[1]!(Response.json({ project_id: "p-app", git: true, worktrees: [] })));
  expect(screen.queryByRole("complementary", { name: "Files" })).toBeNull();
  expect(request.mock.calls.some(([url]) => String(url).includes("/file?"))).toBe(false);
});
