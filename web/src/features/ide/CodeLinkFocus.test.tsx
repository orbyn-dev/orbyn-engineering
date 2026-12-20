import { EditorView } from "@codemirror/view";
import { EditorState } from "@codemirror/state";
import { undo, redo } from "@codemirror/commands";
import { act, cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import { useStore } from "zustand";
import { useEffect } from "react";
import { CodeEditor } from "./CodeEditor";
import { sessionFor, type CodeSession } from "./session/codeSession";
import { linkJump, useLinkFocus } from "./useLinkFocus";

const read = vi.hoisted(() => vi.fn());
vi.mock("./api", () => ({ checkoutApi: () => ({ read }) }));
const request = { project_id: "project", path: "notes.txt", line: 3, column: 1, switch_to_ide: true };
const rects = Object.getOwnPropertyDescriptor(Range.prototype, "getClientRects");
let session: CodeSession;
let finish: () => void;
let next = 0;

beforeEach(() => {
  if (!rects) Object.defineProperty(Range.prototype, "getClientRects", { configurable: true, value: () => [] });
  session = sessionFor({ projectId: "link" + ++next, worktreeId: "main", revision: "rev" });
  read.mockImplementation(() => new Promise(resolve => {
    finish = () => resolve({ path: request.path, content: "one\ntwo\nthree", revision: "base", read_only: false });
  }));
});

afterEach(() => {
  cleanup();
  if (!rects) Reflect.deleteProperty(Range.prototype, "getClientRects");
});

function Host({ opening }: { opening: boolean }) {
  const owner = useLinkFocus(opening ? request : null);
  const doc = useStore(session.store, state => state.docs[0]);
  useEffect(() => {
    if (opening) void session.open(request.path, true, linkJump(request, owner.current));
  }, [opening, owner]);
  return <main id="main" tabIndex={-1}>
    <button type="button">Search</button>
    {doc && <CodeEditor doc={doc} session={session} locked={false} onFocus={() => {}} />}
  </main>;
}

function start() {
  const host = render(<Host opening />);
  host.rerender(<Host opening={false} />);
  screen.getByRole("main").focus();
}

it("takes the shell's main focus once and keeps it through a late route handoff", async () => {
  start();
  finish();
  const input = await screen.findByRole("textbox", { name: request.path });
  await waitFor(() => expect(input).toHaveFocus());
  expect(input).toHaveAttribute("data-focus-kept");
  screen.getByRole("button").focus();
  expect(input).not.toHaveAttribute("data-focus-kept");
});

it("does not steal focus when a user interaction leaves main focused during the read", async () => {
  start();
  const main = screen.getByRole("main");
  fireEvent.pointerDown(main);
  finish();
  await screen.findByRole("textbox", { name: request.path });
  await waitFor(() => expect(session.find(request.path)?.jump).toBeUndefined());
  expect(main).toHaveFocus();
});

it("updates a large edit without serializing the whole document, preserves undo and selection, and accepts external text", async () => {
  const text = "a".repeat(1024 * 1024) + "\r\nb";
  read.mockResolvedValueOnce({ path: request.path, content: text, revision: "base", read_only: false });
  await session.open(request.path, true);
  render(<Host opening={false} />);
  const view = EditorView.findFromDOM(screen.getByRole("textbox", { name: request.path }))!;
  const serialize = vi.spyOn(EditorState.prototype, "sliceDoc");
  try {
    act(() => view.dispatch({ changes: { from: 0, insert: "z" }, selection: { anchor: 1 } }));
    expect(serialize.mock.calls.filter(args => !args.length)).toHaveLength(0);
    expect(session.find(request.path)?.text).toBe("z" + text);
    expect(view.state.selection.main.head).toBe(1);
    act(() => { undo(view); });
    expect(session.find(request.path)?.text).toBe(text);
    act(() => { redo(view); });
    expect(session.find(request.path)?.text).toBe("z" + text);
    act(() => session.update(request.path, { text: "external" }));
    expect(view.state.sliceDoc()).toBe("external");
  } finally { serialize.mockRestore(); }
});
