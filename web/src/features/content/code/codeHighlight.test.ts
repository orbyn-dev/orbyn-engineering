import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import * as core from "./codeHighlightCore";
import { highlight, resetCodeHighlightForTest } from "./codeHighlight";

const stubWorker = (onPost: (w: { onmessage: ((e: MessageEvent) => void) | null; onerror: (() => void) | null; terminate: ReturnType<typeof vi.fn> }, d: { id: number; code: string; lang: string }) => void) => {
  const terminate = vi.fn();
  class MockWorker {
    onmessage: ((e: MessageEvent) => void) | null = null;
    onerror: (() => void) | null = null;
    onmessageerror: (() => void) | null = null;
    terminate = terminate;
    postMessage(d: { id: number; code: string; lang: string }) { onPost(this, d); }
  }
  vi.stubGlobal("Worker", MockWorker);
  return terminate;
};

describe("codeHighlight caching, deduplication, and worker offloading", () => {
  beforeEach(() => resetCodeHighlightForTest());
  afterEach(() => { resetCodeHighlightForTest(); vi.unstubAllGlobals(); vi.restoreAllMocks(); });

  it("caches and deduplicates small blocks on main thread without spawning a Worker", async () => {
    const localSpy = vi.spyOn(core, "highlightLocal").mockResolvedValue([[{ content: "const x = 1", color: "#fff" }]]);
    const workerCtor = vi.fn();
    vi.stubGlobal("Worker", workerCtor);
    const [a, b] = await Promise.all([highlight("const x = 1", "ts"), highlight("const x = 1", "typescript")]);
    expect(a).toEqual(b);
    expect(localSpy).toHaveBeenCalledTimes(1);
    expect(workerCtor).not.toHaveBeenCalled();
    expect(await highlight("const x = 1", "ts")).toBe(a);
    expect(localSpy).toHaveBeenCalledTimes(1);
  });

  it("offloads large blocks to a module Worker and caches the result", async () => {
    const localSpy = vi.spyOn(core, "highlightLocal").mockResolvedValue([[{ content: "fallback" }]]);
    const posted: Array<{ id: number; lang: string }> = [];
    stubWorker((w, d) => {
      posted.push({ id: d.id, lang: d.lang });
      queueMicrotask(() => w.onmessage?.({ data: { id: d.id, lines: [[{ content: "worker", color: "#0f0" }]] } } as MessageEvent));
    });
    const largeCode = "const a = 1;\n".repeat(120);
    const result = await highlight(largeCode, "ts");
    expect(posted).toEqual([{ id: 1, lang: "typescript" }]);
    expect(localSpy).not.toHaveBeenCalled();
    expect(result).toEqual([[{ content: "worker", color: "#0f0" }]]);
    expect(await highlight(largeCode, "ts")).toBe(result);
    expect(posted).toHaveLength(1);
  });

  it("falls back to main thread on unavailability, worker error, failed response without caching null, or watchdog timeout", async () => {
    const localSpy = vi.spyOn(core, "highlightLocal").mockResolvedValue([[{ content: "main" }]]);
    vi.stubGlobal("Worker", undefined);
    expect(await highlight("x".repeat(4100), "js")).toEqual([[{ content: "main" }]]);

    resetCodeHighlightForTest();
    stubWorker((w) => queueMicrotask(() => w.onerror?.()));
    expect(await highlight("y".repeat(4100), "js")).toEqual([[{ content: "main" }]]);

    resetCodeHighlightForTest();
    localSpy.mockReset().mockResolvedValueOnce(null).mockResolvedValueOnce([[{ content: "recovered" }]]);
    stubWorker((w, d) => queueMicrotask(() => w.onmessage?.({ data: { id: d.id, lines: null, failed: true } } as MessageEvent)));
    const code = "f".repeat(4100);
    expect(await highlight(code, "js")).toBeNull();
    expect(await highlight(code, "js")).toEqual([[{ content: "recovered" }]]);

    resetCodeHighlightForTest();
    vi.useFakeTimers();
    try {
      localSpy.mockReset().mockResolvedValue([[{ content: "timeout-main" }]]);
      const terminate = stubWorker(() => {});
      const pendingJob = highlight("t".repeat(4100), "ts");
      await vi.advanceTimersByTimeAsync(15_000);
      expect(await pendingJob).toEqual([[{ content: "timeout-main" }]]);
      expect(terminate).toHaveBeenCalledTimes(1);
    } finally {
      vi.useRealTimers();
    }
  });
});
