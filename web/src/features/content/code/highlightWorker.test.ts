import { expect, it, vi } from "vitest";
import { highlight } from "./codeHighlight";

it("routes large highlights by request and releases pending jobs after a worker error", async () => {
  const send = vi.fn();
  let answer!: (event: { data: unknown }) => void;
  let fail!: () => void;
  class TestWorker {
    postMessage = send;
    terminate = vi.fn();
    set onmessage(handler: typeof answer) { answer = handler; }
    set onerror(handler: typeof fail) { fail = handler; }
  }
  vi.stubGlobal("Worker", TestWorker);
  try {
    const code = "x".repeat(20_000);
    const first = highlight(code, "js");
    const second = highlight(code, "ts");
    expect(send).toHaveBeenCalledTimes(2);
    const lines = [[{ content: code }]];
    answer({ data: { id: send.mock.calls[1]![0].id, lines } });
    await expect(second).resolves.toEqual(lines);
    fail();
    await expect(first).resolves.toBeNull();
  } finally {
    vi.unstubAllGlobals();
  }
});
