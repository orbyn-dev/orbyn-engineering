import { defaultVoiceConfig } from "../../../../mock/api/voicePlugin";
import { act, cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { ApiFailure, api } from "../../../api/client";
import type { LiveVoiceStreamHandlers, Thread } from "../../../api/types";
import { isMacClient } from "../../../lib/platform";
import { setActiveKeybindingRules } from "../../../product/shell/shortcuts";
import { useComposerChips } from "../../../product/state/composerChipStore";
import { useModelStore } from "../../../product/state/modelStore";
import { useUi } from "../../../product/state/ui";
import { useWorkspace } from "../../../product/state/workspace";
import { useCrewProfiles } from "../../crew";
import { Composer } from "../../thread/composer/Composer";
import { installComposerTransport } from "../../thread/composer/support/composerTransport";
import { useDictationStore } from "../state/dictationStore";
import { useLiveVoiceCallStore } from "../state/liveVoiceCallStore";
import { useVoiceStore } from "../state/voiceStore";
import { ComposerDictateButton, ComposerDictationBar, ComposerStartVoiceButton, DICTATION_HOLD_MS } from "../ui/composer/ComposerDictationControls";
import { LiveVoiceCallOverlay } from "../ui/LiveVoiceCallOverlay";
import { VoicePickerContent } from "../ui/VoicePickerPopover";

import { installFakeSpeechRec } from "./test-support";

const thread: Thread = {
  id: "t-duplex-1", project_id: "p-1", title: "Voice duplex thread", engine: "claude", model: "opus", cwd: "/repo",
  worktree: null, skill_profile: null, scratch: false, active_run: null, last_run_state: null,
  created_at: "2026-12-23T00:00:00Z", updated_at: "2026-12-23T00:00:00Z",
};

describe("Phase 4B Full-Duplex Voice Frontend (#4639)", () => {
  beforeEach(() => {
    vi.spyOn(api, "voiceConfig").mockResolvedValue(defaultVoiceConfig());

    window.localStorage.clear();
    useVoiceStore.getState().reset();
    useDictationStore.getState().reset();
    useLiveVoiceCallStore.getState().reset();
    useComposerChips.setState({ chips: {}, reviewDrafts: {} });
    useModelStore.setState(useModelStore.getInitialState(), true);
    useUi.setState({ drafts: {} });
    useWorkspace.setState({ approvals: { data: [], error: null, loading: false } });
    installComposerTransport({ threads: { [thread.id]: thread } });
  });

  afterEach(() => {
    cleanup();
    delete (window as unknown as { SpeechRecognition?: unknown }).SpeechRecognition;
    setActiveKeybindingRules(null);
    vi.useRealTimers();
    useVoiceStore.getState().reset();
    useDictationStore.getState().reset();
    useLiveVoiceCallStore.getState().reset();
    vi.restoreAllMocks();
  });

  it("morphs empty composer Start voice chat waveform into ↑ Send on 1 non-whitespace char, and keeps Stop untouched when running", async () => {
    const user = userEvent.setup();
    const view = render(<Composer thread={thread} engine={null} showContext />);

    expect(screen.getByRole("button", { name: "Start voice chat" })).toHaveAttribute("data-composer-action", "voice");
    expect(screen.queryByRole("button", { name: "Send" })).toBeNull();

    const input = screen.getByRole("textbox");
    await user.type(input, "   ");
    expect(screen.getByRole("button", { name: "Start voice chat" })).toBeVisible();

    await user.type(input, "H");
    expect(screen.queryByRole("button", { name: "Start voice chat" })).toBeNull();
    expect(screen.getByRole("button", { name: "Send" })).toHaveAttribute("data-composer-action", "send");

    await user.clear(input);
    expect(screen.getByRole("button", { name: "Start voice chat" })).toBeVisible();

    act(() => {
      useComposerChips.setState({
        chips: { [thread.id]: [{ id: "c-1", kind: "terminal", title: "Terminal", output: "ok", lineStart: 1, lineEnd: 1 }] },
      });
    });
    expect(screen.getByRole("button", { name: "Send" })).toBeVisible();
    expect(screen.queryByRole("button", { name: "Start voice chat" })).toBeNull();

    act(() => useComposerChips.setState({ chips: {} }));
    view.rerender(<Composer thread={{ ...thread, active_run: { id: "r-busy", state: "running" } as never }} engine={null} showContext />);
    expect(screen.getByRole("button", { name: "Stop" })).toBeVisible();
    expect(screen.queryByRole("button", { name: "Start voice chat" })).toBeNull();
  });

  it("supports pointer tap (< 300ms) toggle vs hold (>= 300ms) push-to-talk dictation and inserts transcript into composer", () => {
    const recs = installFakeSpeechRec();
    vi.useFakeTimers();
    render(<Composer thread={thread} engine={null} showContext />);

    const micBtn = screen.getByTestId("composer-dictate-btn");
    expect(micBtn).toHaveAttribute("title", expect.stringMatching(/Click or hold .* to dictate/));
    expect(screen.getByRole("tooltip")).toHaveTextContent(/Click or hold.*to dictate/);

    fireEvent.pointerDown(micBtn, { button: 0 });
    act(() => { vi.advanceTimersByTime(120); });
    fireEvent.pointerUp(window);
    expect(useDictationStore.getState()).toMatchObject({ active: true, mode: "toggle" });

    act(() => useDictationStore.getState().setInterimText("Ship the duplex voice picker"));
    expect(screen.getByTestId("composer-dictation-bar")).toHaveTextContent("Ship the duplex voice picker");

    fireEvent.pointerDown(micBtn, { button: 0 });
    fireEvent.pointerUp(window);
    expect(useDictationStore.getState().active).toBe(false);
    expect(screen.getByRole("textbox")).toHaveValue("Ship the duplex voice picker");

    fireEvent.pointerDown(micBtn, { button: 0 });
    act(() => { vi.advanceTimersByTime(DICTATION_HOLD_MS + 40); });
    expect(useDictationStore.getState().mode).toBe("hold");
    const hold = recs[1]!;
    hold.stop.mockImplementation(() => undefined);
    act(() => hold.onresult?.({ results: [{ 0: { transcript: "with hold" } }] }));
    fireEvent.pointerUp(window);
    expect(screen.getByRole("textbox")).toHaveValue("Ship the duplex voice picker");
    act(() => {
      hold.onresult?.({ results: [{ 0: { transcript: "with hold to talk" } }] });
      hold.onend?.();
    });
    expect(useDictationStore.getState().active).toBe(false);
    expect(screen.getByRole("textbox")).toHaveValue("Ship the duplex voice picker with hold to talk");
  });

  it("supports keyboard ⌘D / Ctrl+D tap-vs-hold dictation from anywhere, respects guards, and follows live rebinds", () => {
    installFakeSpeechRec();
    vi.useFakeTimers();
    const modInit = isMacClient() ? { metaKey: true, ctrlKey: false } : { ctrlKey: true, metaKey: false };
    render(<><button type="button" data-testid="outside-btn">Transcript</button><input aria-label="Outside filter" /><div className="terminal-drawer-body"><textarea aria-label="Terminal" /></div><Composer thread={thread} engine={null} showContext /></>);

    const diffToggleSpy = vi.fn();
    document.addEventListener("keydown", diffToggleSpy);
    try {
      const box = screen.getByRole("textbox", { name: /Message|Prompt|Ask/i });
      for (const el of [screen.getByLabelText("Terminal"), screen.getByLabelText("Outside filter")]) {
        el.focus();
        act(() => document.dispatchEvent(new KeyboardEvent("keydown", { key: "d", code: "KeyD", ...modInit, cancelable: true })));
        expect(useDictationStore.getState().active).toBe(false);
      }
      diffToggleSpy.mockClear();
      screen.getByTestId("outside-btn").focus();

      act(() => document.dispatchEvent(new KeyboardEvent("keydown", { key: "d", code: "KeyD", shiftKey: true, ...modInit, cancelable: true })));
      expect(useDictationStore.getState().active).toBe(false);
      expect(diffToggleSpy).toHaveBeenCalledTimes(1);
      diffToggleSpy.mockClear();

      const tapDown = new KeyboardEvent("keydown", { key: "d", code: "KeyD", ...modInit, cancelable: true });
      act(() => document.dispatchEvent(tapDown));
      expect(tapDown.defaultPrevented).toBe(true);
      expect(diffToggleSpy).not.toHaveBeenCalled();
      expect(document.activeElement).toBe(box);
      act(() => {
        vi.advanceTimersByTime(100);
        window.dispatchEvent(new KeyboardEvent("keyup", { key: "d", code: "KeyD", ...modInit }));
      });
      expect(useDictationStore.getState()).toMatchObject({ active: true, mode: "toggle" });

      act(() => {
        useDictationStore.getState().setInterimText("First tap utterance");
        document.dispatchEvent(new KeyboardEvent("keydown", { key: "d", code: "KeyD", ...modInit, cancelable: true }));
        window.dispatchEvent(new KeyboardEvent("keyup", { key: "d", code: "KeyD", ...modInit }));
      });
      expect(diffToggleSpy).not.toHaveBeenCalled();
      expect(useDictationStore.getState().active).toBe(false);
      expect(box).toHaveValue("First tap utterance");

      act(() => setActiveKeybindingRules([{ key: "mod+shift+v", command: "composer.dictate", when: "!terminalFocus", remove: false }]));
      expect(screen.getByTestId("composer-dictate-btn")).toHaveAttribute("title", expect.stringMatching(/Click or hold (⌘⇧V|Ctrl\+Shift\+V) to dictate/));
      act(() => {
        document.dispatchEvent(new KeyboardEvent("keydown", { key: "v", code: "KeyV", shiftKey: true, ...modInit, cancelable: true }));
        vi.advanceTimersByTime(DICTATION_HOLD_MS + 50);
      });
      expect(diffToggleSpy).not.toHaveBeenCalled();
      expect(useDictationStore.getState().mode).toBe("hold");
      act(() => {
        useDictationStore.getState().setInterimText("and held utterance");
        window.dispatchEvent(new KeyboardEvent("keyup", { key: "v", code: "KeyV", shiftKey: true, ...modInit }));
      });
      expect(useDictationStore.getState().active).toBe(false);
      expect(box).toHaveValue("First tap utterance and held utterance");
    } finally {
      document.removeEventListener("keydown", diffToggleSpy);
    }
  });

  it("keeps daemon-backed dictation draft-only (no auto-send on native final) and clears stale voiceStore text on stop", async () => {
    vi.spyOn(api, "subscribeVoiceStream").mockImplementation(() => () => undefined);
    vi.spyOn(api, "voiceStart").mockResolvedValue({
      session_id: "vs-draft-1", listening: true, engine: "builtin_sherpa", ready: true, error: null,
    });
    vi.spyOn(api, "voiceStop").mockResolvedValue({ stopped: true, session_id: "vs-draft-1", last_transcript: "Draft only text" });
    const startRunSpy = vi.spyOn(api, "startRun");
    useVoiceStore.setState({ voiceEnabled: true, modelReady: true });

    const inserted: string[] = [];
    await act(async () => {
      useDictationStore.getState().startDictation(thread.id, "toggle");
      await Promise.resolve();
    });
    expect(useVoiceStore.getState().autoDeliver).toBe(false);

    act(() => {
      useVoiceStore.getState().handleTranscriptEvent({
        session_id: "vs-draft-1", text: "Draft only text", is_final: true, vad_active: false, source: "native",
      });
    });
    expect(startRunSpy).not.toHaveBeenCalled();

    await act(async () => {
      useDictationStore.getState().stopDictation((text) => inserted.push(text));
      await Promise.resolve();
    });
    expect(inserted).toEqual(["Draft only text"]);
    expect(useVoiceStore.getState()).toMatchObject({ partialText: "", finalText: "", autoDeliver: true });
  });

  it("cancels an in-flight voiceLiveStart cleanly if stopCall runs before start resolves", async () => {
    let resolveStart!: (value: Awaited<ReturnType<typeof api.voiceLiveStart>>) => void;
    vi.spyOn(api, "voiceLiveStart").mockImplementation(() => new Promise((resolve) => { resolveStart = resolve; }));
    const stopSpy = vi.spyOn(api, "voiceLiveStop").mockResolvedValue({ stopped: true, session_id: "live-late" });

    const pending = useLiveVoiceCallStore.getState().startCall({ threadId: thread.id });
    await Promise.resolve();
    await useLiveVoiceCallStore.getState().stopCall();
    expect(useLiveVoiceCallStore.getState().active).toBe(false);

    resolveStart({
      active: true, session_id: "live-late", provider: "local_hybrid", thread_id: thread.id, locale: "en-US",
      tools: [], screen_frames_enabled: false, key_configured: true, last_announcement: null, error: null,
    });
    expect(await pending).toBe(false);
    expect(useLiveVoiceCallStore.getState().active).toBe(false);
    expect(stopSpy).toHaveBeenCalledTimes(2);
  });

  it("renders VoicePickerContent 2-column grid, speed slider (0.75x–1.5x), language selector, active-bot badges, and 1-click preview toggle", async () => {
    const user = userEvent.setup();
    vi.spyOn(api, "voiceCatalog").mockResolvedValue({
      voices: [
        { id: "sage", name: "Sage", tagline: "Warm & calm", default_bot: "Chief of Staff" },
        { id: "helix", name: "Helix", tagline: "Crisp & clear", default_bot: "Builder" },
        { id: "liora", name: "Liora", tagline: "Bright & steady", default_bot: null },
        { id: "atlas", name: "Atlas", tagline: "Low & focused", default_bot: "Reviewer" },
        { id: "nova", name: "Nova", tagline: "Neutral studio", default_bot: null },
        { id: "cove", name: "Cove", tagline: "Light & fast", default_bot: null },
      ],
    });
    const previewSpy = vi.spyOn(api, "voicePreview").mockResolvedValue({ ok: true, voice_id: "helix", spoken: true });

    render(<VoicePickerContent />);
    const grid = await screen.findByRole("group", { name: "Curated voices" });
    expect(within(grid).getAllByText("Active")).toHaveLength(1);
    expect(within(grid).queryByText(/Active:/)).toBeNull();
    expect(grid.querySelector('[data-voice-card="sage"] [data-active-voice-badge="true"]')).toHaveTextContent("Active");

    const slider = screen.getByRole("slider", { name: "Voice speed" });
    expect(slider).toHaveAttribute("min", "0.75");
    expect(slider).toHaveAttribute("max", "1.5");
    expect(screen.getByTestId("voice-speed-readout")).toHaveTextContent("1.0x");
    fireEvent.change(slider, { target: { value: "1.25" } });
    expect(screen.getByTestId("voice-speed-readout")).toHaveTextContent("1.25x");

    await user.selectOptions(screen.getByRole("combobox", { name: "Voice language" }), "vi");
    expect(useLiveVoiceCallStore.getState().language).toBe("vi");

    const previewBtn = screen.getByRole("button", { name: "Preview Helix" });
    expect(previewBtn).toHaveAttribute("aria-pressed", "false");
    await user.click(previewBtn);
    await waitFor(() => expect(previewSpy).toHaveBeenCalledWith(expect.objectContaining({ voice_id: "helix", speed: 1.25, language: "vi" })));
    const pauseBtn = screen.getByRole("button", { name: "Pause preview Helix" });
    expect(pauseBtn).toHaveAttribute("aria-pressed", "true");
    await user.click(pauseBtn);
    expect(screen.getByRole("button", { name: "Preview Helix" })).toHaveAttribute("aria-pressed", "false");

    await user.click(screen.getByRole("button", { name: /^Atlas/ }));
    expect(useLiveVoiceCallStore.getState().voiceId).toBe("atlas");
    expect(within(grid).getAllByText("Active")).toHaveLength(1);
    expect(grid.querySelector('[data-voice-card="atlas"] [data-active-voice-badge="true"]')).toHaveTextContent("Active");
  });

  it("drives LiveVoiceCallOverlay start, BotFace states, mute, live captions, voice switcher popover, and Esc-to-end", async () => {
    const user = userEvent.setup();
    const startSpy = vi.spyOn(api, "voiceLiveStart").mockResolvedValue({
      active: true, session_id: "live-42", provider: "local_hybrid", thread_id: thread.id, locale: "en-US",
      tools: ["delegate_task"], screen_frames_enabled: false, key_configured: true, muted: false,
      last_announcement: "Ready to review the PR — interrupt anytime.", error: null,
    });
    const muteSpy = vi.spyOn(api, "voiceLiveMute").mockImplementation(async ({ muted }) => ({ ok: true, muted }));
    const interruptSpy = vi.spyOn(api, "voiceLiveInterrupt").mockResolvedValue({ ok: true });
    vi.spyOn(api, "subscribeVoiceLiveStream").mockImplementation(() => () => undefined);
    const stopSpy = vi.spyOn(api, "voiceLiveStop").mockResolvedValue({ stopped: true, session_id: "live-42" });
    vi.spyOn(api, "voiceCatalog").mockRejectedValue(new Error("offline fallback"));

    render(<><LiveVoiceCallOverlay threadId={thread.id} projectId={thread.project_id} /><Composer thread={thread} engine={null} showContext /></>);
    expect(screen.queryByTestId("live-voice-call-overlay")).toBeNull();

    await user.click(screen.getByRole("button", { name: "Start voice chat" }));
    await waitFor(() => expect(startSpy).toHaveBeenCalledWith(expect.objectContaining({ thread_id: thread.id, voice_name: "sage", tts_rate: 1 })));
    // When user has not explicitly overridden provider, omit `provider` so daemon uses persisted live_provider.
    expect(startSpy.mock.calls[0]?.[0]).not.toHaveProperty("provider");

    const overlay = (await screen.findAllByTestId("live-voice-call-overlay"))[0]!;
    expect(within(overlay).getByTestId("live-call-assistant-caption")).toHaveTextContent("Assistant:Ready to review the PR — interrupt anytime.");
    expect(within(overlay).getByRole("img", { name: "Chief of Staff live call" })).toHaveAttribute("data-state", "waiting");

    act(() => {
      useLiveVoiceCallStore.getState().setStatus("thinking");
      useLiveVoiceCallStore.getState().setCaptions({ user: "Summarize the diff" });
    });
    expect(within(overlay).getByRole("img", { name: "Chief of Staff live call" })).toHaveAttribute("data-state", "thinking");
    expect(within(overlay).getByTestId("live-call-user-caption")).toHaveTextContent("You:Summarize the diff");

    act(() => useLiveVoiceCallStore.getState().setStatus("speaking"));
    expect(within(overlay).getByRole("img", { name: "Chief of Staff live call" })).toHaveAttribute("data-state", "working");

    await user.click(within(overlay).getByRole("button", { name: "Interrupt assistant" }));
    await waitFor(() => expect(interruptSpy).toHaveBeenCalledTimes(1));
    expect(useLiveVoiceCallStore.getState().status).toBe("listening");

    await user.click(within(overlay).getByRole("button", { name: "Mute microphone" }));
    await waitFor(() => expect(muteSpy).toHaveBeenCalledWith({ muted: true }));
    expect(within(overlay).getByRole("button", { name: "Unmute microphone" })).toHaveAttribute("aria-pressed", "true");

    await user.click(within(overlay).getByRole("button", { name: "Switch voice, current: Sage" }));
    const popover = within(overlay).getByTestId("voice-picker-popover");
    expect(within(popover).getByText("Cove")).toBeVisible();

    await user.keyboard("{Escape}");
    await waitFor(() => expect(useLiveVoiceCallStore.getState().pickerOpen).toBe(false));
    expect(useLiveVoiceCallStore.getState().active).toBe(true);

    const docEscSpy = vi.fn();
    document.addEventListener("keydown", docEscSpy);
    try {
      document.dispatchEvent(new KeyboardEvent("keydown", { key: "Escape", cancelable: true }));
      await waitFor(() => expect(stopSpy).toHaveBeenCalledTimes(1));
      expect(docEscSpy).not.toHaveBeenCalled();
    } finally {
      document.removeEventListener("keydown", docEscSpy);
    }
    expect(useLiveVoiceCallStore.getState().active).toBe(false);
    expect(screen.queryByTestId("live-voice-call-overlay")).toBeNull();
  });

  it("renders Chief of Staff configured avatar and enforces mutual exclusion with inline dictation", async () => {
    const prevProfiles = useCrewProfiles.getState();
    const customGlobal = structuredClone(prevProfiles.global);
    customGlobal.defaultFaceStyle = "mochi";
    customGlobal.roles = customGlobal.roles.map((r) => (r.role === "chief" ? { ...r, faceStyle: "mochi", savedFace: { face_shape: "star", face_color: "teal" } } : r));
    useCrewProfiles.setState({ global: customGlobal, projects: {} });
    vi.spyOn(api, "voiceLiveStart").mockResolvedValue({ active: true, session_id: "live-mx", provider: "local_hybrid", thread_id: thread.id, locale: "en-US", tools: [], screen_frames_enabled: false, key_configured: true, muted: false, last_announcement: null, error: null });
    vi.spyOn(api, "subscribeVoiceLiveStream").mockImplementation(() => () => undefined);
    vi.spyOn(api, "voiceLiveStop").mockResolvedValue({ stopped: true, session_id: "live-mx" });
    try {
      render(<Composer thread={thread} engine={null} showContext />);
      act(() => {
        useVoiceStore.setState({ error: "Speech recognition permission denied" });
        useDictationStore.setState({ active: true, mode: "toggle", threadId: thread.id, interimText: "", usedVoiceStore: true });
      });
      expect(within(screen.getByTestId("composer-dictation-bar")).getByRole("alert")).toHaveTextContent("Speech recognition permission denied");

      await act(async () => { await useLiveVoiceCallStore.getState().startCall({ threadId: thread.id }); });
      expect(useDictationStore.getState().active).toBe(false);
      expect(screen.queryByTestId("composer-dictation-bar")).toBeNull();
      expect(screen.getByTestId("composer-dictate-btn")).toBeDisabled();
      const face = screen.getByRole("img", { name: "Chief of Staff live call" });
      expect(face).toHaveAttribute("data-face-style", "mochi");
      expect(face).toHaveAttribute("data-shape", "star");
      expect(face).toHaveAttribute("data-palette-color", "teal");

      act(() => { useDictationStore.getState().startDictation(thread.id, "toggle"); });
      expect(useDictationStore.getState().active).toBe(false);
      expect(screen.queryByTestId("composer-dictation-bar")).toBeNull();
    } finally {
      useCrewProfiles.setState({ global: prevProfiles.global, projects: prevProfiles.projects });
    }
  });

  it("surfaces HTTP 404/400 start failures honestly (no fake success), hydrates cloud live_provider, streams live captions, reverts failed mute, and aborts SSE on stop/unmount/double-start", async () => {
    const startSpy = vi.spyOn(api, "voiceLiveStart")
      .mockRejectedValueOnce(new ApiFailure("not_found", "Live endpoint missing", 404));
    const view = render(<LiveVoiceCallOverlay threadId={thread.id} projectId={thread.project_id} />);

    // 1. HTTP 404 MUST surface real error banner instead of faking local-preview success.
    const ok404 = await act(async () => useLiveVoiceCallStore.getState().startCall({ threadId: thread.id }));
    expect(ok404).toBe(false);
    expect(useLiveVoiceCallStore.getState()).toMatchObject({ status: "error", sessionId: null, error: "Live endpoint missing" });
    expect(screen.getByTestId("live-call-error")).toHaveTextContent("Live endpoint missing");

    // 2. refreshLiveStatus hydrates configured cloud provider (openai_realtime) without hardcoding local_hybrid.
    vi.spyOn(api, "voiceLiveStatus").mockResolvedValue({
      active: false, session_id: null, provider: "openai_realtime", thread_id: null,
      locale: "en-US", tools: [], screen_frames_enabled: false, key_configured: true, muted: false,
      last_announcement: null, error: null,
    });
    await act(async () => { await useLiveVoiceCallStore.getState().refreshLiveStatus(); });
    expect(useLiveVoiceCallStore.getState()).toMatchObject({ provider: "openai_realtime", keyConfigured: true });

    // 3. Live SSE subscription streams UserTranscript + AssistantText deltas + mute revert + AbortController cleanup.
    const signals: AbortSignal[] = [];
    let activeHandlers: LiveVoiceStreamHandlers | null = null;
    vi.spyOn(api, "subscribeVoiceLiveStream").mockImplementation((handlers, signal) => {
      activeHandlers = handlers;
      if (signal) signals.push(signal);
      return () => undefined;
    });
    startSpy.mockResolvedValue({
      active: true, session_id: "live-cloud-1", provider: "openai_realtime", thread_id: thread.id,
      locale: "en-US", tools: ["delegate_task"], screen_frames_enabled: false, key_configured: true,
      muted: false, last_announcement: null, error: null,
    });
    vi.spyOn(api, "voiceLiveStop").mockResolvedValue({ stopped: true, session_id: "live-cloud-1" });

    const started = await act(async () => useLiveVoiceCallStore.getState().startCall({ threadId: thread.id }));
    expect(started).toBe(true);
    expect(useLiveVoiceCallStore.getState().provider).toBe("openai_realtime");
    expect(signals).toHaveLength(1);
    expect(signals[0]?.aborted).toBe(false);

    act(() => {
      activeHandlers?.onEvent?.({ type: "user_transcript", text: "Check deploy", is_final: true });
    });
    expect(useLiveVoiceCallStore.getState()).toMatchObject({ userCaption: "Check deploy", status: "thinking" });
    expect(screen.getByTestId("live-call-user-caption")).toHaveTextContent("You:Check deploy");

    act(() => {
      activeHandlers?.onEvent?.({ type: "assistant_text", text: "Deploy ", is_final: false });
      activeHandlers?.onEvent?.({ type: "assistant_text", text: "is green.", is_final: false });
    });
    expect(useLiveVoiceCallStore.getState()).toMatchObject({ assistantCaption: "Deploy is green.", status: "speaking" });
    expect(screen.getByTestId("live-call-assistant-caption")).toHaveTextContent("Assistant:Deploy is green.");

    // Failed mute reverts micMuted and surfaces real error banner!
    vi.spyOn(api, "voiceLiveMute").mockRejectedValueOnce(new ApiFailure("invalid_input", "Mute rejected by daemon", 400));
    const muteOk = await act(async () => useLiveVoiceCallStore.getState().toggleMute());
    expect(muteOk).toBe(false);
    expect(useLiveVoiceCallStore.getState()).toMatchObject({ micMuted: false, error: "Mute rejected by daemon" });
    expect(screen.getByTestId("live-call-error")).toHaveTextContent("Mute rejected by daemon");

    // Double-start aborts first AbortController cleanly before opening second stream.
    await act(async () => { await useLiveVoiceCallStore.getState().startCall({ threadId: thread.id }); });
    expect(signals).toHaveLength(2);
    expect(signals[0]?.aborted).toBe(true);
    expect(signals[1]?.aborted).toBe(false);

    // Non-explicit hydrateProvider never clobbers active call or sets providerExplicit; SSE status(active:false) & onClose end call cleanly.
    act(() => useLiveVoiceCallStore.getState().hydrateProvider("local_hybrid"));
    expect(useLiveVoiceCallStore.getState()).toMatchObject({ provider: "openai_realtime", providerExplicit: false });
    act(() => activeHandlers?.onEvent?.({ type: "status", status: { active: false, session_id: null, provider: "openai_realtime", thread_id: null, locale: "en-US", tools: [], screen_frames_enabled: false, key_configured: true, muted: false, last_announcement: null, error: null } }));
    expect(useLiveVoiceCallStore.getState()).toMatchObject({ active: false, status: "idle", sessionId: null });

    // refreshLiveStatus surfaces errored active session as "error", and clean SSE EOF reconciles inactive daemon session.
    vi.spyOn(api, "voiceLiveStatus").mockResolvedValueOnce({ active: true, session_id: "live-err", provider: "openai_realtime", thread_id: thread.id, locale: "en-US", tools: [], screen_frames_enabled: false, key_configured: true, muted: false, last_announcement: null, error: "Mic disconnected" });
    await act(async () => { await useLiveVoiceCallStore.getState().refreshLiveStatus(); });
    expect(useLiveVoiceCallStore.getState()).toMatchObject({ active: true, status: "error", error: "Mic disconnected" });

    await act(async () => { await useLiveVoiceCallStore.getState().startCall({ threadId: thread.id }); });
    vi.spyOn(api, "voiceLiveStatus").mockResolvedValueOnce({ active: false, session_id: null, provider: "openai_realtime", thread_id: null, locale: "en-US", tools: [], screen_frames_enabled: false, key_configured: true, muted: false, last_announcement: null, error: null });
    await act(async () => { activeHandlers?.onClose?.(); await Promise.resolve(); });
    await waitFor(() => expect(useLiveVoiceCallStore.getState()).toMatchObject({ active: false, status: "idle" }));

    // Unmounting last overlay aborts active AbortController cleanly.
    await act(async () => { await useLiveVoiceCallStore.getState().startCall({ threadId: thread.id }); });
    view.unmount();
    expect(signals.at(-1)?.aborted).toBe(true);
  });

  it("ComposerStartVoiceButton uses onStartCall when idle, guards duplicate concurrent clicks, and calls stopCall when active", async () => {
    const user = userEvent.setup();
    let releaseStart!: () => void;
    const onStartCall = vi.fn(() => new Promise<void>((resolve) => { releaseStart = resolve; }));
    const startCallSpy = vi.spyOn(useLiveVoiceCallStore.getState(), "startCall");
    const stopCallSpy = vi.spyOn(useLiveVoiceCallStore.getState(), "stopCall").mockResolvedValue(undefined);
    const { rerender } = render(<ComposerStartVoiceButton onStartCall={onStartCall} />);
    const btn = screen.getByTestId("composer-start-voice-btn");
    await user.click(btn);
    await user.click(btn);
    expect(onStartCall).toHaveBeenCalledTimes(1);
    expect(startCallSpy).not.toHaveBeenCalled();
    await act(async () => { releaseStart(); await Promise.resolve(); });
    act(() => useLiveVoiceCallStore.setState({ active: true, status: "listening", threadId: "t-voice" }));
    rerender(<ComposerStartVoiceButton disabled onStartCall={onStartCall} />);
    expect(btn).toBeEnabled();
    await user.click(btn);
    expect(stopCallSpy).toHaveBeenCalledTimes(1);
    expect(onStartCall).toHaveBeenCalledTimes(1);
  });

  it("aligns Done label-in-name, returns focus on Done/voiceError dismissal without stealing external focus, avoids duplicate aria-describedby, and hands off overlay focus for onStartCall", async () => {
    const user = userEvent.setup();
    const recs = installFakeSpeechRec();
    const insert = vi.fn();
    let finishStart!: () => void;
    const onStartCall = vi.fn(() => new Promise<void>((resolve) => {
      finishStart = () => {
        useLiveVoiceCallStore.setState({ active: true, threadId: thread.id, status: "listening" });
        resolve();
      };
    }));
    render(
      <form>
        <div className="lvo-overlay"><button type="button">Mute microphone</button></div>
        <ComposerDictationBar threadId={thread.id} onInsertTranscript={insert} />
        <textarea aria-label="Message" />
        <ComposerDictateButton threadId={thread.id} onInsertTranscript={insert} />
        <ComposerStartVoiceButton threadId={thread.id} onStartCall={onStartCall} />
      </form>,
    );
    const editor = screen.getByRole("textbox", { name: "Message" });
    const mic = screen.getByTestId("composer-dictate-btn");

    // OC-10: no duplicate aria-describedby in idle, active, hold, or salvageable states.
    expect(mic).not.toHaveAttribute("aria-describedby");
    act(() => {
      useDictationStore.getState().startDictation(thread.id, "toggle");
      recs[0]!.onresult?.({ results: [{ 0: { transcript: "Hello world" } }] });
    });
    expect(mic).not.toHaveAttribute("aria-describedby");
    act(() => { useDictationStore.getState().promoteToHold(); });
    expect(mic).not.toHaveAttribute("aria-describedby");

    // OC-08 & OC-09: Done starts with visible label "Done" and returns focus to composer field.
    const doneBtn = screen.getByRole("button", { name: "Done, insert dictation" });
    expect(doneBtn.getAttribute("aria-label")).toMatch(/^Done\b/);
    await user.click(doneBtn);
    expect(insert).toHaveBeenCalledWith("Hello world");
    expect(editor).toHaveFocus();

    // OC-09: voiceError unmounting focused Pause moves focus to Cancel; dismissing returns focus to mic.
    act(() => {
      useDictationStore.setState({ active: true, paused: false, starting: false, mode: "toggle", threadId: thread.id, usedVoiceStore: true, error: null, interimText: "", committedPrefix: "" });
      useVoiceStore.setState({ error: null });
    });
    screen.getByRole("button", { name: "Pause dictation" }).focus();
    act(() => { useVoiceStore.setState({ error: "Audio input unavailable" }); });
    const cancelBtn = screen.getByRole("button", { name: "Cancel dictation" });
    expect(cancelBtn).toHaveFocus();
    await user.click(cancelBtn);
    expect(mic).toHaveFocus();

    // OC-09: external focus is never stolen when voiceError appears or dictation cancels.
    act(() => {
      useDictationStore.setState({ active: true, paused: false, starting: false, mode: "toggle", threadId: thread.id, usedVoiceStore: true, error: null });
      useVoiceStore.setState({ error: null });
    });
    editor.focus();
    act(() => { useVoiceStore.setState({ error: "Audio input unavailable" }); });
    expect(editor).toHaveFocus();
    act(() => { useDictationStore.getState().cancelDictation(); });
    expect(editor).toHaveFocus();

    // OC-11: keyboard Start voice chat with onStartCall hands focus to overlay, unless user blurs away.
    const trigger = screen.getByRole("button", { name: "Start voice chat" });
    trigger.focus();
    await user.keyboard("{Enter}");
    await act(async () => { finishStart(); });
    expect(screen.getByRole("button", { name: "Mute microphone" })).toHaveFocus();

    act(() => { useLiveVoiceCallStore.getState().reset(); });
    trigger.focus();
    await user.keyboard("{Enter}");
    editor.focus();
    await act(async () => { finishStart(); });
    expect(editor).toHaveFocus();
  });
});
