import { defaultVoiceConfig } from "../../../../mock/api/voicePlugin";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { api } from "../../../api/client";
import type { LiveTalkerStatus, LiveVoiceStreamHandlers, VoiceTurnNoticeKind } from "../../../api/types";
import { botStateForLiveCall, useLiveVoiceCallStore } from "./liveVoiceCallStore";

const liveStatus = (patch: Partial<LiveTalkerStatus> = {}): LiveTalkerStatus => ({
  active: true,
  session_id: "live-notice-1",
  provider: "local_hybrid",
  thread_id: "t-voice",
  locale: "en-US",
  tools: ["delegate_task", "steer_task", "task_status", "stop_task"],
  screen_frames_enabled: false,
  key_configured: true,
  muted: false,
  last_announcement: null,
  error: null,
  ...patch,
});

describe("liveVoiceCallStore turn_notice & status state machine (#4892)", () => {
  let streamHandlers: LiveVoiceStreamHandlers | null = null;

  beforeEach(() => {
    vi.spyOn(api, "voiceConfig").mockResolvedValue(defaultVoiceConfig());

    streamHandlers = null;
    window.localStorage.clear();
    useLiveVoiceCallStore.getState().reset();
    vi.spyOn(api, "voiceLiveStart").mockResolvedValue(liveStatus());
    vi.spyOn(api, "voiceLiveStop").mockResolvedValue({ stopped: true, session_id: "live-notice-1" });
    vi.spyOn(api, "subscribeVoiceLiveStream").mockImplementation((handlers) => {
      streamHandlers = handlers;
      return () => undefined;
    });
  });

  afterEach(() => {
    useLiveVoiceCallStore.getState().reset();
    vi.restoreAllMocks();
  });

  it("maps waiting_for_more and working_in_background cleanly in botStateForLiveCall", () => {
    expect(botStateForLiveCall("waiting_for_more", false)).toBe("waiting");
    expect(botStateForLiveCall("working_in_background", false)).toBe("working");
    expect(botStateForLiveCall("thinking", false)).toBe("thinking");
    expect(botStateForLiveCall("speaking", false)).toBe("working");
    expect(botStateForLiveCall("listening", false)).toBe("waiting");
    expect(botStateForLiveCall("waiting_for_more", true)).toBe("idle");
    expect(botStateForLiveCall("working_in_background", true)).toBe("idle");
    expect(botStateForLiveCall("error", false)).toBe("failed");
    expect(botStateForLiveCall("error", true)).toBe("failed");
  });

  it("handles all 6 turn_notice kinds without flipping merged/steered/queued into error and recovers from error", async () => {
    expect(await useLiveVoiceCallStore.getState().startCall({ threadId: "t-voice" })).toBe(true);
    expect(streamHandlers).not.toBeNull();

    streamHandlers?.onEvent?.({ type: "turn_notice", kind: "thinking", message: "Thinking…" });
    expect(useLiveVoiceCallStore.getState()).toMatchObject({ status: "thinking", error: null });

    streamHandlers?.onEvent?.({ type: "turn_notice", kind: "waiting_for_more", message: "Listening…" });
    expect(useLiveVoiceCallStore.getState()).toMatchObject({ status: "waiting_for_more", error: null });

    streamHandlers?.onEvent?.({
      type: "turn_notice",
      kind: "working_in_background",
      message: "Builder is running tests in the background.",
    });
    expect(useLiveVoiceCallStore.getState()).toMatchObject({
      status: "working_in_background",
      turnNotice: { kind: "working_in_background", message: "Builder is running tests in the background." },
      error: null,
    });

    for (const kind of ["merged", "steered", "queued"] as const satisfies readonly VoiceTurnNoticeKind[]) {
      // Simulate prior transient error before receiving a non-fatal arbitration notice.
      streamHandlers?.onEvent?.({ type: "error", message: "Temporary hiccup" });
      expect(useLiveVoiceCallStore.getState()).toMatchObject({ status: "error", error: "Temporary hiccup" });

      streamHandlers?.onEvent?.({ type: "turn_notice", kind, message: `Notice: ${kind}` });
      const state = useLiveVoiceCallStore.getState();
      expect(state.status).not.toBe("error");
      expect(state.status).toBe("listening");
      expect(state.error).toBeNull();
      expect(state.turnNotice).toEqual({ kind, message: `Notice: ${kind}` });
    }
  });

  it("auto-clears turnNotice on final assistant_text, on listening, and on stopCall / reset", async () => {
    expect(await useLiveVoiceCallStore.getState().startCall({ threadId: "t-voice" })).toBe(true);

    streamHandlers?.onEvent?.({ type: "turn_notice", kind: "steered", message: "Added to the active turn." });
    expect(useLiveVoiceCallStore.getState().turnNotice).toEqual({
      kind: "steered",
      message: "Added to the active turn.",
    });

    // Streaming delta keeps the notice visible until final text finishes.
    streamHandlers?.onEvent?.({ type: "assistant_text", text: "On it — ", is_final: false });
    expect(useLiveVoiceCallStore.getState().turnNotice).toEqual({
      kind: "steered",
      message: "Added to the active turn.",
    });

    streamHandlers?.onEvent?.({ type: "assistant_text", text: "On it — updating now.", is_final: true });
    expect(useLiveVoiceCallStore.getState().turnNotice).toBeNull();

    // Listening event also clears any notice once speech completes.
    streamHandlers?.onEvent?.({ type: "turn_notice", kind: "queued", message: "Queued for Chief of Staff." });
    expect(useLiveVoiceCallStore.getState().turnNotice).not.toBeNull();
    streamHandlers?.onEvent?.({ type: "listening" });
    expect(useLiveVoiceCallStore.getState().turnNotice).toBeNull();

    // stopCall and reset both clear turnNotice cleanly.
    streamHandlers?.onEvent?.({ type: "turn_notice", kind: "merged", message: "Merged with your previous thought." });
    await useLiveVoiceCallStore.getState().stopCall();
    expect(useLiveVoiceCallStore.getState().turnNotice).toBeNull();

    useLiveVoiceCallStore.setState({
      active: true,
      turnNotice: { kind: "queued", message: "Queued." },
    });
    useLiveVoiceCallStore.getState().reset();
    expect(useLiveVoiceCallStore.getState().turnNotice).toBeNull();
  });

  it("clears turnNotice on thinking notice, SSE error event, SSE onError, and status with live.error", async () => {
    expect(await useLiveVoiceCallStore.getState().startCall({ threadId: "t-voice" })).toBe(true);

    // 1. turn_notice(thinking) clears a stale arbitration notice.
    streamHandlers?.onEvent?.({ type: "turn_notice", kind: "merged", message: "Merged." });
    expect(useLiveVoiceCallStore.getState().turnNotice).toEqual({ kind: "merged", message: "Merged." });
    streamHandlers?.onEvent?.({ type: "turn_notice", kind: "thinking", message: "Thinking…" });
    expect(useLiveVoiceCallStore.getState()).toMatchObject({ status: "thinking", turnNotice: null, error: null });

    // 2. event: error clears turnNotice.
    streamHandlers?.onEvent?.({ type: "turn_notice", kind: "queued", message: "Queued." });
    expect(useLiveVoiceCallStore.getState().turnNotice).not.toBeNull();
    streamHandlers?.onEvent?.({ type: "error", message: "Upstream reset" });
    expect(useLiveVoiceCallStore.getState()).toMatchObject({ status: "error", error: "Upstream reset", turnNotice: null });

    // 3. SSE transport onError clears turnNotice.
    streamHandlers?.onEvent?.({ type: "turn_notice", kind: "steered", message: "Steered." });
    expect(useLiveVoiceCallStore.getState().turnNotice).not.toBeNull();
    streamHandlers?.onError?.(new Error("Stream disconnected"));
    expect(useLiveVoiceCallStore.getState()).toMatchObject({
      status: "error",
      error: "Stream disconnected",
      turnNotice: null,
    });

    // 4. status event carrying live.error clears turnNotice.
    streamHandlers?.onEvent?.({ type: "turn_notice", kind: "working_in_background", message: "Working." });
    expect(useLiveVoiceCallStore.getState().turnNotice).not.toBeNull();
    streamHandlers?.onEvent?.({ type: "status", status: liveStatus({ error: "Device lost" }) });
    expect(useLiveVoiceCallStore.getState()).toMatchObject({
      status: "error",
      error: "Device lost",
      turnNotice: null,
    });
  });
});
