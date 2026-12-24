import { act, cleanup, render, screen, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { isMacClient } from "../../../lib/platform";
import { setActiveKeybindingRules } from "../../../product/shell/shortcuts";
import { useDictationStore } from "../state/dictationStore";
import { useLiveVoiceCallStore } from "../state/liveVoiceCallStore";
import { useVoiceStore } from "../state/voiceStore";
import { ComposerDictateButton, ComposerDictationBar } from "../ui/ComposerDictationControls";

type FakeSpeechRec = {
  continuous: boolean;
  interimResults: boolean;
  onresult: ((e: { results: Array<{ 0: { transcript: string } }> }) => void) | null;
  onerror: ((e: { error?: string; message?: string }) => void) | null;
  onend: (() => void) | null;
  start: ReturnType<typeof vi.fn>;
  stop: ReturnType<typeof vi.fn>;
  abort: ReturnType<typeof vi.fn>;
};

const THREAD_ID = "t-dict-ui-1";

function installFakeSpeechRec(options?: { throwOnStart?: () => Error | null }) {
  const recs: FakeSpeechRec[] = [];
  class MockSpeechRecognition {
    continuous = false;
    interimResults = false;
    onresult: FakeSpeechRec["onresult"] = null;
    onerror: FakeSpeechRec["onerror"] = null;
    onend: FakeSpeechRec["onend"] = null;
    start = vi.fn(() => {
      const err = options?.throwOnStart?.();
      if (err) throw err;
    });
    stop = vi.fn();
    abort = vi.fn();
    constructor() {
      recs.push(this as unknown as FakeSpeechRec);
    }
  }
  (window as unknown as { SpeechRecognition?: unknown }).SpeechRecognition = MockSpeechRecognition;
  return recs;
}

describe("ComposerDictationBar pause/resume, error preservation, and shortcut flow (#4659)", () => {
  beforeEach(() => {
    useDictationStore.getState().reset();
    useVoiceStore.getState().reset();
    useLiveVoiceCallStore.getState().reset();
    setActiveKeybindingRules(null);
  });

  afterEach(() => {
    cleanup();
    setActiveKeybindingRules(null);
    useDictationStore.getState().reset();
    useVoiceStore.getState().reset();
    useLiveVoiceCallStore.getState().reset();
    delete (window as unknown as { SpeechRecognition?: unknown }).SpeechRecognition;
    vi.restoreAllMocks();
  });

  it("shows live transcript with Pause, Done, and Cancel, then pauses and resumes while preserving accumulated text", async () => {
    const user = userEvent.setup();
    const recs = installFakeSpeechRec();
    const onInsert = vi.fn();
    const pauseSpy = vi.spyOn(useDictationStore.getState(), "pauseDictation");
    const resumeSpy = vi.spyOn(useDictationStore.getState(), "resumeDictation");

    render(<ComposerDictationBar threadId={THREAD_ID} onInsertTranscript={onInsert} />);
    expect(screen.queryByTestId("composer-dictation-bar")).toBeNull();

    act(() => {
      useDictationStore.getState().startDictation(THREAD_ID, "toggle");
    });

    const bar = screen.getByTestId("composer-dictation-bar");
    expect(bar).toHaveAttribute("aria-label", "Dictation active");
    expect(bar).toHaveAttribute("data-dictate-paused", "false");
    expect(screen.getByTestId("dictation-levels")).toHaveAttribute("data-active", "listening");
    expect(screen.queryByTestId("dictation-paused-badge")).toBeNull();

    const pauseBtn = within(bar).getByRole("button", { name: "Pause dictation" });
    expect(pauseBtn).toHaveTextContent("Pause");
    expect(within(bar).getByRole("button", { name: "Insert dictation" })).toHaveTextContent("Done");
    expect(within(bar).getByRole("button", { name: "Cancel dictation" })).toBeVisible();

    act(() => {
      recs[0]!.onresult?.({ results: [{ 0: { transcript: "First sentence." } }] });
    });
    expect(screen.getByTestId("dictation-transcript")).toHaveTextContent("First sentence.");
    expect(screen.getByTestId("dictation-levels")).toHaveAttribute("data-active", "true");

    await user.click(pauseBtn);
    expect(pauseSpy).toHaveBeenCalledTimes(1);
    expect(recs[0]!.stop).toHaveBeenCalledTimes(1);
    expect(useDictationStore.getState()).toMatchObject({ active: true, paused: true, committedPrefix: "First sentence.", interimText: "First sentence." });

    // Even if voiceStore still reports vadActive, paused bar keeps waveform stopped and text visible.
    act(() => {
      useVoiceStore.setState({ vadActive: true });
    });
    expect(bar).toHaveAttribute("aria-label", "Dictation paused");
    expect(bar).toHaveAttribute("data-dictate-paused", "true");
    expect(screen.getByTestId("dictation-paused-badge")).toHaveTextContent("Paused");
    expect(screen.getByTestId("dictation-levels")).toHaveAttribute("data-active", "paused");
    expect(screen.getByTestId("dictation-transcript")).toHaveTextContent("First sentence.");

    const resumeBtn = within(bar).getByRole("button", { name: "Resume dictation" });
    expect(resumeBtn).toHaveTextContent("Resume");
    expect(resumeBtn).toHaveAttribute("data-paused", "true");

    await user.click(resumeBtn);
    expect(resumeSpy).toHaveBeenCalledTimes(1);
    expect(recs).toHaveLength(2);
    expect(useDictationStore.getState()).toMatchObject({ active: true, paused: false, committedPrefix: "First sentence.", interimText: "First sentence." });
    expect(bar).toHaveAttribute("aria-label", "Dictation active");
    expect(bar).toHaveAttribute("data-dictate-paused", "false");
    expect(screen.queryByTestId("dictation-paused-badge")).toBeNull();
    expect(screen.getByTestId("dictation-levels")).toHaveAttribute("data-active", "true");
    expect(within(bar).getByRole("button", { name: "Pause dictation" })).toHaveTextContent("Pause");
    expect(screen.getByTestId("dictation-transcript")).toHaveTextContent("First sentence.");

    act(() => {
      recs[1]!.onresult?.({ results: [{ 0: { transcript: "Second sentence." } }] });
    });
    expect(screen.getByTestId("dictation-transcript")).toHaveTextContent("First sentence. Second sentence.");

    await user.click(within(bar).getByRole("button", { name: "Insert dictation" }));
    expect(onInsert).toHaveBeenCalledWith("First sentence. Second sentence.");
    expect(useDictationStore.getState()).toMatchObject({ active: false, paused: false, interimText: "" });
    expect(screen.queryByTestId("composer-dictation-bar")).toBeNull();
  });

  it("finishes cleanly and inserts accumulated transcript when clicking Done while paused", async () => {
    const user = userEvent.setup();
    const recs = installFakeSpeechRec();
    const onInsert = vi.fn();

    render(<ComposerDictationBar threadId={THREAD_ID} onInsertTranscript={onInsert} />);

    act(() => {
      useDictationStore.getState().startDictation(THREAD_ID, "toggle");
      recs[0]!.onresult?.({ results: [{ 0: { transcript: "Ship while paused" } }] });
    });

    await user.click(screen.getByRole("button", { name: "Pause dictation" }));
    expect(useDictationStore.getState()).toMatchObject({ active: true, paused: true, interimText: "Ship while paused" });
    expect(screen.getByTestId("dictation-transcript")).toHaveTextContent("Ship while paused");

    await user.click(screen.getByRole("button", { name: "Insert dictation" }));
    expect(onInsert).toHaveBeenCalledTimes(1);
    expect(onInsert).toHaveBeenCalledWith("Ship while paused");
    expect(useDictationStore.getState()).toMatchObject({ active: false, paused: false, committedPrefix: "", interimText: "" });
    expect(screen.queryByTestId("composer-dictation-bar")).toBeNull();
  });

  it("discards accumulated transcript cleanly when clicking Cancel from paused or active states", async () => {
    const user = userEvent.setup();
    const recs = installFakeSpeechRec();
    const onInsert = vi.fn();

    render(<ComposerDictationBar threadId={THREAD_ID} onInsertTranscript={onInsert} />);

    // Cancel while active discards without inserting.
    act(() => {
      useDictationStore.getState().startDictation(THREAD_ID, "toggle");
      recs[0]!.onresult?.({ results: [{ 0: { transcript: "Active throwaway" } }] });
    });
    await user.click(screen.getByRole("button", { name: "Cancel dictation" }));
    expect(onInsert).not.toHaveBeenCalled();
    expect(useDictationStore.getState()).toMatchObject({ active: false, paused: false, committedPrefix: "", interimText: "" });
    expect(screen.queryByTestId("composer-dictation-bar")).toBeNull();

    // Cancel while paused also discards without inserting.
    act(() => {
      useDictationStore.getState().startDictation(THREAD_ID, "toggle");
      recs[1]!.onresult?.({ results: [{ 0: { transcript: "Throw away draft" } }] });
    });
    await user.click(screen.getByRole("button", { name: "Pause dictation" }));
    await user.click(screen.getByRole("button", { name: "Cancel dictation" }));

    expect(onInsert).not.toHaveBeenCalled();
    expect(useDictationStore.getState()).toMatchObject({ active: false, paused: false, committedPrefix: "", interimText: "" });
    expect(screen.queryByTestId("composer-dictation-bar")).toBeNull();
  });

  it("finishes dictation cleanly via ⌘D / Ctrl+D and rebound shortcuts while paused", async () => {
    const user = userEvent.setup();
    const recs = installFakeSpeechRec();
    const onInsert = vi.fn();
    const modInit = isMacClient() ? { metaKey: true, ctrlKey: false } : { ctrlKey: true, metaKey: false };

    render(
      <div className="composer">
        <ComposerDictationBar threadId={THREAD_ID} onInsertTranscript={onInsert} />
        <textarea aria-label="Message" />
        <ComposerDictateButton threadId={THREAD_ID} onInsertTranscript={onInsert} />
      </div>,
    );

    const textarea = screen.getByRole("textbox", { name: "Message" });
    textarea.focus();

    // Start via default ⌘D / Ctrl+D tap.
    act(() => {
      document.dispatchEvent(new KeyboardEvent("keydown", { key: "d", code: "KeyD", ...modInit, cancelable: true }));
      window.dispatchEvent(new KeyboardEvent("keyup", { key: "d", code: "KeyD", ...modInit }));
    });
    expect(useDictationStore.getState()).toMatchObject({ active: true, paused: false });

    act(() => {
      recs[0]!.onresult?.({ results: [{ 0: { transcript: "Finished via shortcut" } }] });
    });
    await user.click(screen.getByRole("button", { name: "Pause dictation" }));
    expect(useDictationStore.getState().paused).toBe(true);

    // Pressing ⌘D / Ctrl+D while paused stops and inserts accumulated transcript.
    act(() => {
      document.dispatchEvent(new KeyboardEvent("keydown", { key: "d", code: "KeyD", ...modInit, cancelable: true }));
      window.dispatchEvent(new KeyboardEvent("keyup", { key: "d", code: "KeyD", ...modInit }));
    });
    expect(onInsert).toHaveBeenCalledWith("Finished via shortcut");
    expect(useDictationStore.getState().active).toBe(false);
    expect(screen.queryByTestId("composer-dictation-bar")).toBeNull();

    // Dynamic rebound shortcut also works cleanly while paused.
    act(() => {
      setActiveKeybindingRules([{ key: "mod+shift+v", command: "composer.dictate", when: "!terminalFocus", remove: false }]);
      document.dispatchEvent(new KeyboardEvent("keydown", { key: "v", code: "KeyV", shiftKey: true, ...modInit, cancelable: true }));
      window.dispatchEvent(new KeyboardEvent("keyup", { key: "v", code: "KeyV", shiftKey: true, ...modInit }));
      recs[1]!.onresult?.({ results: [{ 0: { transcript: "Rebound while paused" } }] });
    });
    await user.click(screen.getByRole("button", { name: "Pause dictation" }));
    act(() => {
      document.dispatchEvent(new KeyboardEvent("keydown", { key: "v", code: "KeyV", shiftKey: true, ...modInit, cancelable: true }));
      window.dispatchEvent(new KeyboardEvent("keyup", { key: "v", code: "KeyV", shiftKey: true, ...modInit }));
    });
    expect(onInsert).toHaveBeenLastCalledWith("Rebound while paused");
    expect(useDictationStore.getState().active).toBe(false);
  });

  it("displays dictation errors honestly without losing accumulated interimText and handles start/resume failures", async () => {
    const user = userEvent.setup();
    let shouldThrow: Error | null = null;
    const recs = installFakeSpeechRec({ throwOnStart: () => shouldThrow });
    const onInsert = vi.fn();

    render(<ComposerDictationBar threadId={THREAD_ID} onInsertTranscript={onInsert} />);

    // Mid-session fatal error keeps accumulated transcript visible and salvageable via Done.
    act(() => {
      useDictationStore.getState().startDictation(THREAD_ID, "toggle");
      recs[0]!.onresult?.({ results: [{ 0: { transcript: "Keep this dictated note" } }] });
      recs[0]!.onerror?.({ error: "not-allowed" });
    });

    const bar = screen.getByTestId("composer-dictation-bar");
    expect(within(bar).getByRole("alert")).toHaveTextContent(/Microphone permission denied/i);
    expect(screen.getByTestId("dictation-transcript")).toHaveTextContent("Keep this dictated note");
    expect(screen.getByTestId("dictation-levels")).toHaveAttribute("data-active", "error");

    await user.click(within(bar).getByRole("button", { name: "Insert dictation" }));
    expect(onInsert).toHaveBeenCalledWith("Keep this dictated note");
    expect(screen.queryByTestId("composer-dictation-bar")).toBeNull();

    // If rec.start() throws during resume, both the error and accumulated text stay visible until acted on.
    act(() => {
      useDictationStore.getState().startDictation(THREAD_ID, "toggle");
      recs[1]!.onresult?.({ results: [{ 0: { transcript: "Saved before resume fail" } }] });
    });
    await user.click(screen.getByRole("button", { name: "Pause dictation" }));
    shouldThrow = new Error("Audio device busy");
    await user.click(screen.getByRole("button", { name: "Resume dictation" }));

    const failedBar = screen.getByTestId("composer-dictation-bar");
    expect(within(failedBar).getByRole("alert")).toHaveTextContent("Audio device busy");
    expect(screen.getByTestId("dictation-transcript")).toHaveTextContent("Saved before resume fail");
    expect(within(failedBar).queryByRole("button", { name: /Pause|Resume/ })).toBeNull();
    expect(within(failedBar).getByRole("button", { name: "Insert dictation" })).toBeVisible();
    await user.click(within(failedBar).getByRole("button", { name: "Cancel dictation" }));
    expect(screen.queryByTestId("composer-dictation-bar")).toBeNull();

    // If rec.start() throws on initial start (no transcript), error still renders and can be dismissed.
    act(() => {
      useDictationStore.getState().startDictation(THREAD_ID, "toggle");
    });
    const startFailBar = screen.getByTestId("composer-dictation-bar");
    expect(within(startFailBar).getByRole("alert")).toHaveTextContent("Audio device busy");
    expect(within(startFailBar).queryByRole("button", { name: "Insert dictation" })).toBeNull();
    await user.click(within(startFailBar).getByRole("button", { name: "Cancel dictation" }));
    expect(screen.queryByTestId("composer-dictation-bar")).toBeNull();

    // Errors scoped to another thread never leak into this thread's bar.
    act(() => {
      useDictationStore.getState().startDictation("other-thread", "toggle");
    });
    expect(screen.queryByTestId("composer-dictation-bar")).toBeNull();
  });
});
