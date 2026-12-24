import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { api } from "../../../api/client";
import { useDictationStore } from "../state/dictationStore";
import { useVoiceStore } from "../state/voiceStore";

type FakeRec = {
  continuous: boolean;
  interimResults: boolean;
  onresult: ((e: { results: Array<{ 0: { transcript: string } }> }) => void) | null;
  onerror: ((e: { error?: string; message?: string }) => void) | null;
  onend: (() => void) | null;
  start: ReturnType<typeof vi.fn>;
  stop: ReturnType<typeof vi.fn>;
  abort: ReturnType<typeof vi.fn>;
};

describe("useDictationStore manual-stop, pause/resume, dead-mic sync, and browser fallback", () => {
  beforeEach(() => { useDictationStore.getState().reset(); useVoiceStore.getState().reset(); vi.restoreAllMocks(); });
  afterEach(() => {
    vi.useRealTimers();
    useDictationStore.getState().reset();
    useVoiceStore.getState().reset();
    delete (window as unknown as { SpeechRecognition?: unknown }).SpeechRecognition;
    vi.restoreAllMocks();
  });

  it("sends manual_stop: true, accumulates across pause/resume, and surfaces dead-mic errors", async () => {
    vi.spyOn(api, "subscribeVoiceStream").mockImplementation(() => () => undefined);
    let seq = 0;
    const startSpy = vi.spyOn(api, "voiceStart").mockImplementation(async () => ({
      session_id: `vs-d-${++seq}`, listening: true, engine: "os_native", ready: true, error: null,
    }));
    const stopSpy = vi.spyOn(api, "voiceStop").mockResolvedValue({ stopped: true, session_id: "vs-d-1", last_transcript: null });
    useVoiceStore.setState({ voiceEnabled: true, modelReady: true, voiceMode: "continuous" });

    useDictationStore.getState().startDictation("t-1", "toggle");
    await vi.waitFor(() => expect(startSpy).toHaveBeenCalledWith({ thread_id: "t-1", manual_stop: true }));
    useVoiceStore.getState().handleTranscriptEvent({ session_id: "vs-d-1", text: "First.", is_final: false, vad_active: true });
    useVoiceStore.getState().handleTranscriptEvent({ session_id: "vs-d-1", text: "", is_final: false, vad_active: false });
    expect(useDictationStore.getState().interimText).toBe("First.");

    useDictationStore.getState().pauseDictation();
    await vi.waitFor(() => expect(stopSpy).toHaveBeenCalledTimes(1));
    expect(useDictationStore.getState()).toMatchObject({ active: true, paused: true, committedPrefix: "First.", interimText: "First." });

    useDictationStore.getState().resumeDictation();
    await vi.waitFor(() => expect(startSpy).toHaveBeenCalledTimes(2));
    useVoiceStore.getState().handleTranscriptEvent({ session_id: "vs-d-2", text: "Second.", is_final: false, vad_active: true });
    expect(useDictationStore.getState().interimText).toBe("First. Second.");
    const inserted: string[] = [];
    expect(useDictationStore.getState().stopDictation((t) => inserted.push(t))).toBe("First. Second.");
    expect(inserted).toEqual(["First. Second."]);

    useDictationStore.getState().startDictation("t-1", "toggle");
    await vi.waitFor(() => expect(startSpy).toHaveBeenCalledTimes(3));
    useVoiceStore.getState().handleTranscriptEvent({ session_id: "vs-d-3", text: "", is_final: false, vad_active: false, error: "Mic permission denied" });
    expect(useDictationStore.getState().error).toBe("Mic permission denied");
  });

  it("bumps dictationSeq on stopDictation/cancelDictation so stale in-flight promises cannot clobber state", async () => {
    vi.spyOn(api, "subscribeVoiceStream").mockImplementation(() => () => undefined);
    let resolveStart1!: (v: Awaited<ReturnType<typeof api.voiceStart>>) => void;
    vi.spyOn(api, "voiceStart")
      .mockImplementationOnce(() => new Promise((r) => { resolveStart1 = r; }))
      .mockResolvedValueOnce({ session_id: "vs-seq-2", listening: true, engine: "os_native", ready: true, error: null });
    vi.spyOn(api, "voiceStop").mockResolvedValue({ stopped: true, session_id: "vs-seq-1", last_transcript: null });
    useVoiceStore.setState({ voiceEnabled: true, modelReady: true });

    useDictationStore.getState().startDictation("t-1", "toggle");
    useDictationStore.getState().cancelDictation();
    useDictationStore.getState().startDictation("t-1", "toggle");
    resolveStart1({ session_id: "vs-seq-1", listening: false, engine: "os_native", ready: false, error: "stale fail" });
    await vi.waitFor(() => expect(useVoiceStore.getState().activeSessionId).toBe("vs-seq-2"));
    expect(useDictationStore.getState()).toMatchObject({ active: true, error: null });

    useDictationStore.getState().stopDictation();
    expect(useDictationStore.getState().active).toBe(false);
  });

  it("backs off browser SpeechRecognition restarts, caps non-progress/aborted loops, and surfaces start() errors", () => {
    vi.useFakeTimers();
    const recs: FakeRec[] = [];
    let throwOnStart: Error | null = null;
    class MockRec {
      continuous = false; interimResults = false; onresult = null; onerror = null; onend = null;
      start = vi.fn(() => { if (throwOnStart) throw throwOnStart; });
      stop = vi.fn(); abort = vi.fn();
      constructor() { recs.push(this as unknown as FakeRec); }
    }
    (window as unknown as { SpeechRecognition?: unknown }).SpeechRecognition = MockRec;

    useDictationStore.getState().startDictation("t-b", "toggle");
    recs[0]!.onresult?.({ results: [{ 0: { transcript: "Part one" } }] });
    recs[0]!.onend?.();
    // Restart is asynchronous via backoff timer, never synchronous re-entry inside onend.
    expect(recs).toHaveLength(1);
    vi.advanceTimersByTime(150);
    expect(recs).toHaveLength(2);
    expect(useDictationStore.getState()).toMatchObject({ committedPrefix: "Part one", interimText: "Part one", error: null });

    // Benign no-speech restarts after backoff; progress resets counter.
    recs[1]!.onerror?.({ error: "no-speech" });
    recs[1]!.onend?.();
    vi.advanceTimersByTime(150);
    expect(recs).toHaveLength(3);
    expect(useDictationStore.getState().error).toBeNull();
    recs[2]!.onresult?.({ results: [{ 0: { transcript: "part two" } }] });
    expect(useDictationStore.getState().stopDictation()).toBe("Part one part two");

    // Repeated non-progress onend hits cap and surfaces honest error without looping forever.
    useDictationStore.getState().startDictation("t-b", "toggle");
    const base = recs.length - 1;
    for (let i = 0; i < 5; i += 1) {
      recs[base + i]!.onend?.();
      vi.advanceTimersByTime(2_500);
    }
    expect(recs).toHaveLength(base + 5);
    expect(useDictationStore.getState().error).toMatch(/stopped responding/i);
    useDictationStore.getState().cancelDictation();

    // 3 consecutive aborted errors terminate with honest error.
    useDictationStore.getState().startDictation("t-b", "toggle");
    const abortBase = recs.length - 1;
    for (let i = 0; i < 3; i += 1) {
      recs[abortBase + i]!.onerror?.({ error: "aborted" });
      recs[abortBase + i]!.onend?.();
      vi.advanceTimersByTime(2_500);
    }
    expect(recs).toHaveLength(abortBase + 3);
    expect(useDictationStore.getState().error).toMatch(/aborted repeatedly/i);
    useDictationStore.getState().cancelDictation();

    // Fatal permission/device errors surface immediately and do not restart.
    for (const [code, rx] of [["not-allowed", /permission/i], ["audio-capture", /microphone/i], ["service-not-allowed", /service/i]] as const) {
      const before = recs.length;
      useDictationStore.getState().startDictation("t-b", "toggle");
      recs[before]!.onerror?.({ error: code });
      recs[before]!.onend?.();
      vi.advanceTimersByTime(2_500);
      expect(recs).toHaveLength(before + 1);
      expect(useDictationStore.getState().error).toMatch(rx);
      useDictationStore.getState().cancelDictation();
    }

    // Throwing in rec.start() surfaces honest error and ends the dead session cleanly.
    throwOnStart = new Error("Audio device busy");
    useDictationStore.getState().startDictation("t-b", "toggle");
    expect(useDictationStore.getState()).toMatchObject({ active: false, paused: false, mode: "idle", error: "Audio device busy" });
  });
});
