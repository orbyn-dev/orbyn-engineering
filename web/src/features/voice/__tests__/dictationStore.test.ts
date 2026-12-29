import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { api } from "../../../api/client";
import { useDictationStore } from "../state/dictationStore";
import { useLiveVoiceCallStore } from "../state/liveVoiceCallStore";
import { useVoiceStore } from "../state/voiceStore";
import { installFakeSpeechRec } from "./test-support";

describe("useDictationStore manual-stop, pause/resume, dead-mic sync, and browser fallback", () => {
  beforeEach(() => { useDictationStore.getState().reset(); useVoiceStore.getState().reset(); vi.restoreAllMocks(); });
  afterEach(() => {
    vi.useRealTimers();
    vi.unstubAllGlobals();
    useDictationStore.getState().reset();
    useVoiceStore.getState().reset();
    delete (window as unknown as { SpeechRecognition?: unknown }).SpeechRecognition;
    vi.restoreAllMocks();
  });

  it("keeps a completed draft out of a later push-to-talk start while preserving its own early final", async () => {
    vi.spyOn(api, "subscribeVoiceStream").mockImplementation(() => () => undefined);
    let acknowledge!: (value: Awaited<ReturnType<typeof api.voiceStart>>) => void;
    vi.spyOn(api, "voiceStart")
      .mockResolvedValueOnce({ session_id: "A", listening: true, engine: "os_native", ready: true })
      .mockImplementationOnce(() => new Promise((resolve) => { acknowledge = resolve; }));
    vi.spyOn(api, "voiceStop").mockResolvedValue({ stopped: true, session_id: "A", last_transcript: "draft only" });
    const send = vi.spyOn(api, "startRun").mockResolvedValue({} as never);
    useVoiceStore.setState({ voiceEnabled: true, modelReady: true, voiceMode: "push_to_talk" });
    const insert = vi.fn();
    useDictationStore.getState().startDictation("first");
    useDictationStore.getState().stopDictation(insert);
    await vi.waitFor(() => expect(insert).toHaveBeenCalledExactlyOnceWith("draft only"));
    const voice = useVoiceStore.getState();
    const start = voice.startListening("second");
    for (const [session_id, text] of [["A", "draft only"], ["B", "new voice"]] as const) {
      voice.handleTranscriptEvent({ session_id, text, is_final: true, source: "native", vad_active: false, utterance_seq: 1 });
    }
    expect(send).not.toHaveBeenCalled();
    acknowledge({ session_id: "B", listening: true, engine: "os_native", ready: true });
    await start;
    await vi.waitFor(() => expect(send).toHaveBeenCalledExactlyOnceWith("second", "new voice", []));
  });

  it("releases the voice shortcut after denied startup while keeping the draft error", async () => {
    vi.spyOn(api, "subscribeVoiceStream").mockImplementation(() => () => undefined);
    vi.spyOn(api, "voiceStart")
      .mockResolvedValueOnce({ session_id: "A", listening: false, engine: "os_native", ready: true, error: "Permission denied" })
      .mockResolvedValueOnce({ session_id: "B", listening: true, engine: "os_native", ready: true });
    useVoiceStore.setState({ voiceEnabled: true, modelReady: true });
    useDictationStore.getState().startDictation("first");
    await vi.waitFor(() => expect(useDictationStore.getState()).toMatchObject({ active: false, error: "Permission denied" }));
    expect(useVoiceStore.getState().autoDeliver).toBe(true);
    expect(await useVoiceStore.getState().togglePill("second")).toBe(true);
    expect(useDictationStore.getState().error).toBe("Permission denied");
    const stop = vi.spyOn(api, "voiceStop").mockResolvedValue({ stopped: true, session_id: "B" });
    useDictationStore.getState().cancelDictation();
    expect(stop).not.toHaveBeenCalled();
    expect(useVoiceStore.getState()).toMatchObject({ activeSessionId: "B", phase: "listening", autoDeliver: true });
  });

  it("does not cancel another recording from a paused draft", () => {
    const stop = vi.spyOn(api, "voiceStop").mockResolvedValue({ stopped: true, session_id: "B" });
    useDictationStore.setState({ active: true, threadId: "first", paused: true, usedVoiceStore: true });
    useVoiceStore.setState({ voiceEnabled: true, activeSessionId: "B", phase: "listening", autoDeliver: true });
    useDictationStore.getState().cancelDictation();
    expect(stop).not.toHaveBeenCalled();
    expect(useVoiceStore.getState()).toMatchObject({ activeSessionId: "B", phase: "listening", autoDeliver: true });
  });

  it.each(["stop only", "duplicate", "wrong session", "wrong utterance"])("finishes without routing or sending (%s)", async (source) => {
    vi.spyOn(api, "subscribeVoiceStream").mockImplementation(() => () => undefined);
    const start = vi.spyOn(api, "voiceStart").mockResolvedValue({
      session_id: "draft", listening: true, engine: "os_native", ready: true, error: null,
    });
    const send = vi.spyOn(api, "startRun");
    const stop = vi.spyOn(api, "voiceStop").mockImplementation(async () => {
      if (source !== "stop only") useVoiceStore.getState().handleTranscriptEvent({
        session_id: "draft", utterance_seq: 1, text: "go home", is_final: true, vad_active: false, source: "native",
      });
      return {
        stopped: true, session_id: source === "wrong session" ? "old" : "draft",
        last_transcript: source.startsWith("wrong") ? "stale" : "go home",
        utterance_seq: source === "wrong utterance" ? 2 : 1,
      };
    });
    useVoiceStore.setState({ voiceEnabled: true, modelReady: true });
    const insert = vi.fn();
    useDictationStore.getState().startDictation("thread");
    if (source !== "stop only") await vi.waitFor(() => expect(useVoiceStore.getState().activeSessionId).toBe("draft"));
    useDictationStore.getState().stopDictation(insert);
    useDictationStore.getState().stopDictation(insert);
    await vi.waitFor(() => expect(insert).toHaveBeenCalledExactlyOnceWith("go home"));
    expect(start).toHaveBeenCalledWith({ manual_stop: true });
    expect(stop).toHaveBeenCalledExactlyOnceWith({ cancel: false, session_id: "draft" });
    expect(send).not.toHaveBeenCalled();
  });

  it("waits for browser corrections on pause and hold release, retaining repeated utterances", () => {
    const recs = installFakeSpeechRec({ delayed: true });
    const insert = vi.fn();
    useDictationStore.getState().startDictation("one", "hold");
    for (const index of [0, 1]) {
      const rec = recs[index]!;
      rec.onresult?.({ results: [{ 0: { transcript: "go" } }] });
      if (index === 0) useDictationStore.getState().pauseDictation();
      else useDictationStore.getState().stopDictation(insert);
      expect(insert).not.toHaveBeenCalled();
      rec.onresult?.({ results: [{ 0: { transcript: "go home" } }] });
      rec.onend?.();
      if (index === 0) useDictationStore.getState().resumeDictation();
    }
    expect(insert).toHaveBeenCalledExactlyOnceWith("go home go home");
  });

  it.each([
    ["audio-capture", "after"],
    ["aborted", "after"],
    ["aborted", "before"],
  ])("keeps the draft on %s %s hold release until explicit insertion", (error, order) => {
    const recs = installFakeSpeechRec({ delayed: true });
    const insert = vi.fn();
    const store = useDictationStore.getState();
    store.startDictation("one", "hold");
    const rec = recs[0]!;
    rec.onresult?.({ results: [{ 0: { transcript: "Draft" } }] });
    const lateEnd = rec.onend;
    if (order === "before") rec.onerror?.({ error });
    store.stopDictation(insert);
    if (order === "after") rec.onerror?.({ error });
    lateEnd?.();
    expect(insert).not.toHaveBeenCalled();
    expect(useDictationStore.getState()).toMatchObject({ active: false, interimText: "Draft", error: expect.stringMatching(/microphone/i) });
    store.stopDictation(insert);
    expect(insert).toHaveBeenCalledExactlyOnceWith("Draft");
  });

  it("discards late callbacks after cancellation or replacement and preserves timed out text", () => {
    vi.useFakeTimers();
    const recs = installFakeSpeechRec({ delayed: true });
    const insert = vi.fn();
    const store = useDictationStore.getState();
    store.startDictation("one");
    const old = recs[0]!;
    const end = old.onend;
    store.setInterimText("discard");
    store.stopDictation(insert);
    store.cancelDictation();
    store.startDictation("two");
    end?.();
    expect(insert).not.toHaveBeenCalled();
    store.setInterimText("keep");
    store.stopDictation(insert);
    vi.advanceTimersByTime(6000);
    expect(useDictationStore.getState()).toMatchObject({ active: false, error: expect.stringMatching(/timed out/i) });
    store.stopDictation(insert);
    expect(insert).toHaveBeenCalledExactlyOnceWith("keep");
  });

  it.each(["chat", "call"])("ignores a delayed browser final after starting another %s", (target) => {
    const recs = installFakeSpeechRec({ delayed: true });
    const insert = vi.fn();
    const store = useDictationStore.getState();
    store.startDictation("first");
    const { onresult, onend } = recs[0]!;
    store.stopDictation(insert);
    try {
      if (target === "chat") store.startDictation("second");
      else useLiveVoiceCallStore.setState({ active: true });
      onresult?.({ results: [{ 0: { transcript: "old draft" } }] });
      onend?.();
      expect(insert).not.toHaveBeenCalled();
      expect(useDictationStore.getState()).toMatchObject({ active: target === "chat", interimText: "" });
    } finally {
      useLiveVoiceCallStore.getState().reset();
    }
  });

  it("ends silent browser capture on explicit denial without opening another stream", async () => {
    const query = vi.fn().mockResolvedValue({ state: "denied" });
    const getUserMedia = vi.fn();
    vi.stubGlobal("navigator", { permissions: { query }, mediaDevices: { getUserMedia } });
    const recs = installFakeSpeechRec();
    useDictationStore.getState().startDictation("one");
    expect(recs[0]!.start).toHaveBeenCalledOnce();
    expect(query).toHaveBeenCalledExactlyOnceWith({ name: "microphone" });
    await Promise.resolve();
    expect(recs[0]!.abort).toHaveBeenCalledOnce();
    expect(useDictationStore.getState()).toMatchObject({
      active: false, mode: "idle", threadId: "one", error: expect.stringMatching(/microphone permission denied/i),
    });
    expect(getUserMedia).not.toHaveBeenCalled();
  });

  it.each(["prompt", "granted"])("ends silent capture when microphone permission moves from %s to denied", async state => {
    const permission = Object.assign(new EventTarget(), { state });
    const remove = vi.spyOn(permission, "removeEventListener");
    const query = vi.fn().mockResolvedValue(permission);
    vi.stubGlobal("navigator", { permissions: { query } });
    const recs = installFakeSpeechRec();
    const store = useDictationStore.getState();
    store.startDictation("one");
    await Promise.resolve();
    recs[0]!.onresult?.({ results: [{ 0: { transcript: "Draft" } }] });
    permission.state = "denied";
    permission.dispatchEvent(new Event("change"));
    expect(recs[0]!.abort).toHaveBeenCalledOnce();
    expect(remove).toHaveBeenCalledWith("change", expect.any(Function));
    expect(useDictationStore.getState()).toMatchObject({
      active: false, threadId: "one", interimText: "Draft", error: expect.stringMatching(/permission denied/i),
    });

    permission.state = "granted";
    store.startDictation("two");
    await Promise.resolve();
    expect(useDictationStore.getState()).toMatchObject({ active: true, threadId: "two", interimText: "", error: null });
    recs[1]!.onend?.();
    expect(remove).toHaveBeenCalledTimes(2);
    store.cancelDictation();
  });

  it.each(["cancel", "restart"])("ignores an old permission denial after browser %s", async action => {
    vi.useFakeTimers();
    let deny!: () => void;
    const query = vi.fn().mockImplementationOnce(() => new Promise(resolve => {
      deny = () => resolve({ state: "denied" });
    })).mockResolvedValue({ state: "granted" });
    vi.stubGlobal("navigator", { permissions: { query } });
    const recs = installFakeSpeechRec();
    const store = useDictationStore.getState();
    store.startDictation("one");
    if (action === "cancel") {
      store.cancelDictation();
      store.startDictation("two");
    } else {
      recs[0]!.onend?.();
      vi.advanceTimersByTime(150);
    }
    expect(query).toHaveBeenCalledTimes(2);
    deny();
    await Promise.resolve();
    expect(recs[1]!.abort).not.toHaveBeenCalled();
    expect(useDictationStore.getState()).toMatchObject({ active: true, error: null });
  });

  it.each(["missing", "throws", "rejects", "prompt", "granted"])("uses browser callbacks when permission query is %s", async state => {
    const query = () => {
      if (state === "throws") throw new Error("Unsupported permission");
      if (state === "rejects") return Promise.reject(new Error("Unsupported permission"));
      return Promise.resolve({ state });
    };
    vi.stubGlobal("navigator", state === "missing" ? {} : { permissions: { query } });
    const recs = installFakeSpeechRec();
    useDictationStore.getState().startDictation("one");
    expect(recs[0]!.start).toHaveBeenCalledOnce();
    await Promise.resolve();
    recs[0]!.onresult?.({ results: [{ 0: { transcript: "Draft" } }] });
    expect(useDictationStore.getState()).toMatchObject({ active: true, error: null, interimText: "Draft" });
  });

  it("reports a missing browser recognizer without claiming capture", () => {
    useDictationStore.getState().startDictation("one");
    expect(useDictationStore.getState()).toMatchObject({ active: false, error: expect.stringMatching(/unavailable/i) });
  });

  it("sends manual_stop: true, accumulates across pause/resume, and surfaces dead-mic errors", async () => {
    vi.spyOn(api, "subscribeVoiceStream").mockImplementation(() => () => undefined);
    let seq = 0;
    const startSpy = vi.spyOn(api, "voiceStart").mockImplementation(async () => ({
      session_id: `vs-d-${++seq}`, listening: true, engine: "os_native", ready: true, error: null,
    }));
    const stopSpy = vi.spyOn(api, "voiceStop")
      .mockResolvedValueOnce({ stopped: true, session_id: "vs-d-1", last_transcript: "First." })
      .mockResolvedValueOnce({ stopped: true, session_id: "vs-d-2", last_transcript: "Second." });
    useVoiceStore.setState({ voiceEnabled: true, modelReady: true, voiceMode: "continuous" });

    useDictationStore.getState().startDictation("t-1", "toggle");
    await vi.waitFor(() => expect(startSpy).toHaveBeenCalledWith({ manual_stop: true }));
    await vi.waitFor(() => expect(useVoiceStore.getState().activeSessionId).toBe("vs-d-1"));
    useVoiceStore.getState().handleTranscriptEvent({ session_id: "vs-d-1", text: "First.", is_final: false, vad_active: true });
    useVoiceStore.getState().handleTranscriptEvent({ session_id: "vs-d-1", text: "", is_final: false, vad_active: false });
    expect(useDictationStore.getState().interimText).toBe("First.");

    useDictationStore.getState().pauseDictation();
    await vi.waitFor(() => expect(stopSpy).toHaveBeenCalledTimes(1));
    await vi.waitFor(() => expect(useDictationStore.getState()).toMatchObject({ active: true, paused: true, committedPrefix: "First.", interimText: "First." }));

    useDictationStore.getState().resumeDictation();
    await vi.waitFor(() => expect(startSpy).toHaveBeenCalledTimes(2));
    await vi.waitFor(() => expect(useVoiceStore.getState().activeSessionId).toBe("vs-d-2"));
    useVoiceStore.getState().handleTranscriptEvent({ session_id: "vs-d-2", text: "Second.", is_final: false, vad_active: true });
    expect(useDictationStore.getState().interimText).toBe("First. Second.");
    const inserted: string[] = [];
    useDictationStore.getState().stopDictation((t) => inserted.push(t));
    await vi.waitFor(() => expect(inserted).toHaveLength(1));
    expect(inserted).toEqual(["First. Second."]);

    useDictationStore.getState().startDictation("t-1", "toggle");
    await vi.waitFor(() => expect(startSpy).toHaveBeenCalledTimes(3));
    await vi.waitFor(() => expect(useVoiceStore.getState().activeSessionId).toBe("vs-d-3"));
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
    await vi.waitFor(() => expect(useDictationStore.getState().active).toBe(false));
  });

  it("backs off browser SpeechRecognition restarts, caps non-progress/aborted loops, and surfaces start() errors", () => {
    vi.useFakeTimers();
    let throwOnStart: Error | null = null;
    const recs = installFakeSpeechRec({ throwOnStart: () => throwOnStart });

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
    const insert = vi.fn();
    useDictationStore.getState().stopDictation(insert);
    expect(insert).toHaveBeenCalledWith("Part one part two");

    // Repeated non-progress onend hits cap and surfaces honest error without looping forever.
    useDictationStore.getState().startDictation("t-b", "toggle");
    const base = recs.length - 1;
    for (let i = 0; i < 5; i += 1) {
      recs[base + i]!.onend?.();
      vi.advanceTimersByTime(2_500);
    }
    expect(recs).toHaveLength(base + 5);
    expect(useDictationStore.getState()).toMatchObject({ active: false, mode: "idle", error: expect.stringMatching(/stopped responding/i) });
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
    expect(useDictationStore.getState()).toMatchObject({ active: false, mode: "idle", error: expect.stringMatching(/aborted repeatedly/i) });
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
