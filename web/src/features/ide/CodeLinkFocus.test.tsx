import { cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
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
