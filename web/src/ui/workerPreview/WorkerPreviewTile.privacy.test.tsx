import { act, cleanup, render, screen } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it } from "vitest";
import {
  SCREEN_SHARE_PRIVACY_STORAGE_KEY,
  setScreenSharePrivacy,
  toggleScreenSharePrivacy,
} from "../../lib/privacy/screenSharePrivacy";
import type { WorkerPointerEvent, WorkerPreviewFrame } from "./coordinateTransform";
import { WorkerPreviewTile } from "./WorkerPreviewTile";

const sampleFrame: WorkerPreviewFrame = {
  meta: {
    workspace_id: "ws-1",
    generation: 1,
    surface_id: "surf-1",
    viewport_epoch: 1,
    sequence: 1,
    captured_at_ms: 10_000,
    width: 1280,
    height: 720,
    scroll_x: 0,
    scroll_y: 0,
    scale: 1,
    redacted: false,
  },
  jpeg_base64: "dGVzdA==",
};

const samplePointer: WorkerPointerEvent = {
  workspace_id: "ws-1",
  generation: 1,
  surface_id: "surf-1",
  viewport_epoch: 1,
  sequence: 1,
  captured_at_ms: 10_010,
  x: 320,
  y: 180,
  width: 1280,
  height: 720,
  scale: 1,
  worker_id: "worker-1",
  worker_name: "Builder",
  kind: "guest_pointer",
  phase: "move",
  acknowledged: true,
  action_label: "Click submit",
};

beforeEach(() => {
  window.localStorage.clear();
  setScreenSharePrivacy(false);
});

afterEach(() => {
  cleanup();
  window.localStorage.clear();
  setScreenSharePrivacy(false);
});

describe("WorkerPreviewTile screen-sharing privacy mode", () => {
  it("immediately masks an unredacted preview when privacy mode flips ON and restores it when OFF", () => {
    const { container } = render(
      <WorkerPreviewTile
        workspaceId="ws-1"
        generation={1}
        surfaceId="surf-1"
        workerName="Builder"
        mode="focused"
        frame={sampleFrame}
        pointer={samplePointer}
        actionLabel="Click submit"
        nowMs={10_050}
        containerSize={{ width: 640, height: 360 }}
      />,
    );

    expect(container.querySelector("[data-worker-preview-image]")).not.toBeNull();
    expect(container.querySelector("[data-worker-preview-cursor]")).not.toBeNull();
    expect(container.querySelector("[data-worker-preview-redacted]")).toBeNull();

    act(() => {
      toggleScreenSharePrivacy();
    });

    expect(container.querySelector("[data-worker-preview-image]")).toBeNull();
    expect(container.querySelector("[data-worker-preview-cursor]")).toBeNull();
    expect(container.querySelector("[data-worker-preview-redacted]")).not.toBeNull();
    expect(screen.getByText("Private surface protected")).toBeInTheDocument();
    expect(screen.getByText("Screen-sharing privacy mode is active")).toBeInTheDocument();

    act(() => {
      setScreenSharePrivacy(false);
    });

    expect(container.querySelector("[data-worker-preview-redacted]")).toBeNull();
    expect(container.querySelector("[data-worker-preview-image]")).not.toBeNull();
    expect(container.querySelector("[data-worker-preview-cursor]")).not.toBeNull();
  });

  it("renders the privacy shield immediately on mount when privacy mode is persisted ON", () => {
    window.localStorage.setItem(SCREEN_SHARE_PRIVACY_STORAGE_KEY, "on");

    const { container } = render(
      <WorkerPreviewTile
        workspaceId="ws-1"
        generation={1}
        surfaceId="surf-1"
        workerName="Builder"
        mode="thumbnail"
        frame={sampleFrame}
        nowMs={10_050}
        containerSize={{ width: 320, height: 180 }}
      />,
    );

    expect(container.querySelector("[data-worker-preview-image]")).toBeNull();
    expect(container.querySelector("[data-worker-preview-redacted]")).not.toBeNull();
    expect(screen.getByText("Screen-sharing privacy mode is active")).toBeInTheDocument();
  });
});
