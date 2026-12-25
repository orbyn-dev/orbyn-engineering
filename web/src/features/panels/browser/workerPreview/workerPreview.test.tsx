import { act, cleanup, render } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import {
  computeContentRect,
  transformWorkerPointer,
  type WorkerPointerEvent,
  type WorkerPreviewFrameMeta,
} from "../../../../ui/workerPreview/coordinateTransform";
import { WorkerPreviewTile } from "../../../../ui/workerPreview/WorkerPreviewTile";
import { WorkerStrip } from "../../../crew/home/board/WorkerStrip";

afterEach(() => {
  cleanup();
  vi.useRealTimers();
  vi.restoreAllMocks();
});

const BASE_TIME = 1_700_000_000_000;

function makeFrame(overrides: Partial<WorkerPreviewFrameMeta> = {}): WorkerPreviewFrameMeta {
  return {
    workspace_id: "ws-alpha",
    generation: 1,
    surface_id: "tab-same-origin",
    viewport_epoch: 2,
    sequence: 10,
    captured_at_ms: BASE_TIME,
    width: 1280,
    height: 800,
    scroll_x: 0,
    scroll_y: 0,
    scale: 1,
    redacted: false,
    ...overrides,
  };
}

function makePointer(overrides: Partial<WorkerPointerEvent> = {}): WorkerPointerEvent {
  return {
    workspace_id: "ws-alpha",
    generation: 1,
    surface_id: "tab-same-origin",
    viewport_epoch: 2,
    sequence: 5,
    captured_at_ms: BASE_TIME,
    x: 640,
    y: 400,
    width: 1280,
    height: 800,
    scale: 1,
    worker_id: "worker-alpha",
    worker_name: "Worker Alpha",
    kind: "action_marker",
    phase: "click",
    acknowledged: true,
    action_label: "Click Deploy",
    ...overrides,
  };
}

describe("transformWorkerPointer", () => {
  it("computes exact letterboxed coordinates under 1x/2x DPR, scroll, resize, and CDP 1.5x zoom without double-scaling", () => {
    const rect = computeContentRect(1280, 800, 1000, 500);
    expect(rect).toEqual({
      offsetX: 100,
      offsetY: 0,
      renderedWidth: 800,
      renderedHeight: 500,
      fitScale: 0.625,
    });

    // 1x DPR at 100% zoom: point (640, 400) -> center of rendered content = (500, 250)
    const frame = makeFrame({ width: 1280, height: 800, scale: 1 });
    const pointer = makePointer({ x: 640, y: 400, width: 1280, height: 800, scale: 1 });
    const at1x = transformWorkerPointer(frame, pointer, {
      containerWidth: 1000,
      containerHeight: 500,
      dpr: 1,
    });
    expect(at1x?.left).toBe(500);
    expect(at1x?.top).toBe(250);
    expect(at1x?.physicalX).toBe(500);
    expect(at1x?.physicalY).toBe(250);

    // Matches cdp/session.rs:311-326: 853x533 CSS viewport inside 1280x800 frame at 1.5x page zoom.
    // Bottom-right CSS coordinate (853, 533) must map ONCE to the bottom-right of contentRect (900, 500),
    // NOT double-scaled out-of-bounds!
    const zoomedFrame = makeFrame({ width: 1280, height: 800, scale: 1.5 });
    const cdpPointer = makePointer({
      x: 853,
      y: 533,
      width: 853,
      height: 533,
      scale: 1.5,
    });
    const atZoom150 = transformWorkerPointer(zoomedFrame, cdpPointer, {
      containerWidth: 1000,
      containerHeight: 500,
      dpr: 2,
    });
    expect(atZoom150).not.toBeNull();
    expect(atZoom150?.left).toBe(900);
    expect(atZoom150?.top).toBe(500);
    expect(atZoom150?.physicalX).toBe(1800);
    expect(atZoom150?.physicalY).toBe(1000);
    // Physical rounding aligns exactly with left/top
    expect(atZoom150!.left * 2).toBe(atZoom150!.physicalX);
    expect(atZoom150!.top * 2).toBe(atZoom150!.physicalY);

    // Document scroll coordinate space at 2x DPR
    const scrolledFrame = makeFrame({ scroll_x: 100, scroll_y: 200, scale: 1 });
    const docPointer = makePointer({ x: 740, y: 600, width: 1280, height: 800, scale: 1 });
    const scrolled = transformWorkerPointer(scrolledFrame, docPointer, {
      containerWidth: 1000,
      containerHeight: 500,
      dpr: 2,
      coordinateSpace: "document",
    });
    expect(scrolled?.left).toBe(500);
    expect(scrolled?.top).toBe(250);
    expect(scrolled?.physicalX).toBe(1000);
    expect(scrolled?.physicalY).toBe(500);

    // After container resize to 640x640 (vertical letterboxing: fitScale = 0.5, offsetY = 120)
    const resized = transformWorkerPointer(frame, pointer, {
      containerWidth: 640,
      containerHeight: 640,
      dpr: 1,
    });
    expect(resized?.left).toBe(320);
    expect(resized?.top).toBe(320);
    expect(resized?.contentRect.offsetY).toBe(120);
  });

  it("returns null for out-of-bounds, non-finite, unacknowledged, out-of-range scale, or mismatched epoch", () => {
    const frame = makeFrame();
    const container = { containerWidth: 640, containerHeight: 400, dpr: 1 };

    expect(transformWorkerPointer(frame, makePointer({ x: 1300 }), container)).toBeNull();
    expect(transformWorkerPointer(frame, makePointer({ y: -1 }), container)).toBeNull();
    expect(transformWorkerPointer(frame, makePointer({ x: Number.NaN }), container)).toBeNull();
    expect(transformWorkerPointer(frame, makePointer({ acknowledged: false }), container)).toBeNull();
    expect(transformWorkerPointer(frame, makePointer({ scale: 4.0 }), container)).toBeNull();
    expect(transformWorkerPointer(makeFrame({ scale: 0.1 }), makePointer(), container)).toBeNull();
    expect(transformWorkerPointer(frame, makePointer({ generation: 99 }), container)).toBeNull();
    expect(transformWorkerPointer(frame, makePointer({ viewport_epoch: 1 }), container)).toBeNull();
    expect(transformWorkerPointer(frame, makePointer({ workspace_id: "ws-beta" }), container)).toBeNull();
    expect(transformWorkerPointer(makeFrame({ redacted: true }), makePointer(), container)).toBeNull();
  });
});

