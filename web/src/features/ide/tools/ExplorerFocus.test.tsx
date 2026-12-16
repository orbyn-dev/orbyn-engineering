import { StrictMode } from "react";
import { act, cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import { useStore } from "zustand";
import { CodeEditor } from "../CodeEditor";
import { sessionFor, type CodeSession } from "../session/codeSession";
import { ExplorerTool } from "./CodeTools";
import { useExplorerOpen } from "./useExplorerOpen";

const api = vi.hoisted(() => ({ tree: vi.fn(), read: vi.fn() }));
vi.mock("../api", () => ({ checkoutApi: () => api }));
let id = 0;
let session: CodeSession;
const file = (path: string) => ({ path, content: "original", revision: "base", read_only: false });
const row = (name: string) => screen.getByRole("button", { name });
const editor = (name: string) => screen.findByRole("textbox", { name });
const rects = Object.getOwnPropertyDescriptor(Range.prototype, "getClientRects");

beforeEach(() => {
  // jsdom has no text layout. CodeMirror measures text ranges after focusing.
  if (!rects) Object.defineProperty(Range.prototype, "getClientRects", { configurable: true, value: () => [] });
  vi.resetAllMocks();
  session = sessionFor({ projectId: "focus" + ++id, worktreeId: "main", revision: "rev" });
  api.tree.mockResolvedValue({ truncated: true, total: 4, total_at_least: false, entries: ["a.txt", "b.txt"].map(path => ({ path, name: path, kind: "file" })) });
  api.read.mockImplementation(async (path: string) => file(path));
});
afterEach(() => {
  cleanup();
  if (!rects) Reflect.deleteProperty(Range.prototype, "getClientRects");
});

function Host({ locked = false }: { locked?: boolean }) {
  const { request, openFile } = useExplorerOpen(session);
  const doc = useStore(session.store, s => s.docs.find(d => d.file.path === s.active));
  return <>
    <ExplorerTool session={session} locked={locked} openFile={openFile} reveal={() => {}} />
    {doc && <CodeEditor key={doc.file.path} session={session} doc={doc} locked={locked} focusRequest={request} onFocus={() => {}} />}
  </>;
}

async function mount() {
  const view = render(<Host />);
  await screen.findByRole("button", { name: "a.txt" });
  return view;
}

it("focuses the editable preview on click and refocuses an open file with Enter, keeping double-click pinning", async () => {
  const user = userEvent.setup();
  await mount();
  await user.click(row("a.txt"));
  const input = await editor("a.txt");
  await waitFor(() => expect(input).toHaveFocus());
  expect(input).toHaveAttribute("contenteditable", "true");
  expect(session.find("a.txt")?.pinned).toBe(false);
  row("a.txt").focus();
  await user.keyboard("{Enter}");
  await waitFor(() => expect(input).toHaveFocus());
  fireEvent.doubleClick(row("a.txt"));
  await waitFor(() => expect(session.find("a.txt")?.pinned).toBe(true));
});

it("focuses the surviving read-only preview after Strict Mode repeats mount effects", async () => {
  const user = userEvent.setup();
  render(<StrictMode><Host locked /></StrictMode>);
  const file = await screen.findByRole("button", { name: "a.txt" });
  expect(screen.getByText("2 of 4 shown")).toBeVisible();
  file.focus();
  await user.keyboard("{Enter}");
  const input = await editor("a.txt");
  await waitFor(() => expect(input).toHaveFocus());
  expect(input).toHaveAttribute("contenteditable", "false");
});

function deferRead() {
  let resolve!: () => void;
  api.read.mockImplementationOnce(() => new Promise(done => { resolve = () => done(file("a.txt")); }));
  row("a.txt").focus();
  fireEvent.click(row("a.txt"));
  return async () => act(async () => resolve());
}

it("does not interrupt filter input or an open dialog during a slow read", async () => {
  const user = userEvent.setup();
  await mount();
  const finish = deferRead();
  const field = screen.getByLabelText("Filter this folder");
  await user.type(field, "abc");
  await finish();
  expect(await editor("a.txt")).not.toHaveFocus();
  expect(field).toHaveFocus();
  expect(field).toHaveValue("abc");
  const dialog = document.createElement("dialog");
  document.body.append(dialog);
  try {
    dialog.showModal();
    fireEvent.click(row("b.txt"));
    expect(await editor("b.txt")).not.toHaveFocus();
  } finally { dialog.remove(); }
});

it("ignores a superseded read and never replays focus on workspace restoration", async () => {
  const view = await mount();
  const finish = deferRead();
  row("b.txt").focus();
  fireEvent.click(row("b.txt"));
  const input = await editor("b.txt");
  await waitFor(() => expect(input).toHaveFocus());
  await finish();
  expect(input).toHaveFocus();
  expect(session.store.getState().active).toBe("b.txt");
  view.unmount();
  session.update("b.txt", { jump: { line: 1, column: 3, restored: true } });
  await mount();
  expect(await editor("b.txt")).not.toHaveFocus();
});
