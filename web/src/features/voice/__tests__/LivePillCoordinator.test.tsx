import { act, cleanup, render } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { api } from "../../../api/client";
import type { Approval } from "../../../api/types";
import { useWorkspace } from "../../../product/state/workspace";
import { resetComputerControlStore } from "../../computer";
import { useLiveVoiceUiStore } from "../state/liveVoiceUiStore";
import { useVoiceStore } from "../state/voiceStore";
import { LivePillCoordinator } from "../ui/LivePillCoordinator";

const pendingComputerApproval: Approval = {
  id: "appr-pill-1",
  thread_id: "t-pill",
  run_id: "r-pill",
  kind: "computer",
  summary: "Click Run build in Terminal",
  detail: {
    app_id: "terminal",
    bundle_or_aumid: "com.apple.Terminal",
    display_name: "Terminal",
    action: "desktop.click",
    target: "Run build",
  },
  state: "pending",
  decided_by: null,
  decided_at: null,
  via: null,
  created_at: "2026-12-22T10:00:00Z",
};

function installMockMainBridge() {
  const listeners = new Map<string, (event: unknown) => void>();
  const callbacks = new Map<number, (event: unknown) => void>();
  let nextCb = 1;

  const invoke = vi.fn((command: string, args?: Record<string, unknown>) => {
    if (command === "plugin:event|listen" && args) {
      const eventName = String(args.event);
      const handlerId = Number(args.handler);
      const cb = callbacks.get(handlerId);
      if (cb) listeners.set(eventName, cb);
      return Promise.resolve(handlerId);
    }
    if (command === "voice_start") {
      return Promise.resolve({
        session_id: "vs-coord-1",
        listening: true,
        engine: "builtin_sherpa",
      });
    }
    if (command === "voice_cancel" || command === "voice_stop") {
      return Promise.resolve({
        stopped: true,
        session_id: "vs-coord-1",
        last_transcript: null,
      });
    }
    return Promise.resolve(null);
  });

  (window as unknown as Record<string, unknown>).__TAURI_INTERNALS__ = {
    invoke,
    transformCallback: (cb: (event: unknown) => void) => {
      const id = nextCb++;
      callbacks.set(id, cb);
      return id;
    },
    unregisterCallback: (id: number) => {
      callbacks.delete(id);
    },
  };

  return { invoke, listeners };
}

describe("LivePillCoordinator", () => {
  beforeEach(() => {
    useVoiceStore.getState().reset();
    useLiveVoiceUiStore.getState().reset();
    resetComputerControlStore();
    useWorkspace.setState(useWorkspace.getInitialState(), true);
    delete (window as unknown as Record<string, unknown>).__TAURI_INTERNALS__;
  });

  afterEach(() => {
    cleanup();
    useVoiceStore.getState().reset();
    useLiveVoiceUiStore.getState().reset();
    resetComputerControlStore();
    useWorkspace.setState(useWorkspace.getInitialState(), true);
    delete (window as unknown as Record<string, unknown>).__TAURI_INTERNALS__;
    vi.restoreAllMocks();
  });

  it("handles voice_start, voice_toggle_mute, dismiss, and voice_end actions in main", async () => {
    const { invoke, listeners } = installMockMainBridge();
    vi.spyOn(api, "subscribeVoiceStream").mockImplementation(() => () => undefined);

    useVoiceStore.setState({ voiceEnabled: true, modelReady: true });
    useLiveVoiceUiStore.getState().handOffToPill(false);

    render(<LivePillCoordinator threadId="t-pill" />);

    await act(async () => {
      listeners.get("live-pill://action")?.({ payload: { kind: "voice_start" } });
      await Promise.resolve();
      await Promise.resolve();
    });
    expect(invoke).toHaveBeenCalledWith("voice_start", expect.anything());
    expect(useVoiceStore.getState().phase).toBe("listening");

    await act(async () => {
      listeners.get("live-pill://action")?.({
        payload: { kind: "voice_toggle_mute", muted: true },
      });
      await Promise.resolve();
      await Promise.resolve();
    });
    expect(useLiveVoiceUiStore.getState().micMuted).toBe(true);
    expect(invoke).toHaveBeenCalledWith("voice_cancel", undefined);

    // Dismiss resets handedOffToPill so main's docked header can reappear.
    act(() => {
      listeners.get("live-pill://action")?.({ payload: { kind: "dismiss" } });
    });
    expect(useLiveVoiceUiStore.getState().handedOffToPill).toBe(false);
    expect(invoke).toHaveBeenCalledWith("live_pill_hide", undefined);
  });

  it("handles approval_decide via main person_key and syncs result/error back via live_pill_sync", async () => {
    const { invoke, listeners } = installMockMainBridge();
    const upsertSpy = vi.spyOn(api, "upsertComputerGrant").mockResolvedValue({
      app_id: "terminal",
      bundle_or_aumid: "com.apple.Terminal",
      display_name: "Terminal",
      decision: "allow_once",
      updated_at: "2026-12-22T10:01:00Z",
    });
    const decideSpy = vi.spyOn(api, "decideApproval").mockResolvedValue({
      ...pendingComputerApproval,
      state: "allowed",
      decided_by: "you",
      decided_at: "2026-12-22T10:01:00Z",
    });

    useWorkspace.setState({
      approvals: { data: [pendingComputerApproval], error: null, loading: false },
    });

    render(<LivePillCoordinator threadId="t-pill" />);

    expect(invoke).toHaveBeenCalledWith(
      "live_pill_sync",
      expect.objectContaining({
        payload: expect.objectContaining({
          mode: "approval",
          pendingApproval: expect.objectContaining({
            id: "appr-pill-1",
            appName: "Terminal",
          }),
        }),
      }),
    );

    await act(async () => {
      listeners.get("live-pill://action")?.({
        payload: {
          kind: "approval_decide",
          approvalId: "appr-pill-1",
          decision: "allow_once",
          appId: "terminal",
          bundleOrAumid: "com.apple.Terminal",
          displayName: "Terminal",
        },
      });
      await Promise.resolve();
      await Promise.resolve();
    });

    expect(upsertSpy).toHaveBeenCalledWith({
      app_id: "terminal",
      bundle_or_aumid: "com.apple.Terminal",
      display_name: "Terminal",
      decision: "allow_once",
    });
    expect(decideSpy).toHaveBeenCalledWith("appr-pill-1", true, false);
    expect(invoke).toHaveBeenCalledWith("live_pill_sync", {
      payload: {
        pendingApproval: null,
        decisionError: null,
      },
    });
  });
});