describe("WorkerPreviewTile", () => {
  it("isolates two simultaneous same-origin worker tiles by workspaceId and generation", () => {
    const frameA = makeFrame({ workspace_id: "ws-alpha", generation: 1, surface_id: "tab-shared" });
    const pointerA = makePointer({
      workspace_id: "ws-alpha",
      generation: 1,
      surface_id: "tab-shared",
      worker_name: "Worker Alpha",
    });

    const { container } = render(
      <>
        <WorkerPreviewTile
          workspaceId="ws-alpha"
          generation={1}
          surfaceId="tab-shared"
          workerName="Worker Alpha"
          mode="focused"
          frame={{ meta: frameA, jpeg_base64: "QUxQSEE=" }}
          pointer={pointerA}
          nowMs={BASE_TIME + 50}
          containerSize={{ width: 640, height: 400 }}
        />
        <WorkerPreviewTile
          workspaceId="ws-beta"
          generation={2}
          surfaceId="tab-shared"
          workerName="Worker Beta"
          mode="focused"
          frame={{ meta: frameA, jpeg_base64: "QUxQSEE=" }}
          pointer={pointerA}
          nowMs={BASE_TIME + 50}
          containerSize={{ width: 640, height: 400 }}
        />
      </>,
    );

    const tileA = container.querySelector<HTMLElement>('[data-workspace-id="ws-alpha"]');
    const tileB = container.querySelector<HTMLElement>('[data-workspace-id="ws-beta"]');

    expect(tileA?.querySelector("[data-worker-preview-image]")).not.toBeNull();
    expect(tileA?.querySelector("[data-worker-preview-cursor]")?.textContent).toContain("Worker Alpha");
    expect(tileA?.querySelector("[data-worker-preview-cursor]")?.textContent).toContain("Action marker");

    expect(tileB?.querySelector("[data-worker-preview-image]")).toBeNull();
    expect(tileB?.querySelector("[data-worker-preview-cursor]")).toBeNull();
    expect(tileB?.querySelector("[data-worker-preview-empty]")).not.toBeNull();
  });

  it("drops cursor and falls back to text-only action label on stale epoch, and ignores clear phase", () => {
    const frame = makeFrame({ viewport_epoch: 3 });
    const staleEpochPointer = makePointer({
      viewport_epoch: 2,
      action_label: "Click Save button",
    });

    const { container, rerender } = render(
      <WorkerPreviewTile
        workspaceId="ws-alpha"
        generation={1}
        surfaceId="tab-same-origin"
        workerName="Worker Alpha"
        mode="focused"
        frame={{ meta: frame, jpeg_base64: "QUxQSEE=" }}
        pointer={staleEpochPointer}
        nowMs={BASE_TIME + 20}
        containerSize={{ width: 640, height: 400 }}
      />,
    );

    expect(container.querySelector("[data-worker-preview-cursor]")).toBeNull();
    expect(container.querySelector("[data-worker-action-fallback]")?.textContent).toContain(
      "Worker Alpha: Click Save button",
    );

    // Clear phase must not show pointer or stale pointer action_label
    rerender(
      <WorkerPreviewTile
        workspaceId="ws-alpha"
        generation={1}
        surfaceId="tab-same-origin"
        workerName="Worker Alpha"
        mode="focused"
        frame={{ meta: frame, jpeg_base64: "QUxQSEE=" }}
        pointer={makePointer({ viewport_epoch: 3, phase: "clear", action_label: "Old action" })}
        nowMs={BASE_TIME + 20}
        containerSize={{ width: 640, height: 400 }}
      />,
    );
    expect(container.querySelector("[data-worker-preview-cursor]")).toBeNull();
    expect(container.querySelector("[data-worker-action-fallback]")).toBeNull();
  });

  it("blanks pixels, hides cursor, and suppresses actionLabel when surface is redacted", () => {
    const redactedFrame = makeFrame({
      redacted: true,
      redact_reason: "Private origin hidden",
    });

    const { container } = render(
      <WorkerPreviewTile
        workspaceId="ws-alpha"
        generation={1}
        surfaceId="tab-same-origin"
        workerName="Worker Alpha"
        mode="focused"
        frame={{ meta: redactedFrame, jpeg_base64: "SHOULD_NEVER_RENDER" }}
        pointer={makePointer()}
        actionLabel="Sensitive click label"
        nowMs={BASE_TIME + 10}
        containerSize={{ width: 640, height: 400 }}
      />,
    );

    expect(container.querySelector("[data-worker-preview-image]")).toBeNull();
    expect(container.querySelector("[data-worker-preview-cursor]")).toBeNull();
    expect(container.querySelector("[data-worker-action-fallback]")).toBeNull();
    expect(container.querySelector("[data-worker-preview-redacted]")?.textContent).toContain(
      "Private origin hidden",
    );
  });

  it("never renders a cursor on code or personal workspace modes", () => {
    const frame = makeFrame();
    const pointer = makePointer();

    const { container, rerender } = render(
      <WorkerPreviewTile
        workspaceId="ws-alpha"
        generation={1}
        surfaceId="tab-same-origin"
        workerName="Worker Code"
        workspaceMode="code"
        mode="focused"
        frame={{ meta: frame, jpeg_base64: "QUxQSEE=" }}
        pointer={pointer}
        nowMs={BASE_TIME + 20}
        containerSize={{ width: 640, height: 400 }}
      />,
    );
    expect(container.querySelector("[data-worker-preview-cursor]")).toBeNull();

    rerender(
      <WorkerPreviewTile
        workspaceId="ws-alpha"
        generation={1}
        surfaceId="tab-same-origin"
        workerName="Worker Personal"
        workspaceMode="personal"
        mode="focused"
        frame={{ meta: frame, jpeg_base64: "QUxQSEE=" }}
        pointer={pointer}
        nowMs={BASE_TIME + 20}
        containerSize={{ width: 640, height: 400 }}
      />,
    );
    expect(container.querySelector("[data-worker-preview-cursor]")).toBeNull();
  });

  it("automatically transitions a stalled stream to stale without nowMs via timer", () => {
    vi.useFakeTimers();
    vi.setSystemTime(BASE_TIME);

    const frame = makeFrame({ captured_at_ms: BASE_TIME });
    const pointer = makePointer();

    const { container } = render(
      <WorkerPreviewTile
        workspaceId="ws-alpha"
        generation={1}
        surfaceId="tab-same-origin"
        workerName="Worker Alpha"
        mode="focused"
        frame={{ meta: frame, jpeg_base64: "QUxQSEE=" }}
        pointer={pointer}
        containerSize={{ width: 640, height: 400 }}
      />,
    );

    expect(container.querySelector("[data-worker-preview-stale]")).toBeNull();
    expect(container.querySelector("[data-worker-preview-cursor]")).not.toBeNull();

    act(() => {
      vi.advanceTimersByTime(510);
    });

    expect(container.querySelector("[data-worker-preview-stale]")).not.toBeNull();
    expect(container.querySelector("[data-worker-preview-cursor]")).toBeNull();
  });

  it("keeps subscribe stable across inline onVisibilityChange callbacks and pauses when hidden", () => {
    const unsubscribe = vi.fn();
    const subscribe = vi.fn(() => unsubscribe);
    const firstVisibility = vi.fn();
    const secondVisibility = vi.fn();

    const { container, rerender } = render(
      <WorkerPreviewTile
        workspaceId="ws-alpha"
        generation={1}
        surfaceId="tab-same-origin"
        workerName="Worker Alpha"
        mode="thumbnail"
        visible
        frame={{ meta: makeFrame(), jpeg_base64: "QUxQSEE=" }}
        nowMs={BASE_TIME + 50}
        subscribe={subscribe}
        onVisibilityChange={firstVisibility}
      />,
    );

    expect(subscribe).toHaveBeenCalledTimes(1);
    expect(unsubscribe).not.toHaveBeenCalled();

    // Passing a new inline onVisibilityChange callback must NOT churn subscribe/unsubscribe.
    rerender(
      <WorkerPreviewTile
        workspaceId="ws-alpha"
        generation={1}
        surfaceId="tab-same-origin"
        workerName="Worker Alpha"
        mode="thumbnail"
        visible
        frame={{ meta: makeFrame(), jpeg_base64: "QUxQSEE=" }}
        nowMs={BASE_TIME + 50}
        subscribe={subscribe}
        onVisibilityChange={secondVisibility}
      />,
    );
    expect(subscribe).toHaveBeenCalledTimes(1);
    expect(unsubscribe).not.toHaveBeenCalled();

    rerender(
      <WorkerPreviewTile
        workspaceId="ws-alpha"
        generation={1}
        surfaceId="tab-same-origin"
        workerName="Worker Alpha"
        mode="thumbnail"
        visible={false}
        frame={{ meta: makeFrame(), jpeg_base64: "QUxQSEE=" }}
        nowMs={BASE_TIME + 50}
        subscribe={subscribe}
        onVisibilityChange={secondVisibility}
      />,
    );

    expect(unsubscribe).toHaveBeenCalledTimes(1);
    expect(secondVisibility).toHaveBeenLastCalledWith(false, "hidden");
    expect(container.querySelector('[data-preview-paused="true"]')).not.toBeNull();
  });

  it("renders WorkerPreviewTile inside WorkerStrip on initial mount (frame=null) to trigger subscribe, and never falls back to frame lease", () => {
    const subscribe = vi.fn();
    const frame = makeFrame({ workspace_id: "ws-browser", generation: 2, surface_id: "tab-9" });
    const { container } = render(
      <WorkerStrip
        workers={[
          {
            botId: "bot-browser",
            botName: "QA Browser",
            role: "qa",
            roleLabel: "QA",
            mode: "browser",
            workspaceId: "ws-browser",
            generation: 2,
            checkout: null,
            ownedPaths: [],
            state: "executing",
            evidenceLabel: "Executing",
            paused: false,
            stale: false,
            diffSummary: null,
            terminalSnippet: null,
            previewTabId: "tab-9",
            stepId: null,
            overlapWindow: null,
          },
          {
            botId: "bot-unleased",
            botName: "Unleased Browser",
            role: "qa",
            roleLabel: "QA",
            mode: "browser",
            workspaceId: null,
            generation: null,
            checkout: null,
            ownedPaths: [],
            state: "executing",
            evidenceLabel: "Executing",
            paused: false,
            stale: false,
            diffSummary: null,
            terminalSnippet: null,
            previewTabId: "tab-9",
            stepId: null,
            overlapWindow: null,
          },
        ]}
        previews={{
          "bot-browser": {
            frame: null,
            pointer: null,
            subscribe,
          },
          "bot-unleased": {
            frame: { meta: frame, jpeg_base64: "QUxQSEE=" },
            pointer: null,
          },
        }}
      />,
    );

    const tiles = container.querySelectorAll("[data-worker-preview-tile]");
    expect(tiles).toHaveLength(1);
    expect(tiles[0]?.getAttribute("data-workspace-id")).toBe("ws-browser");
    expect(tiles[0]?.getAttribute("data-workspace-mode")).toBe("browser");
    expect(subscribe).toHaveBeenCalledTimes(1);
  });
});
