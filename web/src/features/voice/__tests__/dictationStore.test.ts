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

  it("commits and restarts browser SpeechRecognition on onend/no-speech and stops on fatal errors", () => {
    const recs: FakeRec[] = [];
    class MockRec {
      continuous = false; interimResults = false; onresult = null; onerror = null; onend = null;
      start = vi.fn(); stop = vi.fn(); abort = vi.fn();
      constructor() { recs.push(this as unknown as FakeRec); }
    }
    (window as unknown as { SpeechRecognition?: unknown }).SpeechRecognition = MockRec;

    useDictationStore.getState().startDictation("t-b", "toggle");
    recs[0]!.onresult?.({ results: [{ 0: { transcript: "Part one" } }] });
    recs[0]!.onend?.();
    expect(recs).toHaveLength(2);
    expect(useDictationStore.getState()).toMatchObject({ committedPrefix: "Part one", interimText: "Part one", error: null });

    recs[1]!.onerror?.({ error: "no-speech" });
    recs[1]!.onend?.();
    expect(recs).toHaveLength(3);
    expect(useDictationStore.getState().error).toBeNull();
    recs[2]!.onresult?.({ results: [{ 0: { transcript: "part two" } }] });
    expect(useDictationStore.getState().stopDictation()).toBe("Part one part two");

    for (const [code, rx] of [["not-allowed", /permission/i], ["audio-capture", /microphone/i], ["service-not-allowed", /service/i]] as const) {
      const before = recs.length;
      useDictationStore.getState().startDictation("t-b", "toggle");
      recs[before]!.onerror?.({ error: code });
      recs[before]!.onend?.();
      expect(recs).toHaveLength(before + 1);
      expect(useDictationStore.getState().error).toMatch(rx);
      useDictationStore.getState().cancelDictation();
    }
  });
});
