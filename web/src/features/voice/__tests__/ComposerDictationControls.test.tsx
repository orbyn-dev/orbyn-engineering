import { act, cleanup, render, screen, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { isMacClient } from "../../../lib/platform";
import { setActiveKeybindingRules } from "../../../product/shell/shortcuts";
import { useDictationStore } from "../state/dictationStore";
import { useLiveVoiceCallStore } from "../state/liveVoiceCallStore";
import { useVoiceStore } from "../state/voiceStore";
import { ComposerDictateButton, ComposerDictationBar } from "../ui/ComposerDictationControls";

import { installFakeSpeechRec } from "./test-support";

const THREAD_ID = "t-dict-ui-1";
const modKeyInit = () => (isMacClient() ? { metaKey: true, ctrlKey: false } : { ctrlKey: true, metaKey: false });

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

  it("announces a timeout and lets the user insert the retained text once", () => {
    vi.useFakeTimers();
    try {
      const recs = installFakeSpeechRec({ delayed: true });
      const insert = vi.fn();
      render(<ComposerDictationBar threadId={THREAD_ID} onInsertTranscript={insert} />);
      act(() => {
        useDictationStore.getState().startDictation(THREAD_ID);
        recs[0]!.onresult?.({ results: [{ 0: { transcript: "keep this" } }] });
      });
      act(() => screen.getByRole("button", { name: "Insert dictation" }).click());
      act(() => { vi.advanceTimersByTime(6000); });
      expect(screen.getByRole("alert")).toHaveTextContent(/timed out/i);
      expect(screen.getByText("keep this")).toBeVisible();
      expect(insert).not.toHaveBeenCalled();
      act(() => screen.getByRole("button", { name: "Insert dictation" }).click());
      expect(insert).toHaveBeenCalledExactlyOnceWith("keep this");
      expect(screen.queryByRole("alert")).toBeNull();
    } finally {
      vi.useRealTimers();
    }
  });

  it("shows live transcript with Pause, Done, and Cancel, gates browser vadActive, and pauses/resumes without losing text", async () => {
    const user = userEvent.setup();
    const recs = installFakeSpeechRec();
    const onInsert = vi.fn();
    const pauseSpy = vi.spyOn(useDictationStore.getState(), "pauseDictation");
    const resumeSpy = vi.spyOn(useDictationStore.getState(), "resumeDictation");

    render(<ComposerDictationBar threadId={THREAD_ID} onInsertTranscript={onInsert} />);
    expect(screen.queryByTestId("composer-dictation-bar")).toBeNull();

    act(() => {
      useVoiceStore.setState({ vadActive: true });
      useDictationStore.getState().startDictation(THREAD_ID, "toggle");
    });

    const bar = screen.getByTestId("composer-dictation-bar");
    expect(bar).toHaveAttribute("role", "region");
    expect(bar).toHaveAttribute("aria-label", "Dictation active");
    expect(bar).toHaveAttribute("data-dictate-paused", "false");
    // Browser SpeechRecognition mode ignores stale daemon voiceStore.vadActive.
    expect(screen.getByTestId("dictation-levels")).toHaveAttribute("data-active", "listening");
    expect(screen.queryByTestId("dictation-paused-badge")).toBeNull();

    const pauseBtn = within(bar).getByRole("button", { name: "Pause dictation" });
    const doneBtn = within(bar).getByRole("button", { name: "Insert dictation" });
    const cancelBtn = within(bar).getByRole("button", { name: "Cancel dictation" });
    expect(pauseBtn).toHaveTextContent("Pause");
    expect(doneBtn).toHaveTextContent("Done");
    expect(cancelBtn).toBeVisible();
    // Live status lives on the text element only, never wrapping interactive buttons.
    const statusEl = within(bar).getByRole("status");
    expect(statusEl).toBe(screen.getByTestId("dictation-transcript"));
    expect(statusEl).not.toContainElement(pauseBtn);
    expect(statusEl).not.toContainElement(doneBtn);

    act(() => { recs[0]!.onresult?.({ results: [{ 0: { transcript: "First sentence." } }] }); });
    expect(statusEl).toHaveTextContent("First sentence.");
    expect(screen.getByTestId("dictation-levels")).toHaveAttribute("data-active", "true");

    await user.click(pauseBtn);
    expect(pauseSpy).toHaveBeenCalledTimes(1);
    expect(recs[0]!.stop).toHaveBeenCalledTimes(1);
    expect(useDictationStore.getState()).toMatchObject({ active: true, paused: true, committedPrefix: "First sentence.", interimText: "First sentence." });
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
    expect(bar).toHaveAttribute("aria-label", "Dictation active");
    expect(screen.queryByTestId("dictation-paused-badge")).toBeNull();
    expect(screen.getByTestId("dictation-levels")).toHaveAttribute("data-active", "true");
    expect(within(bar).getByRole("button", { name: "Pause dictation" })).toHaveTextContent("Pause");

    act(() => { recs[1]!.onresult?.({ results: [{ 0: { transcript: "Second sentence." } }] }); });
    expect(screen.getByTestId("dictation-transcript")).toHaveTextContent("First sentence. Second sentence.");

    await user.click(within(bar).getByRole("button", { name: "Insert dictation" }));
    expect(onInsert).toHaveBeenCalledWith("First sentence. Second sentence.");
    expect(useDictationStore.getState()).toMatchObject({ active: false, paused: false, interimText: "" });
    expect(screen.queryByTestId("composer-dictation-bar")).toBeNull();
  });

  it("finishes cleanly on Done while paused and discards on Cancel from active or paused states", async () => {
    const user = userEvent.setup();
    const recs = installFakeSpeechRec();
    const onInsert = vi.fn();

    render(<ComposerDictationBar threadId={THREAD_ID} onInsertTranscript={onInsert} />);

    act(() => {
      useDictationStore.getState().startDictation(THREAD_ID, "toggle");
      recs[0]!.onresult?.({ results: [{ 0: { transcript: "Ship while paused" } }] });
    });
    await user.click(screen.getByRole("button", { name: "Pause dictation" }));
    expect(screen.getByTestId("dictation-transcript")).toHaveTextContent("Ship while paused");

    await user.click(screen.getByRole("button", { name: "Insert dictation" }));
    expect(onInsert).toHaveBeenCalledTimes(1);
    expect(onInsert).toHaveBeenCalledWith("Ship while paused");
    expect(screen.queryByTestId("composer-dictation-bar")).toBeNull();

    // Cancel from active and from paused both discard without calling onInsert.
    onInsert.mockClear();
    act(() => {
      useDictationStore.getState().startDictation(THREAD_ID, "toggle");
      recs[1]!.onresult?.({ results: [{ 0: { transcript: "Active throwaway" } }] });
    });
    await user.click(screen.getByRole("button", { name: "Cancel dictation" }));
    expect(onInsert).not.toHaveBeenCalled();

    act(() => {
      useDictationStore.getState().startDictation(THREAD_ID, "toggle");
      recs[2]!.onresult?.({ results: [{ 0: { transcript: "Paused throwaway" } }] });
    });
    await user.click(screen.getByRole("button", { name: "Pause dictation" }));
    await user.click(screen.getByRole("button", { name: "Cancel dictation" }));
    expect(onInsert).not.toHaveBeenCalled();
    expect(useDictationStore.getState()).toMatchObject({ active: false, paused: false, committedPrefix: "", interimText: "" });
    expect(screen.queryByTestId("composer-dictation-bar")).toBeNull();
  });

  it("handles ⌘D / Ctrl+D and rebound shortcuts while paused, hold-paused button label, and unbound hint fallbacks", async () => {
    const user = userEvent.setup();
    const recs = installFakeSpeechRec();
    const onInsert = vi.fn();
    const modInit = modKeyInit();

    render(
      <div className="composer">
        <ComposerDictationBar threadId={THREAD_ID} onInsertTranscript={onInsert} />
        <textarea aria-label="Message" />
        <ComposerDictateButton threadId={THREAD_ID} onInsertTranscript={onInsert} />
      </div>,
    );
    screen.getByRole("textbox", { name: "Message" }).focus();

    // Default ⌘D / Ctrl+D finishes cleanly while paused.
    act(() => {
      document.dispatchEvent(new KeyboardEvent("keydown", { key: "d", code: "KeyD", ...modInit, cancelable: true }));
      window.dispatchEvent(new KeyboardEvent("keyup", { key: "d", code: "KeyD", ...modInit }));
      recs[0]!.onresult?.({ results: [{ 0: { transcript: "Finished via shortcut" } }] });
    });
    await user.click(screen.getByRole("button", { name: "Pause dictation" }));
    act(() => {
      document.dispatchEvent(new KeyboardEvent("keydown", { key: "d", code: "KeyD", ...modInit, cancelable: true }));
      window.dispatchEvent(new KeyboardEvent("keyup", { key: "d", code: "KeyD", ...modInit }));
    });
    expect(onInsert).toHaveBeenCalledWith("Finished via shortcut");
    expect(useDictationStore.getState().active).toBe(false);

    // Rebound shortcut also works cleanly while paused.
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

    // Hold mode aria-label switches from "Release to finish dictation" to "Stop dictation and insert" when paused,
    // and active recording updates both bar hint copy and live stop button tooltip/title/aria-label.
    act(() => {
      setActiveKeybindingRules([{ key: "mod+d", command: "composer.dictate", when: null, remove: true }]);
      useDictationStore.getState().startDictation(THREAD_ID, "toggle");
    });
    expect(screen.getByTestId("dictation-transcript")).toHaveTextContent("Listening… click stop to insert");
    expect(screen.getByTestId("composer-dictate-btn")).toHaveAttribute("aria-label", "Stop dictation and insert");
    expect(screen.getByTestId("composer-dictate-btn")).toHaveAttribute("title", "Stop dictation and insert");
    expect(screen.getByRole("tooltip")).toHaveTextContent("Stop dictation and insert");
    act(() => { useDictationStore.getState().promoteToHold(); });
    expect(screen.getByTestId("composer-dictate-btn")).toHaveAttribute("aria-label", "Release to finish dictation");
    expect(screen.getByTestId("dictation-transcript")).toHaveTextContent("Release to insert…");
    await user.click(screen.getByRole("button", { name: "Pause dictation" }));
    expect(screen.getByTestId("composer-dictate-btn")).toHaveAttribute("aria-label", "Stop dictation and insert");
    expect(screen.getByTestId("dictation-transcript")).toHaveTextContent("Click Resume to continue, or Done to insert");
  });

  it("displays fatal errors honestly, hides Pause, salvages transcript via Done or ⌘D, and isolates other threads", async () => {
    const user = userEvent.setup();
    let shouldThrow: Error | null = null;
    const recs = installFakeSpeechRec({ throwOnStart: () => shouldThrow });
    const onInsert = vi.fn();
    const modInit = modKeyInit();

    render(
      <div className="composer">
        <ComposerDictationBar threadId={THREAD_ID} onInsertTranscript={onInsert} />
        <textarea aria-label="Message" />
        <ComposerDictateButton threadId={THREAD_ID} onInsertTranscript={onInsert} />
      </div>,
    );

    // Mid-session fatal error announces "Dictation error", hides Pause, does not nest alert inside status, and salvages via Done.
    act(() => {
      useDictationStore.getState().startDictation(THREAD_ID, "toggle");
      recs[0]!.onresult?.({ results: [{ 0: { transcript: "Keep this dictated note" } }] });
      recs[0]!.onerror?.({ error: "not-allowed" });
    });
    const bar = screen.getByTestId("composer-dictation-bar");
    expect(bar).toHaveAttribute("aria-label", "Dictation error");
    expect(within(bar).queryByRole("status")).toBeNull();
    expect(within(bar).getByRole("alert")).toHaveTextContent(/Microphone permission denied/i);
    expect(screen.getByTestId("dictation-transcript")).toHaveTextContent("Keep this dictated note");
    expect(screen.getByTestId("dictation-levels")).toHaveAttribute("data-active", "error");
    expect(within(bar).queryByRole("button", { name: /Pause|Resume/ })).toBeNull();

    await user.click(within(bar).getByRole("button", { name: "Insert dictation" }));
    expect(onInsert).toHaveBeenCalledWith("Keep this dictated note");
    expect(screen.queryByTestId("composer-dictation-bar")).toBeNull();

    // If rec.start() throws during resume, clicking Done inserts the preserved transcript cleanly.
    act(() => {
      useDictationStore.getState().startDictation(THREAD_ID, "toggle");
      recs[1]!.onresult?.({ results: [{ 0: { transcript: "Saved before resume fail" } }] });
    });
    await user.click(screen.getByRole("button", { name: "Pause dictation" }));
    shouldThrow = new Error("Audio device busy");
    await user.click(screen.getByRole("button", { name: "Resume dictation" }));

    const failedBar = screen.getByTestId("composer-dictation-bar");
    expect(failedBar).toHaveAttribute("aria-label", "Dictation error");
    expect(within(failedBar).getByRole("alert")).toHaveTextContent("Audio device busy");
    expect(screen.getByTestId("dictation-transcript")).toHaveTextContent("Saved before resume fail");
    expect(within(failedBar).queryByRole("button", { name: /Pause|Resume/ })).toBeNull();
    await user.click(within(failedBar).getByRole("button", { name: "Insert dictation" }));
    expect(onInsert).toHaveBeenLastCalledWith("Saved before resume fail");
    expect(screen.queryByTestId("composer-dictation-bar")).toBeNull();

    // Pressing ⌘D / Ctrl+D after a resume failure salvages the preserved transcript instead of wiping it.
    shouldThrow = null;
    act(() => {
      useDictationStore.getState().startDictation(THREAD_ID, "toggle");
      recs[3]!.onresult?.({ results: [{ 0: { transcript: "Salvage via shortcut" } }] });
    });
    await user.click(screen.getByRole("button", { name: "Pause dictation" }));
    shouldThrow = new Error("Audio device busy");
    await user.click(screen.getByRole("button", { name: "Resume dictation" }));
    expect(useDictationStore.getState()).toMatchObject({ active: false, error: "Audio device busy", interimText: "Salvage via shortcut" });

    act(() => {
      document.dispatchEvent(new KeyboardEvent("keydown", { key: "d", code: "KeyD", ...modInit, cancelable: true }));
      window.dispatchEvent(new KeyboardEvent("keyup", { key: "d", code: "KeyD", ...modInit }));
    });
    expect(onInsert).toHaveBeenLastCalledWith("Salvage via shortcut");
    expect(useDictationStore.getState()).toMatchObject({ active: false, error: null, interimText: "" });
    expect(screen.queryByTestId("composer-dictation-bar")).toBeNull();

    // If rec.start() throws on initial start (no transcript), error renders without Done/Pause and Cancel dismisses.
    act(() => { useDictationStore.getState().startDictation(THREAD_ID, "toggle"); });
    const startFailBar = screen.getByTestId("composer-dictation-bar");
    expect(startFailBar).toHaveAttribute("aria-label", "Dictation error");
    expect(within(startFailBar).getByRole("alert")).toHaveTextContent("Audio device busy");
    expect(within(startFailBar).queryByRole("button", { name: "Insert dictation" })).toBeNull();
    expect(within(startFailBar).queryByRole("button", { name: /Pause|Resume/ })).toBeNull();
    await user.click(within(startFailBar).getByRole("button", { name: "Cancel dictation" }));
    expect(screen.queryByTestId("composer-dictation-bar")).toBeNull();

    // Errors scoped to another thread never leak into this thread's bar.
    act(() => { useDictationStore.getState().startDictation("other-thread", "toggle"); });
    expect(useDictationStore.getState()).toMatchObject({ active: false, threadId: "other-thread", error: "Audio device busy" });
    expect(screen.queryByTestId("composer-dictation-bar")).toBeNull();
  });
});
