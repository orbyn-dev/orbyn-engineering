import { act, render } from "@testing-library/react";
import { EditorView } from "@codemirror/view";
import { undo } from "@codemirror/commands";
import { afterEach, expect, it, vi } from "vitest";
import type { FileContent } from "../../../api/types";
import { CodeEditor } from "../CodeEditor";
import { previousView, saveView } from "./codeRecovery";
import { hasUnsavedCode, pendingCodeChanges, prepareCodeExit, rootKey, sessionFor } from "./codeSession";

const api = vi.hoisted(() => ({ read: vi.fn(), save: vi.fn() }));
vi.mock("../api", () => ({ checkoutApi: () => api }));
const file = (path: string): FileContent => ({
  path, content: "base", revision: "v1", read_only: false, size: 4, max_bytes: 1024, binary: false, truncated: false,
});
afterEach(() => { sessionStorage.clear(); vi.resetAllMocks(); });

it("renders the active editor before slow inactive reads, preserving dirty text, undo, tab order and terminal choices", async () => {
  const root = { projectId: "restore20", worktreeId: "main", revision: "r1" };
  const id = rootKey(root);
  const docs = Array.from({ length: 20 }, (_, i) => ({
    file: file("doc-" + i + ".txt"), text: i === 0 ? "unsaved draft" : "base", pinned: true,
  }));
  const active = docs[19]!.file.path;
  expect(saveView(id, { docs, active, second: null, terminal: true, width: 252, tool: "Search" }, new Map())).toBe(true);
  expect(previousView(id)?.tabs).toHaveLength(20);
  let finish!: (value: FileContent) => void;
  const slow = docs[0]!.file.path;
  api.read.mockImplementation(async (path: string) => path === slow
    ? new Promise<FileContent>((resolve) => { finish = resolve; }) : file(path));
  const session = sessionFor(root);
  const recovery = session.restore();
  await vi.waitFor(() => expect(finish).toBeDefined());
  expect(api.read.mock.calls.map(([path]) => path)).toEqual([active, ...docs.slice(0, -1).map(doc => doc.file.path)]);
  expect(session.store.getState()).toMatchObject({ active, terminal: true, tool: "Search" });
  const pending = pendingCodeChanges();
  expect(hasUnsavedCode()).toBe(true);
  expect(pending.map(({ doc }) => [doc.file.path, doc.text])).toEqual([[slow, "unsaved draft"]]);
  const event = new Event("beforeunload", { cancelable: true });
  window.dispatchEvent(event);
  expect(event.defaultPrevented).toBe(true);
  await expect(prepareCodeExit(pending, false)).rejects.toThrow(/restoring/);
  await expect(prepareCodeExit(pending, true)).rejects.toThrow(/restoring/);
  expect(api.save).not.toHaveBeenCalled();
  const mount = () => render(<CodeEditor session={session} doc={session.find(active)!} locked={false} onFocus={vi.fn()} />);
  const view = mount();
  const editor = EditorView.findFromDOM(view.container.querySelector(".cm-content")!)!;
  act(() => editor.dispatch({ changes: { from: 4, insert: " edited" } }));
  expect(session.find(active)?.text).toBe("base edited");
  const pendingOpen = session.open(slow);
  await session.open(active);
  session.store.setState({ terminal: false });
  session.persist();
  expect(previousView(id)?.tabs.find(tab => tab.path === slow)?.text).toBe("unsaved draft");
  expect(previousView(id)?.tabs.find(tab => tab.path === active)?.text).toBe("base edited");
  view.unmount();
  finish(file(slow));
  await Promise.all([recovery, pendingOpen]);
  expect(session.store.getState().docs.map(doc => doc.file.path)).toEqual(docs.map(doc => doc.file.path));
  expect(session.store.getState()).toMatchObject({ active, terminal: false });
  expect(session.find(slow)?.text).toBe("unsaved draft");
  expect(pendingCodeChanges().filter(({ doc }) => doc.file.path === slow)).toHaveLength(1);
  await expect(prepareCodeExit(pending, true)).rejects.toThrow(/changed/);
  const reopened = mount();
  const next = EditorView.findFromDOM(reopened.container.querySelector(".cm-content")!)!;
  act(() => { expect(undo(next)).toBe(true); });
  expect(session.find(active)?.text).toBe("base");
  expect(api.save).not.toHaveBeenCalled();
  session.persist();
});
