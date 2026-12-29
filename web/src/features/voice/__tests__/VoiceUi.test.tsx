import { act, cleanup, fireEvent, render, screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { api } from "../../../api/client";
import { matchesVoiceHotkey } from "../api/voiceBridge";
import { validateVoiceHotkey } from "../api/voiceHotkey";
import { useVoiceStore } from "../state/voiceStore";
import { ComposerVoiceButton, ComposerVoiceTray } from "../ui/composer/ComposerVoiceControls";
import { FloatingVoicePill } from "../ui/FloatingVoicePill";
import { VoiceRuntime } from "../ui/VoiceRuntime";

describe("Voice UI components", () => {
  beforeEach(() => {
    useVoiceStore.getState().reset();
    vi.restoreAllMocks();
  });

  afterEach(() => {
    cleanup();
    useVoiceStore.getState().reset();
    vi.stubGlobal("__ORBYN_PREVIEWS__", true);
    vi.restoreAllMocks();
  });

  it("keeps ComposerVoiceButton enabled when computerUseEnabled is false and renders ComposerVoiceTray", async () => {
    const user = userEvent.setup();
    const startSpy = vi.spyOn(api, "voiceStart").mockResolvedValue({
      session_id: "vs-ui-1",
      listening: true,
      engine: "builtin_sherpa",
      ready: true,
      error: null,
    });
    const stopSpy = vi.spyOn(api, "voiceStop").mockResolvedValue({
      stopped: true,
      session_id: "vs-ui-1",
      last_transcript: "Run the test suite",
    });
    const startRunSpy = vi.spyOn(api, "startRun").mockResolvedValue({
      id: "r-1",
      thread_id: "t-1",
      state: "running",
      prompt: "Run the test suite",
      created_at: "2026-12-16T00:00:00Z",
    } as never);
    vi.spyOn(api, "subscribeVoiceStream").mockImplementation(() => () => undefined);

    useVoiceStore.setState({
      voiceEnabled: true,
      modelReady: true,
      computerUseEnabled: false,
    });

    render(
      <>
        <ComposerVoiceTray threadId="t-1" />
        <ComposerVoiceButton threadId="t-1" />
      </>,
    );

    const micButton = screen.getByRole("button", { name: "Talk to Chief of Staff" });
    expect(micButton).toBeEnabled();
    expect(micButton).toHaveAttribute("aria-pressed", "false");
    expect(screen.queryByRole("region", { name: "Streaming Voice capture" })).toBeNull();

    await user.click(micButton);
    await act(async () => {
      for (let i = 0; i < 6; i += 1) await Promise.resolve();
    });
    expect(startSpy).toHaveBeenCalledWith({ thread_id: "t-1" });
    expect(micButton).toHaveAttribute("aria-pressed", "true");
    expect(micButton).toHaveAttribute("data-listening", "true");

    const tray = screen.getByRole("region", { name: "Streaming Voice capture" });
    expect(tray).toHaveTextContent("Listening for Chief of Staff…");

    act(() => {
      useVoiceStore.getState().handleTranscriptEvent({
        session_id: "vs-ui-1",
        text: "Run the test suite",
        is_final: false,
        vad_active: true,
      });
    });
    expect(tray).toHaveTextContent("Run the test suite");

    await user.click(screen.getByRole("button", { name: "Stop & send" }));
    await act(async () => {
      for (let i = 0; i < 6; i += 1) await Promise.resolve();
    });
    expect(stopSpy).toHaveBeenCalledTimes(1);
    expect(startRunSpy).toHaveBeenCalledWith("t-1", "Run the test suite", []);
  });

  it("renders FloatingVoicePill with Mochi BotFace, active window toggle gating, and Pause/Stop/Close actions", async () => {
    const user = userEvent.setup();
    const stopSpy = vi.spyOn(api, "voiceStop").mockResolvedValue({
      stopped: true,
      session_id: "vs-pill-1",
      last_transcript: "Review open PRs",
    });
    const startRunSpy = vi.spyOn(api, "startRun").mockResolvedValue({
      id: "r-2",
      thread_id: "t-2",
      state: "running",
      prompt: "Review open PRs",
      created_at: "2026-12-16T00:00:00Z",
    } as never);

    useVoiceStore.setState({
      voiceEnabled: true,
      modelReady: true,
      floatingPillEnabled: true,
      pillOpen: true,
      phase: "listening",
      vadActive: true,
      partialText: "Review open PRs",
      activeSessionId: "vs-pill-1",
      activeThreadId: "t-2",
      computerUseEnabled: false,
      includeActiveWindow: false,
    });

    render(<FloatingVoicePill />);

    const region = screen.getByRole("region", { name: "Chief of Staff Voice" });
    expect(region).toBeInTheDocument();
    expect(screen.getByText("Listening")).toBeVisible();
    expect(screen.getByText("Option+Shift+Space")).toBeVisible();
    expect(screen.getByText("Review open PRs")).toBeVisible();

    const botImg = screen.getByRole("img", { name: "Chief of Staff" });
    expect(botImg).toHaveAttribute("data-role", "chief_of_staff");
    expect(botImg).toHaveAttribute("data-face-style", "mochi");
    expect(botImg).toHaveAttribute("data-state", "working");

    const windowChip = screen.getByRole("button", { name: /Include active window/i });
    expect(windowChip).toBeEnabled();
    expect(windowChip).toHaveAttribute("title", "Attach active window context");
    await user.click(windowChip);
    expect(useVoiceStore.getState().includeActiveWindow).toBe(true);
    expect(windowChip).toHaveAttribute("aria-pressed", "true");
    expect(windowChip).toHaveAttribute("title", "Active window context will be attached");

    await user.click(screen.getByRole("button", { name: "Pause" }));
    await act(async () => {
      for (let i = 0; i < 6; i += 1) await Promise.resolve();
    });
    expect(stopSpy).toHaveBeenCalledTimes(1);
    expect(useVoiceStore.getState().paused).toBe(true);
    expect(screen.getByRole("button", { name: "Resume" })).toBeVisible();

    vi.spyOn(api, "subscribeVoiceStream").mockImplementation(() => () => undefined);
    vi.spyOn(api, "voiceStart").mockResolvedValueOnce({
      session_id: "vs-pill-2", listening: true, engine: "os_native", ready: true,
    });
    stopSpy.mockResolvedValueOnce({ stopped: true, session_id: "vs-pill-2", last_transcript: "Review open PRs" });
    await user.click(screen.getByRole("button", { name: "Resume" }));
    expect(useVoiceStore.getState().activeSessionId).toBe("vs-pill-2");
    await user.click(screen.getByRole("button", { name: "Stop" }));
    await act(async () => {
      for (let i = 0; i < 6; i += 1) await Promise.resolve();
    });
    expect(stopSpy).toHaveBeenCalledTimes(2);
    expect(startRunSpy).toHaveBeenCalledWith("t-2", "Review open PRs", []);

    await user.click(screen.getByRole("button", { name: "Close" }));
    await act(async () => {
      for (let i = 0; i < 6; i += 1) await Promise.resolve();
    });
    expect(useVoiceStore.getState().pillOpen).toBe(false);
  });

  it("wires Option+Space in-app hotkey in VoiceRuntime", async () => {
    vi.spyOn(api, "pluginsOverview").mockResolvedValue({
      plugins: [],
      computer_use: { enabled: false, mode: "off", pointer_pause: true, double_esc_abort: true },
      voice: {
        enabled: true,
        engine: "builtin_sherpa",
        hotkey: "Option+Space",
        floating_pill: true,
        tts_replies: false,
        include_active_window_default: false,
        mode: "dictation",
        live_provider: "local_hybrid",
      },
    });
    vi.spyOn(api, "voiceStatus").mockResolvedValue({
      ready: true,
      engine: "builtin_sherpa",
      model_installed: true,
      listening: false,
    });
    vi.spyOn(api, "subscribeVoiceStream").mockImplementation(() => () => undefined);
    const startSpy = vi.spyOn(api, "voiceStart").mockResolvedValue({
      session_id: "vs-rt-1",
      listening: true,
      engine: "builtin_sherpa",
      ready: true,
      error: null,
    });

    render(<VoiceRuntime />);
    await vi.waitFor(() => expect(useVoiceStore.getState().modelReady).toBe(true));

    await act(async () => {
      fireEvent.keyDown(window, { code: "Space", key: " ", altKey: true });
      await Promise.resolve();
    });
    expect(useVoiceStore.getState().pillOpen).toBe(true);
    expect(useVoiceStore.getState().phase).toBe("listening");
    expect(startSpy).toHaveBeenCalledTimes(1);
  });

  it("ignores the Option+Space hotkey in VoiceRuntime when no ASR backend is ready", async () => {
    vi.spyOn(api, "pluginsOverview").mockResolvedValue({
      plugins: [],
      computer_use: { enabled: false, mode: "off", pointer_pause: true, double_esc_abort: true },
      voice: {
        enabled: true,
        engine: "builtin_sherpa",
        hotkey: "Option+Space",
        floating_pill: true,
        tts_replies: false,
        include_active_window_default: false,
        mode: "dictation",
        live_provider: "local_hybrid",
      },
    });
    vi.spyOn(api, "voiceStatus").mockResolvedValue({
      ready: false,
      engine: "builtin_sherpa",
      model_installed: false,
      listening: false,
      error: "The built-in speech recognizer is unavailable in this build.",
    });
    vi.spyOn(api, "subscribeVoiceStream").mockImplementation(() => () => undefined);
    const startSpy = vi.spyOn(api, "voiceStart");

    render(<VoiceRuntime />);
    await vi.waitFor(() => expect(useVoiceStore.getState().voiceEnabled).toBe(true));
    expect(useVoiceStore.getState().modelReady).toBe(false);

    await act(async () => {
      fireEvent.keyDown(window, { code: "Space", key: " ", altKey: true });
      await Promise.resolve();
    });
    expect(startSpy).not.toHaveBeenCalled();
    expect(useVoiceStore.getState().pillOpen).toBe(false);
  });

  it("keeps ComposerVoiceTray visible on is_final when floatingPillEnabled is false and allows Send or Dismiss", async () => {
    const user = userEvent.setup();
    useVoiceStore.setState({
      voiceEnabled: true,
      modelReady: true,
      floatingPillEnabled: false,
      phase: "listening",
      activeSessionId: "vs-tray-1",
      activeThreadId: "t-tray",
    });

    render(<ComposerVoiceTray threadId="t-tray" />);

    act(() => {
      useVoiceStore.getState().handleTranscriptEvent({
        session_id: "vs-tray-1",
        text: "Finalized dictation",
        is_final: true,
        vad_active: false,
      });
    });

    expect(useVoiceStore.getState().phase).toBe("idle");
    const tray = screen.getByRole("region", { name: "Streaming Voice capture" });
    expect(tray).toBeVisible();
    expect(tray).toHaveTextContent("Finalized dictation");
    expect(screen.getByRole("button", { name: "Send" })).toBeEnabled();

    await user.click(screen.getByRole("button", { name: "Dismiss" }));
    await act(async () => {
      await Promise.resolve();
    });
    expect(useVoiceStore.getState().finalText).toBe("");
    expect(screen.queryByRole("region", { name: "Streaming Voice capture" })).toBeNull();
  });

  it("closes FloatingVoicePill cleanly even when phase is thinking, and gates Voice UI on canSendPersonKey", async () => {
    const user = userEvent.setup();
    useVoiceStore.setState({
      voiceEnabled: true,
      modelReady: true,
      floatingPillEnabled: true,
      pillOpen: true,
      phase: "thinking",
      finalText: "Stuck thinking",
    });

    const { rerender } = render(
      <>
        <FloatingVoicePill />
        <ComposerVoiceButton threadId="t-gate" />
      </>,
    );

    expect(screen.getByRole("region", { name: "Chief of Staff Voice" })).toBeVisible();
    await user.click(screen.getByRole("button", { name: "Close" }));
    await act(async () => {
      await Promise.resolve();
    });
    expect(useVoiceStore.getState().pillOpen).toBe(false);
    expect(useVoiceStore.getState().phase).toBe("idle");
    expect(screen.queryByRole("region", { name: "Chief of Staff Voice" })).toBeNull();

    vi.stubGlobal("__ORBYN_PREVIEWS__", false);
    rerender(
      <>
        <FloatingVoicePill />
        <ComposerVoiceButton threadId="t-gate" />
      </>,
    );
    expect(screen.getByRole("button", { name: "Talk to Chief of Staff" })).toBeDisabled();
  });

  it("refreshes and matches custom voice hotkey on orbyn:plugins-updated", async () => {
    const overviewSpy = vi
      .spyOn(api, "pluginsOverview")
      .mockResolvedValueOnce({
        plugins: [],
        computer_use: { enabled: false, mode: "off", pointer_pause: true, double_esc_abort: true },
        voice: {
          enabled: true,
          engine: "builtin_sherpa",
          hotkey: "Option+Space",
          floating_pill: true,
          tts_replies: false,
          include_active_window_default: false,
          mode: "dictation",
          live_provider: "local_hybrid",
        },
      })
      .mockResolvedValueOnce({
        plugins: [],
        computer_use: { enabled: false, mode: "off", pointer_pause: true, double_esc_abort: true },
        voice: {
          enabled: true,
          engine: "builtin_sherpa",
          hotkey: "Command+Shift+V",
          floating_pill: true,
          tts_replies: false,
          include_active_window_default: false,
          mode: "dictation",
          live_provider: "local_hybrid",
        },
      });
    vi.spyOn(api, "voiceStatus").mockResolvedValue({
      ready: true,
      engine: "builtin_sherpa",
      model_installed: true,
      listening: false,
    });
    vi.spyOn(api, "subscribeVoiceStream").mockImplementation(() => () => undefined);
    const startSpy = vi.spyOn(api, "voiceStart").mockResolvedValue({
      session_id: "vs-hotkey",
      listening: true,
      engine: "builtin_sherpa",
      ready: true,
      error: null,
    });

    render(<VoiceRuntime />);
    await vi.waitFor(() => expect(overviewSpy).toHaveBeenCalledTimes(1));

    await act(async () => {
      window.dispatchEvent(new CustomEvent("orbyn:plugins-updated"));
      await Promise.resolve();
      await Promise.resolve();
    });
    await vi.waitFor(() => expect(useVoiceStore.getState().hotkey).toBe("Command+Shift+V"));

    await act(async () => {
      fireEvent.keyDown(window, { code: "KeyV", key: "v", metaKey: true, shiftKey: true });
      await Promise.resolve();
    });
    expect(startSpy).toHaveBeenCalledTimes(1);
    expect(useVoiceStore.getState().pillOpen).toBe(true);
  });

  it("hides composer and shell voice triggers when no ASR backend is ready", () => {
    useVoiceStore.setState({
      voiceEnabled: true,
      modelReady: false,
      floatingPillEnabled: true,
      pillOpen: true,
      phase: "listening",
    });
    const view = render(
      <>
        <ComposerVoiceButton threadId="t-1" />
        <FloatingVoicePill />
        <ComposerVoiceTray threadId="t-1" />
      </>,
    );
    expect(screen.queryByRole("button", { name: "Talk to Chief of Staff" })).toBeNull();
    expect(screen.queryByRole("region", { name: "Chief of Staff Voice" })).toBeNull();

    act(() => {
      useVoiceStore.setState({ modelReady: true });
    });
    view.rerender(
      <>
        <ComposerVoiceButton threadId="t-1" />
        <FloatingVoicePill />
        <ComposerVoiceTray threadId="t-1" />
      </>,
    );
    expect(screen.getByRole("button", { name: "Talk to Chief of Staff" })).toBeVisible();
    expect(screen.getByRole("region", { name: "Chief of Staff Voice" })).toBeVisible();
  });

  it("validates in-app shortcut format before saving", () => {
    expect(validateVoiceHotkey("Option+Shift+Space")).toBeNull();
    expect(validateVoiceHotkey("Option+Space")).toBeNull();
    expect(validateVoiceHotkey("Command+Shift+V")).toBeNull();
    expect(validateVoiceHotkey("   ")).toBe("Voice shortcut must not be empty.");
    expect(validateVoiceHotkey("Space")).toMatch(/modifier/i);
    expect(validateVoiceHotkey("Option+Banana")).toMatch(/not supported/i);
    expect(validateVoiceHotkey("Option++Space")).toContain("Option+Shift+Space");
    expect(validateVoiceHotkey("Option+Shift")).toContain("Option+Shift+Space");
    expect(validateVoiceHotkey("Option+Space+V")).toContain("Option+Shift+Space");
    expect(validateVoiceHotkey("Option+Shift")).not.toContain("Option+Space.");
  });

  it("accepts only shortcut keys the matcher can trigger", () => {
    const namedKeys: Array<[string, KeyboardEventInit]> = [
      ["Space", { key: " ", code: "Space" }], ["Esc", { key: "Escape", code: "Escape" }],
      ["Escape", { key: "Escape", code: "Escape" }], ["Enter", { key: "Enter", code: "Enter" }],
      ["Tab", { key: "Tab", code: "Tab" }], ["Backspace", { key: "Backspace", code: "Backspace" }],
      ["Delete", { key: "Delete", code: "Delete" }], ["Insert", { key: "Insert", code: "Insert" }],
      ["Home", { key: "Home", code: "Home" }], ["End", { key: "End", code: "End" }],
      ["PageUp", { key: "PageUp", code: "PageUp" }], ["PageDown", { key: "PageDown", code: "PageDown" }],
      ["ArrowUp", { key: "ArrowUp", code: "ArrowUp" }], ["ArrowDown", { key: "ArrowDown", code: "ArrowDown" }],
      ["ArrowLeft", { key: "ArrowLeft", code: "ArrowLeft" }], ["ArrowRight", { key: "ArrowRight", code: "ArrowRight" }],
      ...Array.from("abcdefghijklmnopqrstuvwxyz", (letter): [string, KeyboardEventInit] => [letter.toUpperCase(), { key: letter, code: `Key${letter.toUpperCase()}` }]),
      ...Array.from("0123456789", (digit): [string, KeyboardEventInit] => [digit, { key: digit, code: `Digit${digit}` }]),
      ...Array.from({ length: 24 }, (_, index): [string, KeyboardEventInit] => [`F${index + 1}`, { key: `F${index + 1}`, code: `F${index + 1}` }]),
    ];
    for (const [keyName, init] of namedKeys) {
      const hotkey = `Option+${keyName}`;
      expect(validateVoiceHotkey(hotkey), hotkey).toBeNull();
      expect(matchesVoiceHotkey(new KeyboardEvent("keydown", { ...init, altKey: true }), hotkey), hotkey).toBe(true);
    }
    for (const unsupported of ["Return", "Up", "Down", "Left", "Right", "F01", "F25", "F0", "Banana"]) {
      expect(validateVoiceHotkey(`Option+${unsupported}`), unsupported).not.toBeNull();
    }
  });

  it("keeps the mic button visible in setup-needed state when enabled but not ready and opens guidance tray on click", async () => {
    const user = userEvent.setup();
    useVoiceStore.setState({
      voiceEnabled: true,
      modelReady: false,
      error: null,
    });

    render(
      <>
        <ComposerVoiceButton threadId="t-setup" />
        <ComposerVoiceTray threadId="t-setup" />
      </>,
    );

    const micBtn = screen.getByRole("button", { name: "Set up Streaming Voice" });
    expect(micBtn).toBeVisible();
    expect(micBtn).toHaveAttribute("data-setup-needed", "true");

    await user.click(micBtn);
    const tray = screen.getByRole("region", { name: "Streaming Voice capture" });
    expect(tray).toBeVisible();
    expect(tray).toHaveTextContent(/Speech recognition needs setup/i);
  });

  it("configures Push to talk mode on the native global hotkey when voice.mode is push_to_talk", async () => {
    const invoke = vi.fn(async (command: string, args?: Record<string, unknown>) => {
      if (command === "voice_configure_hotkey") {
        return { registered: true, hotkey: args?.hotkey ?? "", push_to_talk: Boolean(args?.pushToTalk) };
      }
      if (command === "voice_status") {
        return { ready: true, listening: false, model_installed: true, engine: "os_native" };
      }
      return 1;
    });
    (window as unknown as { __TAURI_INTERNALS__: unknown }).__TAURI_INTERNALS__ = {
      invoke,
      transformCallback: () => 1,
      unregisterCallback: vi.fn(),
    };
    vi.spyOn(api, "pluginsOverview").mockResolvedValue({
      plugins: [],
      computer_use: { enabled: false, mode: "off", pointer_pause: true, double_esc_abort: true },
      voice: {
        enabled: true,
        engine: "os_native",
        hotkey: "Option+Shift+Space",
        floating_pill: true,
        tts_replies: false,
        include_active_window_default: false,
        mode: "push_to_talk",
        live_provider: "local_hybrid",
      },
    });
    vi.spyOn(api, "subscribeVoiceStream").mockImplementation(() => () => undefined);

    render(<VoiceRuntime />);
    await vi.waitFor(() =>
      expect(invoke).toHaveBeenCalledWith("voice_configure_hotkey", {
        hotkey: "Option+Shift+Space",
        pushToTalk: true,
      }),
    );

    delete (window as unknown as { __TAURI_INTERNALS__?: unknown }).__TAURI_INTERNALS__;
  });

  it("omits Apple Speech Recognition from setup guidance on non-macOS clients", async () => {
    const user = userEvent.setup();
    const platformSpy = vi.spyOn(navigator, "platform", "get").mockReturnValue("Win32");
    try {
      useVoiceStore.setState({ voiceEnabled: true, modelReady: false, error: null });
      render(
        <>
          <ComposerVoiceButton threadId="t-win" />
          <ComposerVoiceTray threadId="t-win" />
        </>,
      );
      await user.click(screen.getByRole("button", { name: "Set up Streaming Voice" }));
      const alert = screen.getByRole("alert");
      expect(alert).toHaveTextContent(/install a local speech recognition model/i);
      expect(alert).not.toHaveTextContent(/Apple Speech Recognition/i);
    } finally {
      platformSpy.mockRestore();
    }
  });

  it("exposes active listening state on menuitem variant and restores focus on tray dismiss", async () => {
    const user = userEvent.setup();
    vi.spyOn(api, "voiceStop").mockResolvedValue({
      stopped: true,
      session_id: null,
      last_transcript: null,
    });
    useVoiceStore.setState({
      voiceEnabled: true,
      modelReady: true,
      phase: "listening",
      activeThreadId: "t-a11y",
      partialText: "Check logs",
      error: null,
    });

    const { rerender } = render(
      <div className="composer">
        <ComposerVoiceTray threadId="t-a11y" />
        <textarea aria-label="Message" />
        <ComposerVoiceButton threadId="t-a11y" menu />
      </div>,
    );

    const menuItem = screen.getByRole("menuitem", { name: "Stop talking to Chief of Staff" });
    expect(menuItem).toHaveAttribute("data-listening", "true");
    const region = screen.getByRole("region", { name: "Streaming Voice capture" });
    expect(region.querySelector('[role="status"]')).toHaveTextContent("Check logs");
    expect(screen.getByRole("button", { name: "Dismiss" }).closest('[role="status"]')).toBeNull();

    const dismissBtn = screen.getByRole("button", { name: "Dismiss" });
    dismissBtn.focus();
    await user.click(dismissBtn);
    await act(async () => { await Promise.resolve(); });
    expect(screen.queryByRole("region", { name: "Streaming Voice capture" })).toBeNull();
    expect(document.activeElement).toBe(screen.getByRole("textbox", { name: "Message" }));

    // Direct unmount while focused also restores focus to composer
    act(() => { useVoiceStore.setState({ phase: "listening", activeThreadId: "t-a11y", partialText: "Direct unmount" }); });
    screen.getByRole("button", { name: "Dismiss" }).focus();
    rerender(
      <div className="composer">
        {null}
        <textarea aria-label="Message" />
        <ComposerVoiceButton threadId="t-a11y" menu />
      </div>,
    );
    expect(document.activeElement).toBe(screen.getByRole("textbox", { name: "Message" }));
  });
});
