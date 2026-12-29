import { mockSmartDraft } from "./smart/smartFixture";
import { act, cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { api } from "../../../api/client";
import type { Thread } from "../../../api/types";
import { useGlobalKeys } from "../../../app/shell/keys";
import { useComposerChips } from "../../../product/state/composerChipStore";
import { useModelStore } from "../../../product/state/modelStore";
import { useUi } from "../../../product/state/ui";
import { useWorkspace } from "../../../product/state/workspace";
import { Composer } from "../../thread/composer/Composer";
import { installComposerTransport } from "../../thread/composer/support/composerTransport";
import * as bridge from "../api/voiceBridge";
import { useDictationStore } from "../state/dictationStore";
import { useVoiceStore } from "../state/voiceStore";
import { VoiceRuntime, isNativeVoiceHotkeyRegistered } from "../ui/VoiceRuntime";

const thread: Thread = {
  id: "t-voice-1",
  project_id: "p-1",
  title: "Voice thread",
  engine: "claude",
  model: "opus",
  cwd: "/repo",
  worktree: null,
  skill_profile: null,
  scratch: false,
  active_run: null,
  last_run_state: null,
  created_at: "2026-12-16T00:00:00Z",
  updated_at: "2026-12-16T00:00:00Z",
};

function GlobalKeysHarness() {
  useGlobalKeys({ name: "thread", id: thread.id });
  return null;
}

describe("Voice shell & composer integration", () => {
  beforeEach(() => {
    useVoiceStore.getState().reset();
    useVoiceStore.setState({ voiceEnabled: true, modelReady: true });
    useComposerChips.setState({ chips: {}, reviewDrafts: {} });
    useModelStore.setState(useModelStore.getInitialState(), true);
    useUi.setState({ drafts: {} });
    useWorkspace.setState({ approvals: { data: [], error: null, loading: false } });
    installComposerTransport({ threads: { [thread.id]: thread } });
  });

  afterEach(() => {
    localStorage.removeItem("orbyn.voice.smart.v1." + thread.project_id);
    cleanup();
    useDictationStore.getState().reset();
    useVoiceStore.getState().reset();
    vi.stubGlobal("__ORBYN_PREVIEWS__", true);
    vi.restoreAllMocks();
  });

  it("renders a single unified LiveVoiceHeader without duplicate ComposerVoiceTray inside Composer, keeping tray only for setup notices", async () => {
    vi.spyOn(api, "subscribeVoiceStream").mockImplementation(() => () => undefined);
    vi.spyOn(api, "voiceStart").mockResolvedValue({
      session_id: "vs-comp-1",
      listening: true,
      engine: "builtin_sherpa",
      ready: true,
      error: null,
    });

    render(<Composer thread={thread} engine={null} showContext />);

    fireEvent.click(screen.getByRole("button", { name: "Composer actions" }));
    const micButton = screen.getByRole("menuitem", { name: "Talk to Chief of Staff" });
    expect(micButton).toBeEnabled();
    expect(screen.queryByTestId("live-voice-header")).toBeNull();
    expect(screen.queryByRole("region", { name: "Streaming Voice capture" })).toBeNull();

    await act(async () => {
      await useVoiceStore.getState().startListening(thread.id);
    });

    act(() => {
      useVoiceStore.getState().handleTranscriptEvent({
        session_id: "vs-comp-1",
        text: "Check the failing tests",
        is_final: false,
        vad_active: true,
      });
    });

    const header = screen.getByTestId("live-voice-header");
    expect(header).toBeVisible();
    expect(header).toHaveTextContent("Check the failing tests");
    expect(screen.getByRole("button", { name: "Stop & send" })).toBeEnabled();
    // Duplicate ComposerVoiceTray must never stack beneath LiveVoiceHeader.
    expect(screen.queryByRole("region", { name: "Streaming Voice capture" })).toBeNull();

    // When modelReady is false and setup guidance error is set, ComposerVoiceTray shows the setup notice.
    act(() => {
      useVoiceStore.setState({
        phase: "idle",
        modelReady: false,
        partialText: "",
        finalText: "",
        error: "Speech recognition needs setup.",
      });
    });
    expect(screen.queryByTestId("live-voice-header")).toBeNull();
    expect(screen.getByRole("region", { name: "Streaming Voice capture" })).toHaveTextContent(
      "Speech recognition needs setup.",
    );
  });

  it("toggles voice pill and listening state on Option+Shift+Space via useGlobalKeys", async () => {
    vi.spyOn(api, "keybindings").mockResolvedValue({ path: "", rules: [], issues: [], conflicts: [] });
    vi.spyOn(api, "subscribeVoiceStream").mockImplementation(() => () => undefined);
    const startSpy = vi.spyOn(api, "voiceStart").mockResolvedValue({
      session_id: "vs-key-1",
      listening: true,
      engine: "builtin_sherpa",
      ready: true,
      error: null,
    });
    const stopSpy = vi.spyOn(api, "voiceStop").mockResolvedValue({
      stopped: true,
      session_id: "vs-key-1",
      last_transcript: null,
    });

    render(<GlobalKeysHarness />);

    await act(async () => {
      fireEvent.keyDown(document, { code: "Space", key: " ", altKey: true, shiftKey: true });
      await Promise.resolve();
    });

    expect(startSpy).toHaveBeenCalledWith({ thread_id: thread.id });
    expect(useVoiceStore.getState().pillOpen).toBe(true);
    expect(useVoiceStore.getState().phase).toBe("listening");
    expect(useVoiceStore.getState().activeThreadId).toBe(thread.id);

    await act(async () => {
      fireEvent.keyDown(document, { code: "Space", key: " ", altKey: true, shiftKey: true });
      await Promise.resolve();
    });

    expect(stopSpy).toHaveBeenCalledTimes(1);
    expect(useVoiceStore.getState().paused).toBe(true);
    expect(useVoiceStore.getState().phase).toBe("idle");
  });

  it("matches custom voice hotkey in useGlobalKeys and ignores default Option+Space when changed", async () => {
    vi.spyOn(api, "keybindings").mockResolvedValue({ path: "", rules: [], issues: [], conflicts: [] });
    vi.spyOn(api, "subscribeVoiceStream").mockImplementation(() => () => undefined);
    const startSpy = vi.spyOn(api, "voiceStart").mockResolvedValue({
      session_id: "vs-custom-key",
      listening: true,
      engine: "builtin_sherpa",
      ready: true,
      error: null,
    });

    useVoiceStore.setState({ hotkey: "Command+Shift+V" });
    render(<GlobalKeysHarness />);

    await act(async () => {
      fireEvent.keyDown(document, { code: "Space", key: " ", altKey: true });
      await Promise.resolve();
    });
    expect(startSpy).not.toHaveBeenCalled();

    await act(async () => {
      fireEvent.keyDown(document, { code: "KeyV", key: "v", metaKey: true, shiftKey: true });
      await Promise.resolve();
    });
    expect(startSpy).toHaveBeenCalledWith({ thread_id: thread.id });
    expect(useVoiceStore.getState().pillOpen).toBe(true);
  });

  it("ignores the in-app hotkey when no ASR backend is ready", async () => {
    vi.spyOn(api, "keybindings").mockResolvedValue({ path: "", rules: [], issues: [], conflicts: [] });
    const startSpy = vi.spyOn(api, "voiceStart");
    useVoiceStore.setState({ voiceEnabled: true, modelReady: false });
    render(<GlobalKeysHarness />);

    await act(async () => {
      fireEvent.keyDown(document, { code: "Space", key: " ", altKey: true });
      await Promise.resolve();
    });
    expect(startSpy).not.toHaveBeenCalled();
  });

  it.each([false, true])("blocks shortcut takeover of a browser draft (paused=%s)", async (paused) => {
    const hotkeys = vi.spyOn(bridge, "subscribeNativeVoiceHotkey").mockReturnValue(() => undefined);
    vi.spyOn(api, "subscribeVoiceStream").mockImplementation(() => () => undefined);
    vi.spyOn(useVoiceStore.getState(), "bootstrap").mockResolvedValue();
    const start = vi.spyOn(api, "voiceStart");
    useDictationStore.setState({ active: true, paused, threadId: thread.id, usedVoiceStore: false });
    render(<VoiceRuntime threadId={thread.id} />);
    await act(async () => {
      const hotkey = hotkeys.mock.calls[0]![0];
      hotkey("press");
      hotkey("release");
      hotkey("toggle");
    });
    expect(start).not.toHaveBeenCalled();
  });

  it("refines a real chat draft without sending and restores the original", async () => {
    const refine = mockSmartDraft(thread.project_id);
    const send = vi.spyOn(api, "startRun");
    vi.spyOn(api, "subscribeVoiceStream").mockImplementation(() => () => undefined);
    vi.spyOn(api, "voiceStart").mockResolvedValue({
      session_id: "smart", listening: true, engine: "os_native", ready: true,
    });
    vi.spyOn(api, "voiceStop").mockResolvedValue({
      session_id: "smart", stopped: true, last_transcript: "um check login",
    });
    render(<Composer thread={thread} engine={null} showContext />);
    await act(async () => { useDictationStore.getState().startDictation(thread.id); });
    fireEvent.click(screen.getByRole("button", { name: "Done, insert dictation" }));
    fireEvent.click(await screen.findByText("Compare"));
    expect(screen.getByRole("textbox")).toHaveValue("Check login.");
    fireEvent.click(screen.getByText("Undo correction"));
    expect(screen.getByRole("textbox")).toHaveValue("um check login");
    expect(refine).toHaveBeenCalledOnce();
    expect(send).not.toHaveBeenCalled();
  });

  it("keeps push-to-talk press and release from sending or stopping a composer draft", async () => {
    const busy: Thread = { ...thread, active_run: {
      id: "chief", thread_id: thread.id, state: "running", chief_comms_mode: "standard",
      started_at: thread.created_at, ended_at: null, error: null,
    } };
    const transport = installComposerTransport({ threads: { [thread.id]: busy } });
    useUi.getState().setDraft(thread.id, "Existing text");
    const hotkeys = vi.spyOn(bridge, "subscribeNativeVoiceHotkey").mockReturnValue(() => undefined);
    vi.spyOn(api, "subscribeVoiceStream").mockImplementation(() => () => undefined);
    vi.spyOn(useVoiceStore.getState(), "bootstrap").mockResolvedValue();
    vi.spyOn(api, "voiceStart").mockResolvedValue({
      session_id: "draft", listening: true, engine: "os_native", ready: true,
    });
    const stop = vi.spyOn(api, "voiceStop").mockResolvedValue({
      session_id: "draft", stopped: true, last_transcript: "merge this now",
    });
    const send = vi.spyOn(api, "startRun");
    useVoiceStore.setState({ voiceMode: "push_to_talk" });
    render(<><VoiceRuntime threadId={thread.id} /><Composer thread={busy} engine={null} showContext /></>);
    await act(async () => { useDictationStore.getState().startDictation(thread.id); });
    expect(useVoiceStore.getState()).toMatchObject({ autoDeliver: false, phase: "listening" });
    await act(async () => {
      const hotkey = hotkeys.mock.calls[0]![0];
      hotkey("press");
      hotkey("release");
    });
    expect(stop).not.toHaveBeenCalled();
    expect(await useVoiceStore.getState().stopListening({ send: true })).toBe(false);
    expect(stop).not.toHaveBeenCalled();
    fireEvent.click(screen.getByRole("button", { name: "Done, insert dictation" }));
    await waitFor(() => expect(screen.getByRole("textbox")).toHaveValue("Existing text merge this now"));
    expect(stop).toHaveBeenCalledExactlyOnceWith({ cancel: false, session_id: "draft" });
    expect(send).not.toHaveBeenCalled();
    expect(transport.requestsFor("POST", /\/(runs|queue|steer|tools)(\/|$)/)).toEqual([]);
  });

  describe("focused push-to-talk fallback", () => {
    const shortcut = { code: "Space", key: " ", altKey: true, shiftKey: true };

    function mountHold() {
      vi.spyOn(api, "keybindings").mockResolvedValue({ path: "", rules: [], issues: [], conflicts: [] });
      vi.spyOn(api, "subscribeVoiceStream").mockImplementation(() => () => undefined);
      vi.spyOn(useVoiceStore.getState(), "bootstrap").mockResolvedValue();
      vi.spyOn(bridge, "configureNativeVoiceHotkey").mockResolvedValue(false);
      const start = vi.spyOn(api, "voiceStart").mockResolvedValue({
        session_id: "held", listening: true, engine: "os_native", ready: true,
      });
      const stop = vi.spyOn(api, "voiceStop").mockResolvedValue({
        session_id: "held", stopped: true, last_transcript: "Review the draft",
      });
      const deliver = vi.spyOn(api, "startRun").mockResolvedValue({} as never);
      useVoiceStore.setState({ voiceMode: "push_to_talk" });
      const view = render(<><VoiceRuntime threadId={thread.id} /><GlobalKeysHarness /></>);
      return { start, stop, deliver, view };
    }

    it("sends only on release of the held key, even after modifiers are lifted", async () => {
      const { start, stop, deliver } = mountHold();
      await act(async () => {
        fireEvent.keyDown(document, shortcut);
        fireEvent.keyDown(document, { ...shortcut, repeat: true });
        fireEvent.keyUp(document, { code: "KeyA", key: "a" });
      });
      expect(start).toHaveBeenCalledExactlyOnceWith({ thread_id: thread.id, manual_stop: true });
      expect(stop).not.toHaveBeenCalled();
      await act(async () => {
        fireEvent.keyUp(document, { code: "Space", key: " " });
        fireEvent.keyUp(document, shortcut);
      });
      expect(stop).toHaveBeenCalledExactlyOnceWith({ cancel: false, session_id: "held" });
      expect(deliver).toHaveBeenCalledExactlyOnceWith(thread.id, "Review the draft", []);
      expect(useVoiceStore.getState().phase).toBe("idle");
    });

    it.each(["blur", "unmount", "thread"])("discards a held recording on %s", async (reason) => {
      const { stop, deliver, view } = mountHold();
      await act(async () => { fireEvent.keyDown(document, shortcut); });
      await act(async () => {
        if (reason === "blur") fireEvent.blur(window);
        if (reason === "unmount") view.unmount();
        if (reason === "thread") useVoiceStore.getState().setActiveThreadId("other");
      });
      expect(stop).toHaveBeenCalledExactlyOnceWith({ cancel: true, session_id: "held" });
      fireEvent.keyUp(document, shortcut);
      expect(deliver).not.toHaveBeenCalled();
    });

    it.each([false, true])("stops once after early release (buffered final=%s)", async (buffered) => {
      const { start, stop, deliver } = mountHold();
      let ready!: () => void;
      start.mockImplementationOnce(() => new Promise((resolve) => {
        ready = () => resolve({ session_id: "held", listening: true, engine: "os_native", ready: true });
      }));
      await act(async () => {
        fireEvent.keyDown(document, shortcut);
        fireEvent.keyUp(document, shortcut);
        if (buffered) {
          stop.mockResolvedValueOnce({ stopped: true, session_id: "held", last_transcript: null });
          const final = { source: "native" as const, is_final: true, vad_active: false };
          useVoiceStore.getState().handleTranscriptEvent({ ...final, session_id: "held", text: "Review the draft" });
          useVoiceStore.getState().handleTranscriptEvent({ ...final, session_id: "other", text: "private" });
        }
        ready();
      });
      expect(stop).toHaveBeenCalledExactlyOnceWith({ cancel: false, session_id: "held" });
      expect(deliver).toHaveBeenCalledExactlyOnceWith(thread.id, "Review the draft", []);
    });

    it("ignores another session's final during a native stop after early release", async () => {
      let ready!: () => void;
      let finish!: () => void;
      const invoke = vi.fn((cmd: string) => {
        if (cmd === "voice_start") return new Promise((resolve) => {
          ready = () => resolve({ session_id: "held", listening: true, ready: true });
        });
        if (cmd === "voice_stop") return new Promise((resolve) => {
          finish = () => resolve({ stopped: true, session_id: "held", last_transcript: null });
        });
        return null;
      });
      vi.stubGlobal("__TAURI_INTERNALS__", { invoke });
      try {
        const { deliver } = mountHold();
        await act(async () => { fireEvent.keyDown(document, shortcut); });
        await act(async () => { fireEvent.keyUp(document, shortcut); });
        expect(invoke.mock.calls.some(([cmd]) => cmd === "voice_stop")).toBe(false);
        await act(async () => { ready(); });
        expect(invoke.mock.calls.filter(([cmd]) => cmd === "voice_stop")).toHaveLength(1);
        await act(async () => {
          useVoiceStore.getState().handleTranscriptEvent({
            session_id: "other", source: "native", text: "private", is_final: true, vad_active: false,
          });
        });
        await act(async () => { finish(); });
        expect(deliver).not.toHaveBeenCalled();
      } finally {
        vi.unstubAllGlobals();
      }
    });

    it.each([
      { stopped: true, session_id: "other" },
      { stopped: false, session_id: "held" },
    ])("rejects stop text for stopped=$stopped and session=$session_id", async (reply) => {
      const { stop, deliver } = mountHold();
      stop.mockResolvedValueOnce({ ...reply, last_transcript: "private" });
      await act(async () => { fireEvent.keyDown(document, shortcut); });
      expect(useVoiceStore.getState().activeSessionId).toBe("held");
      await act(async () => { fireEvent.keyUp(document, shortcut); });
      expect(stop).toHaveBeenCalledExactlyOnceWith({ cancel: false, session_id: "held" });
      expect(deliver).not.toHaveBeenCalled();
    });

    it("does not send into another chat when a stop reply arrives late", async () => {
      const { stop, deliver } = mountHold();
      let finish!: () => void;
      stop.mockImplementationOnce(() => new Promise((resolve) => {
        finish = () => resolve({ session_id: "held", stopped: true, last_transcript: "Review the draft" });
      }));
      await act(async () => { fireEvent.keyDown(document, shortcut); });
      await act(async () => {
        fireEvent.keyUp(document, shortcut);
        useVoiceStore.getState().setActiveThreadId("other");
        useVoiceStore.getState().handleTranscriptEvent({
          session_id: "held", source: "native", text: "Review the draft", is_final: true, vad_active: false,
        });
        finish();
      });
      expect(deliver).not.toHaveBeenCalled();
    });

    it("does not stop the next recording on a stale release", async () => {
      const { stop } = mountHold();
      await act(async () => { fireEvent.keyDown(document, shortcut); });
      await act(async () => {
        await useVoiceStore.getState().stopListening({ cancel: true });
        await useVoiceStore.getState().startListening(thread.id);
        fireEvent.keyUp(document, shortcut);
      });
      expect(stop).toHaveBeenCalledExactlyOnceWith({ cancel: true, session_id: "held" });
      expect(useVoiceStore.getState().phase).toBe("listening");
    });

    it("does not queue a new microphone start behind delivery of the previous hold", async () => {
      const { start, deliver } = mountHold();
      let finish!: () => void;
      deliver.mockImplementationOnce(() => new Promise((resolve) => {
        finish = () => resolve({} as never);
      }));
      await act(async () => { fireEvent.keyDown(document, shortcut); });
      await act(async () => { fireEvent.keyUp(document, shortcut); });
      expect(useVoiceStore.getState().phase).toBe("thinking");
      await act(async () => {
        fireEvent.keyDown(document, shortcut);
        fireEvent.keyUp(document, shortcut);
        finish();
      });
      expect(start).toHaveBeenCalledTimes(1);
      expect(useVoiceStore.getState().phase).toBe("idle");
    });

    it("keeps a custom voice binding ahead of the shell panel fallback", async () => {
      const { start, stop } = mountHold();
      act(() => { useVoiceStore.setState({ hotkey: "Alt+2" }); });
      await act(async () => { fireEvent.keyDown(document, { altKey: true, code: "Digit2", key: "2" }); });
      await act(async () => { fireEvent.keyUp(document, { code: "Digit2", key: "2" }); });
      expect(start).toHaveBeenCalledTimes(1);
      expect(stop).toHaveBeenCalledExactlyOnceWith({ cancel: false, session_id: "held" });
    });

    it.each(["blur", "unmount", "thread", "release-blur", "release-unmount", "release-thread"])(
      "revokes pending desktop permission on %s", async (timing) => {
        const reason = timing.replace("release-", "");
        let ready!: () => void;
        const invoke = vi.fn((cmd: string, _args?: { options?: { startup_id?: number } }) => {
          if (cmd === "voice_start") return new Promise((resolve) => {
            ready = () => resolve({ session_id: "held", listening: true, ready: true });
          });
          if (cmd === "voice_cancel") return { stopped: true, session_id: "held" };
          return null;
        });
        vi.stubGlobal("__TAURI_INTERNALS__", { invoke });
        try {
          const { deliver, view } = mountHold();
          await act(async () => { fireEvent.keyDown(document, shortcut); });
          if (timing.startsWith("release-")) fireEvent.keyUp(document, shortcut);
          const startupId = invoke.mock.calls.find(([cmd]) => cmd === "voice_start")?.[1]?.options?.startup_id;
          expect(startupId).toEqual(expect.any(Number));
          await act(async () => {
            if (reason === "blur") fireEvent.blur(window);
            if (reason === "unmount") view.unmount();
            if (reason === "thread") useVoiceStore.getState().setActiveThreadId("other");
          });
          const calls = invoke.mock.calls.slice();
          await act(async () => { ready(); });
          expect(calls).toContainEqual(["voice_cancel", { startupId }]);
          expect(invoke.mock.calls.filter(([cmd]) => cmd === "voice_cancel")).toHaveLength(1);
          expect(useVoiceStore.getState().phase).toBe("idle");
          expect(deliver).not.toHaveBeenCalled();
        } finally {
          vi.unstubAllGlobals();
        }
    });

    it.each([false, true])("waits for a successful matching stop before delivering a held final (stopped=%s)", async (stopped) => {
      const { stop, deliver } = mountHold();
      stop.mockResolvedValueOnce({ stopped, session_id: "held", last_transcript: null });
      await act(async () => { fireEvent.keyDown(document, shortcut); });
      await act(async () => {
        useVoiceStore.getState().handleTranscriptEvent({
          session_id: "held", source: "native", text: "held text", is_final: true, vad_active: false,
        });
      });
      expect(deliver).not.toHaveBeenCalled();
      await act(async () => { fireEvent.keyUp(document, shortcut); });
      if (stopped) expect(deliver).toHaveBeenCalledExactlyOnceWith(thread.id, "held text", []);
      else expect(deliver).not.toHaveBeenCalled();
    });

    it("waits for HTTP ownership before cleaning up a late start", async () => {
      const { start, stop, deliver } = mountHold();
      let ready!: () => void;
      start.mockImplementationOnce(() => new Promise((resolve) => {
        ready = () => resolve({ session_id: "held", listening: true, engine: "os_native", ready: true });
      }));
      await act(async () => { fireEvent.keyDown(document, shortcut); });
      await act(async () => { fireEvent.blur(window); });
      const immediate = stop.mock.calls.slice();
      await act(async () => { ready(); });
      expect(immediate).toEqual([]);
      expect(stop).toHaveBeenCalledExactlyOnceWith({ cancel: true, session_id: "held" });
      expect(deliver).not.toHaveBeenCalled();
    });

    it("leaves another tab's HTTP recording alone when a blurred start fails", async () => {
      const { start, stop, deliver } = mountHold();
      let fail!: () => void;
      start.mockImplementationOnce(() => new Promise((_, reject) => {
        fail = () => reject(new Error("Microphone unavailable"));
      }));
      // A stop without a session ID would target the other tab.
      stop.mockResolvedValueOnce({ stopped: true, session_id: "other-tab", last_transcript: "private" });
      await act(async () => { fireEvent.keyDown(document, shortcut); });
      await act(async () => { fireEvent.blur(window); });
      await act(async () => { fail(); });
      expect(stop).not.toHaveBeenCalled();
      expect(deliver).not.toHaveBeenCalled();
    });

    it("keeps HTTP cancellation on its owner when the desktop bridge becomes available", async () => {
      const { stop, deliver } = mountHold();
      await act(async () => { fireEvent.keyDown(document, shortcut); });
      stop.mockRejectedValueOnce(new Error("Disconnected"));
      const invoke = vi.fn();
      vi.stubGlobal("__TAURI_INTERNALS__", { invoke });
      try {
        await act(async () => { fireEvent.blur(window); });
        await act(async () => { await useVoiceStore.getState().stopListening({ cancel: true }); });
        expect(stop.mock.calls).toEqual([[{ cancel: true, session_id: "held" }], [{ cancel: true, session_id: "held" }]]);
        expect(invoke.mock.calls.some(([cmd]) => cmd === "voice_cancel")).toBe(false);
        expect(deliver).not.toHaveBeenCalled();
      } finally {
        vi.unstubAllGlobals();
      }
    });

    it.each([false, true])("discards late finals after a rejected stop (released=%s)", async (released) => {
      const { stop, deliver } = mountHold();
      stop.mockRejectedValueOnce(new Error("Stop failed"));
      await act(async () => { fireEvent.keyDown(document, shortcut); });
      if (released) await act(async () => { fireEvent.keyUp(document, shortcut); });
      await act(async () => { useVoiceStore.getState().setActiveThreadId("other"); });
      expect(useVoiceStore.getState()).toMatchObject({ activeSessionId: "held", error: "Stop failed" });
      await act(async () => {
        useVoiceStore.getState().handleTranscriptEvent({
          session_id: "held", source: "native", text: "private", is_final: true, vad_active: false,
        });
        await useVoiceStore.getState().stopListening({ send: true });
      });
      expect(deliver).not.toHaveBeenCalled();
      expect(stop.mock.calls).toEqual([[{ cancel: !released, session_id: "held" }], [{ cancel: true, session_id: "held" }]]);
      expect(useVoiceStore.getState().phase).toBe("idle");
    });

    it("consumes repeats of a held custom panel shortcut", async () => {
      const { start } = mountHold();
      const panel = vi.spyOn(useUi.getState(), "togglePanel");
      act(() => { useVoiceStore.setState({ hotkey: "Alt+2" }); });
      const key = { altKey: true, code: "Digit2", key: "2" };
      await act(async () => {
        fireEvent.keyDown(document, key);
        fireEvent.keyDown(document, { ...key, repeat: true });
        fireEvent.keyUp(document, key);
      });
      expect(panel).not.toHaveBeenCalled();
      expect(start).toHaveBeenCalledTimes(1);
    });

    it("leaves a recording started elsewhere alone", async () => {
      const { stop } = mountHold();
      await act(async () => { await useVoiceStore.getState().startListening(thread.id); });
      await act(async () => {
        fireEvent.keyDown(document, shortcut);
        fireEvent.keyUp(document, shortcut);
      });
      expect(stop).not.toHaveBeenCalled();
    });
  });

  it("prevents useGlobalKeys from double-toggling the voice pill when Tauri native hotkey is registered", async () => {
    vi.spyOn(api, "keybindings").mockResolvedValue({ path: "", rules: [], issues: [], conflicts: [] });
    vi.spyOn(api, "subscribeVoiceStream").mockImplementation(() => () => undefined);
    const cbs = new Map<number, (e: unknown) => void>(), ev = new Map<string, number>();
    let seq = 1, starts = 0;
    const win = window as unknown as { __TAURI_INTERNALS__?: unknown };
    win.__TAURI_INTERNALS__ = {
      invoke: vi.fn(async (cmd: string, a?: Record<string, unknown>) => cmd === "voice_configure_hotkey" ? { registered: Boolean(a?.hotkey), hotkey: String(a?.hotkey ?? ""), push_to_talk: false, error: null } : cmd === "voice_start" ? { session_id: `vs-${++starts}`, listening: true, engine: "builtin_sherpa", ready: true, error: null } : cmd === "voice_status" ? { ready: true, listening: false, model_installed: true, engine: "builtin_sherpa" } : cmd === "plugin:event|listen" && typeof a?.event === "string" && typeof a?.handler === "number" ? (ev.set(a.event, a.handler), a.handler) : null),
      transformCallback: (cb: (e: unknown) => void) => (cbs.set(seq, cb), seq++),
      unregisterCallback: (id: number) => { cbs.delete(id); },
    };
    try {
      render(<><VoiceRuntime threadId={thread.id} /><GlobalKeysHarness /></>);
      await waitFor(() => expect(isNativeVoiceHotkeyRegistered()).toBe(true));
      await act(async () => { cbs.get(ev.get("orbyn://voice-hotkey") ?? -1)?.({ payload: { action: "toggle" } }); fireEvent.keyDown(document, { code: "Space", key: " ", altKey: true, shiftKey: true }); await Promise.resolve(); });
      expect(starts).toBe(1); expect(useVoiceStore.getState()).toMatchObject({ pillOpen: true, phase: "listening" });
    } finally { cleanup(); delete win.__TAURI_INTERNALS__; }
  });
});
