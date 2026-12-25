import { act, renderHook } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import type { WorkerStripCard } from "./liveBoardModel";
import { useWorkerPreviewBindings } from "./workerPreviewClient";

afterEach(() => {
  vi.unstubAllGlobals();
});

const makeWorker = (workspaceId: string, generation: number, previewTabId = "tab-1"): WorkerStripCard => ({
  botId: "bot-ui",
  botName: "UI",
  role: "designer",
  roleLabel: "Designer",
  mode: "browser",
  workspaceId,
  generation,
  checkout: null,
  ownedPaths: [],
  state: "executing",
  evidenceLabel: "Executing",
  paused: false,
  stale: false,
  diffSummary: null,
  terminalSnippet: null,
  previewTabId,
  stepId: "s-1",
  overlapWindow: null,
});

describe("useWorkerPreviewBindings", () => {
  it("isolates cached frames and pointers across threadId and lease switches", () => {
    const sockets: Array<{ onmessage: ((event: { data: string }) => void) | null; close: ReturnType<typeof vi.fn> }> = [];
    class FakeWebSocket {
      onmessage: ((event: { data: string }) => void) | null = null;
      onclose: (() => void) | null = null;
      onerror: (() => void) | null = null;
      close = vi.fn();
      constructor(_url: string) {
        sockets.push(this);
      }
    }
    vi.stubGlobal("WebSocket", FakeWebSocket);

    const { result, rerender } = renderHook(
      ({ threadId, worker }) => useWorkerPreviewBindings(threadId, [worker], false),
      { initialProps: { threadId: "thread-1", worker: makeWorker("ws-1", 1) } },
    );

    let unsub: (() => void) | undefined;
    act(() => {
      const cleanup = result.current["bot-ui"]?.subscribe?.({
        workspaceId: "ws-1",
        generation: 1,
        surfaceId: "tab-1",
        mode: "thumbnail",
      });
      unsub = typeof cleanup === "function" ? cleanup : undefined;
    });
    expect(sockets).toHaveLength(1);

    act(() => {
      sockets[0]?.onmessage?.({
        data: JSON.stringify({
          type: "frame",
          frame: {
            image_data_url: "data:image/png;base64,AAA",
            meta: {
              workspace_id: "ws-1",
              generation: 1,
              surface_id: "tab-1",
              sequence: 1,
              width: 100,
              height: 100,
              redacted: false,
            },
          },
        }),
      });
      sockets[0]?.onmessage?.({
        data: JSON.stringify({
          type: "pointer",
          pointer: {
            workspace_id: "ws-1",
            generation: 1,
            surface_id: "tab-1",
            sequence: 1,
            x: 10,
            y: 20,
            phase: "move",
          },
        }),
      });
    });
    expect(result.current["bot-ui"]?.frame?.meta.workspace_id).toBe("ws-1");
    expect(result.current["bot-ui"]?.pointer?.x).toBe(10);

    // Switching previewTabId tab-1 -> tab-2 -> tab-1 does not resurrect the stale tab-1 frame.
    rerender({ threadId: "thread-1", worker: makeWorker("ws-1", 1, "tab-2") });
    expect(result.current["bot-ui"]?.frame).toBeNull();
    expect(result.current["bot-ui"]?.pointer).toBeNull();
    rerender({ threadId: "thread-1", worker: makeWorker("ws-1", 1, "tab-1") });
    expect(result.current["bot-ui"]?.frame).toBeNull();
    expect(result.current["bot-ui"]?.pointer).toBeNull();

    // Deliver a fresh frame on tab-1, then switch thread-1 -> thread-2 -> thread-1 (gen 1).
    act(() => {
      sockets[0]?.onmessage?.({
        data: JSON.stringify({
          type: "frame",
          frame: {
            image_data_url: "data:image/png;base64,BBB",
            meta: {
              workspace_id: "ws-1",
              generation: 1,
              surface_id: "tab-1",
              sequence: 2,
              width: 100,
              height: 100,
              redacted: false,
            },
          },
        }),
      });
    });
    expect(result.current["bot-ui"]?.frame?.meta.sequence).toBe(2);

    rerender({ threadId: "thread-2", worker: makeWorker("ws-1", 1, "tab-1") });
    expect(result.current["bot-ui"]?.frame).toBeNull();
    expect(result.current["bot-ui"]?.pointer).toBeNull();
    rerender({ threadId: "thread-1", worker: makeWorker("ws-1", 1, "tab-1") });
    expect(result.current["bot-ui"]?.frame).toBeNull();
    expect(result.current["bot-ui"]?.pointer).toBeNull();

    // Lease generation bump also drops cached state.
    rerender({ threadId: "thread-1", worker: makeWorker("ws-1", 2, "tab-1") });
    expect(result.current["bot-ui"]?.frame).toBeNull();
    expect(result.current["bot-ui"]?.pointer).toBeNull();
    unsub?.();
  });
});
