import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { api } from "../../../api/client";
import { startVoiceSession, stopVoiceSession } from "../api/voiceBridge";
import { useVoiceStore } from "../state/voiceStore";

describe("HTTP voice capture ownership", () => {
  beforeEach(() => {
    useVoiceStore.getState().reset();
  });

  afterEach(() => {
    useVoiceStore.getState().reset();
    vi.restoreAllMocks();
  });

  it("cancels only the stale HTTP start after reset, leaving the replacement owned", async () => {
    vi.spyOn(api, "subscribeVoiceStream").mockImplementation(() => () => undefined);
    const response = { listening: true, engine: "builtin_sherpa", ready: true } as const;
    let acknowledge!: () => void;
    vi.spyOn(api, "voiceStart").mockImplementationOnce(() => new Promise((resolve) => {
      acknowledge = () => resolve({ ...response, session_id: "old" });
    })).mockResolvedValueOnce({ ...response, session_id: "replacement" });
    const stop = vi.spyOn(api, "voiceStop").mockResolvedValueOnce({ stopped: false })
      .mockResolvedValueOnce({ stopped: true, session_id: "replacement" });
    useVoiceStore.setState({ voiceEnabled: true });
    const stale = useVoiceStore.getState().startListening("first", { manualStop: true });
    useVoiceStore.getState().reset();
    useVoiceStore.setState({ voiceEnabled: true });
    expect(await useVoiceStore.getState().startListening("second")).toBe(true);
    acknowledge();
    expect(await stale).toBe(false);
    expect(stop).toHaveBeenCalledExactlyOnceWith({ cancel: true, session_id: "old" });
    expect(useVoiceStore.getState().activeSessionId).toBe("replacement");
    await useVoiceStore.getState().stopListening({ cancel: true });
    expect(stop).toHaveBeenNthCalledWith(2, { cancel: true, session_id: "replacement" });
  });

  it("ignores late HTTP stop completion and never sends duplicate cleanup unscoped", async () => {
    const response = { listening: true, engine: "builtin_sherpa", ready: true } as const;
    vi.spyOn(api, "voiceStart").mockResolvedValueOnce({ ...response, session_id: "old" })
      .mockResolvedValueOnce({ ...response, session_id: "next" });
    let finish!: () => void;
    const stop = vi.spyOn(api, "voiceStop").mockImplementationOnce(() => new Promise((resolve) => {
      finish = () => resolve({ stopped: true, session_id: "old" });
    })).mockResolvedValueOnce({ stopped: false });
    await startVoiceSession();
    const stopping = stopVoiceSession();
    await startVoiceSession();
    finish();
    await stopping;
    await stopVoiceSession({ cancel: true });
    await stopVoiceSession({ cancel: true });
    expect(stop.mock.calls).toEqual([
      [{ cancel: false, session_id: "old" }],
      [{ cancel: true, session_id: "next" }],
    ]);
  });

  it("still supports stopping a capture of unknown ownership before a local start", async () => {
    const stop = vi.spyOn(api, "voiceStop").mockResolvedValue({ stopped: false });
    await stopVoiceSession({ cancel: true });
    expect(stop).toHaveBeenCalledExactlyOnceWith({ cancel: true });
  });
});
