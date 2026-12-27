import { act, render, screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { useThreadLogs } from "../../../product/state/threadLogs";
import { emptyLog } from "../../../product/timeline/projection";
import type { MessageItem, ThreadItem, ToolItem } from "../../../product/timeline/types";
import { Transcript } from "../Transcript";

const callbacks: ResizeObserverCallback[] = [];
class StubResizeObserver {
  private readonly cb: ResizeObserverCallback;
  constructor(cb: ResizeObserverCallback) { this.cb = cb; callbacks.push(cb); }
  observe() {}
  unobserve() {}
  disconnect() { const i = callbacks.indexOf(this.cb); if (i >= 0) callbacks.splice(i, 1); }
}

const msg = (key: string, role: "user" | "assistant", text: string, runId: string): MessageItem => ({
  kind: "message", key, seq: 1, ts: "2026-01-01T00:00:00Z", runId, role, text, done: true,
});
const tool = (key: string, runId: string): ToolItem => ({
  kind: "tool", key, callId: key, seq: 2, ts: "2026-01-01T00:00:01Z", runId,
  name: "Bash", args: JSON.stringify({ command: "echo hi" }), output: "hi\n", result: "hi\n", done: true, exitCode: 0,
});

describe("UX-475: expanding a work summary does not jump scroll past its focused heading", () => {
  beforeEach(() => { callbacks.length = 0; vi.stubGlobal("ResizeObserver", StubResizeObserver); });
  afterEach(() => { vi.unstubAllGlobals(); useThreadLogs.setState(useThreadLogs.getInitialState(), true); });

  it("unpins on expand, suppresses ResizeObserver stickToEnd, and lets Jump to latest re-pin", async () => {
    const items: ThreadItem[] = [
      msg("u0", "user", "Question 0", "r0"), tool("t0", "r0"), msg("a0", "assistant", "Answer 0", "r0"),
      msg("u1", "user", "Question 1", "r1"), tool("t1", "r1"), msg("a1", "assistant", "Answer 1", "r1"),
    ];
    useThreadLogs.setState({ logs: { "t-fold-pin": { ...emptyLog, items } } });
    render(<Transcript threadId="t-fold-pin" active={false} />);
    const root = document.querySelector<HTMLElement>(".transcript")!;
    expect(root).toHaveAttribute("data-following", "true");
    const initialTop = root.scrollTop;

    const summary = document.querySelector<HTMLButtonElement>("button.work-summary")!;
    await userEvent.click(summary);
    expect(summary).toHaveAttribute("aria-expanded", "true");
    expect(root).toHaveAttribute("data-following", "false");

    Object.defineProperty(root, "scrollHeight", { configurable: true, get: () => initialTop + 2000 });
    act(() => { callbacks.forEach((cb) => cb([], {} as ResizeObserver)); });
    expect(root.scrollTop).toBe(initialTop);

    await userEvent.click(screen.getByRole("button", { name: "Jump to latest" }));
    expect(root).toHaveAttribute("data-following", "true");
  });

  it("does not unpin when a mounted <details open> fires a passive toggle event", () => {
    const items: ThreadItem[] = [msg("u0", "user", "Hi", "r0"), msg("a0", "assistant", "Hello", "r0")];
    useThreadLogs.setState({ logs: { "t-details-open": { ...emptyLog, items } } });
    render(<Transcript threadId="t-details-open" active={false} header={<details open><summary>Skills</summary><p>Loaded</p></details>} />);
    const root = document.querySelector<HTMLElement>(".transcript")!;
    const details = root.querySelector("details")!;
    act(() => { details.dispatchEvent(new Event("toggle")); });
    expect(root).toHaveAttribute("data-following", "true");
  });
});
