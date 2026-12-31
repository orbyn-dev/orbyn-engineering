import { act, cleanup, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { useRef, useState } from "react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { api, ApiFailure } from "../../../api/client";
import { installMockFetch } from "../../../test-support";
import { requireChiefChat, useLiveVoiceCallStore } from "../../voice";
import { PluginsPage } from "../PluginsPage";
import { resetPluginsStore, usePluginsStore } from "../state/pluginsStore";
import { InlineSaveErrorBanner } from "../ui/InlineSaveErrorBanner";

function deferred<T>() {
  let resolve!: (v: T) => void, reject!: (e?: unknown) => void;
  const promise = new Promise<T>((res, rej) => { resolve = res; reject = rej; });
  return { promise, resolve, reject };
}

describe("StreamingVoicePage full-duplex live voice settings", () => {
  beforeEach(() => {
    resetPluginsStore();
    useLiveVoiceCallStore.getState().reset();
    installMockFetch();
  });

  afterEach(() => {
    cleanup();
    resetPluginsStore();
    useLiveVoiceCallStore.getState().reset();
    vi.restoreAllMocks();
  });

  it("renders Live provider selector, Settings → Providers status link, and curated 2-column Voice Picker", async () => {
    const user = userEvent.setup();
    render(<PluginsPage plugin="streaming_voice" />);

    expect(await screen.findByRole("heading", { name: "Streaming Voice" })).toBeVisible();
    await waitFor(() => expect(usePluginsStore.getState().overview).not.toBeNull());

    // Honest local readiness: disabled + unavailable mock must report Unavailable (never Ready or Disabled/enable-prompt), and mount must not set providerExplicit.
    expect(screen.queryByText("Local · Ready")).toBeNull();
    expect(await screen.findByText("Local · Unavailable")).toBeVisible();
    expect(screen.queryByText(/Enable Streaming Voice above/)).toBeNull();
    expect(useLiveVoiceCallStore.getState().providerExplicit).toBe(false);

    expect(screen.getByRole("link", { name: "Settings → Providers" })).toHaveAttribute(
      "href",
      "#/settings/providers",
    );
    await user.click(screen.getByRole("button", { name: "Live provider" }));
    expect(screen.queryByRole("option", { name: /Local Whisper \+ macOS Voice/ })).toBeNull();
    await user.click(screen.getByRole("option", { name: /OpenAI Realtime/ }));
    await waitFor(() =>
      expect(usePluginsStore.getState().overview?.voice.live_provider).toBe("openai_realtime"),
    );
    expect(await screen.findByText("API key needed")).toBeVisible();
    expect(screen.queryByText("Key configured")).toBeNull();

    expect(screen.getByRole("slider", { name: "Voice speed" })).toBeVisible();
    expect(screen.getByRole("combobox", { name: "Voice language" })).toBeVisible();
    expect(screen.getByRole("button", { name: "Preview Sage" })).toBeVisible();
  });

  it("uses local audio and hides both legacy model controls for Voice Agent", async () => {
    const user = userEvent.setup();
    render(<PluginsPage plugin="streaming_voice" />);
    try {
      await user.click(await screen.findByRole("button", { name: "Voice routing mode" }));
      await user.click(screen.getByRole("option", { name: /Voice Agent/ }));
      await waitFor(() => expect(usePluginsStore.getState().overview?.voice).toMatchObject({
        routing_mode: "chief_chat", live_provider: "local_hybrid",
      }));
      expect(screen.queryByRole("button", { name: "Live provider" })).toBeNull();
      expect(screen.queryByLabelText("Fast companion model")).toBeNull();
      expect(screen.getByText(/Voice Agent uses the model selected/)).toBeVisible();
    } finally {
      requireChiefChat(false);
    }
  });

  it("saves voice routing mode and optional fast companion model override (and clears when blank)", async () => {
    const user = userEvent.setup();
    render(<PluginsPage plugin="streaming_voice" />);
    expect(await screen.findByRole("heading", { name: "Streaming Voice" })).toBeVisible();
    await waitFor(() => expect(usePluginsStore.getState().overview).not.toBeNull());

    // Default routing mode is Fast Voice Companion.
    const routingBtn = screen.getByRole("button", { name: "Voice routing mode" });
    expect(routingBtn).toHaveTextContent("Fast Voice Companion (Recommended)");
    await user.click(routingBtn);
    await user.click(screen.getByRole("option", { name: /Direct to Thread/ }));
    await waitFor(() =>
      expect(usePluginsStore.getState().overview?.voice.routing_mode).toBe("direct_thread"),
    );

    // Invalid fast companion model shows inline alert error and blocks save.
    const modelInput = screen.getByLabelText("Fast companion model");
    expect(modelInput).toHaveAttribute("placeholder", "Auto (fastest connected model)");
    await user.type(modelInput, "gpt-4o-mini?key=leak");
    await user.click(screen.getByRole("button", { name: "Save model" }));
    expect(await screen.findByText(/Model ID/i)).toHaveAttribute("role", "alert");
    expect(modelInput).toHaveAttribute("aria-invalid", "true");
    expect(usePluginsStore.getState().overview?.voice.fast_talker_model).toBeUndefined();

    // Valid fast companion model clears error and saves.
    await user.clear(modelInput);
    await user.type(modelInput, "  gpt-4o-mini  ");
    await user.click(screen.getByRole("button", { name: "Save model" }));
    await waitFor(() =>
      expect(usePluginsStore.getState().overview?.voice.fast_talker_model).toBe("gpt-4o-mini"),
    );
    expect(screen.queryByText(/Model ID/i)).toBeNull();

    // Clearing the model input omits fast_talker_model (undefined) on save.
    await user.clear(modelInput);
    await user.click(screen.getByRole("button", { name: "Save model" }));
    await waitFor(() =>
      expect(usePluginsStore.getState().overview?.voice.fast_talker_model).toBeUndefined(),
    );
  });

  it("gates spoken replies on playback support but lets users turn a saved preference off", async () => {
    render(<PluginsPage plugin="streaming_voice" />);
    const toggle = await screen.findByRole("switch", { name: "Spoken replies" });
    await waitFor(() => expect(usePluginsStore.getState().voiceStatus).not.toBeNull());
    const overview = usePluginsStore.getState().overview!;
    const update = (capabilities?: string[], saved = false) => {
      act(() => usePluginsStore.setState({
        overview: { ...overview, voice: { ...overview.voice, tts_replies: saved } },
        voiceStatus: { ready: false, engine: "os_native", model_installed: false, listening: false, capabilities },
      }));
    };
    update();
    expect(toggle).toBeDisabled();
    update(["smart_dictation"]);
    expect(toggle).toBeDisabled();
    update(["tts_replies"]);
    expect(toggle).toBeEnabled();
    expect(screen.getByText(/Read completed assistant replies aloud/)).toBeVisible();
    update([], true);
    expect(toggle).toHaveAttribute("aria-checked", "true");
    expect(toggle).toBeEnabled();
    await userEvent.click(toggle);
    await waitFor(() => expect(toggle).toBeDisabled());
    expect(toggle).toHaveAttribute("aria-checked", "false");
  });

  it("requires an enabled service advertising Smart Dictation, independent of microphone readiness", async () => {
    render(<PluginsPage plugin="streaming_voice" />);
    await screen.findByRole("heading", { name: "Streaming Voice" });
    await waitFor(() => expect(usePluginsStore.getState().overview).not.toBeNull());
    const overview = usePluginsStore.getState().overview!;
    const status = { ready: false, engine: "os_native" as const, model_installed: false, listening: false };
    const update = (enabled: boolean, capabilities?: string[]) => {
      act(() => usePluginsStore.setState({
        overview: { ...overview, voice: { ...overview.voice, enabled } },
        voiceStatus: { ...status, capabilities },
      }));
    };
    const section = () => screen.queryByRole("region", { name: "Smart Dictation" });
    update(true);
    expect(section()).toBeNull();
    update(true, ["chief_chat"]);
    expect(section()).toBeNull();
    update(true, ["smart_dictation"]);
    expect(section()).toBeVisible();
    update(false, ["smart_dictation"]);
    expect(section()).toBeNull();
  });

  it("shows honest Local · Unavailable when enabled without a ready recognizer and Local · Ready only when ready", async () => {
    const mock = installMockFetch();
    mock.handle("PUT", "/api/voice/config", {
      enabled: true,
      engine: "builtin_sherpa",
      hotkey: "Option+Shift+Space",
      floating_pill: true,
      tts_replies: false,
      include_active_window_default: false,
      mode: "dictation",
      live_provider: "local_hybrid",
    });

    render(<PluginsPage plugin="streaming_voice" />);
    expect(await screen.findByText("Local · Unavailable")).toBeVisible();
    expect(screen.queryByText("Local · Ready")).toBeNull();

    // Flip voiceStatus to ready=true -> pill honestly becomes Local · Ready.
    usePluginsStore.setState({
      voiceStatus: {
        ready: true,
        engine: "builtin_sherpa",
        model_installed: true,
        model_name: "sherpa-onnx-streaming-zipformer-en",
        listening: false,
      },
    });
    expect(await screen.findByText("Local · Ready")).toBeVisible();
  });

  it("UX-148: distinguishes unavailable build, missing model, available-but-disabled, and check failure while voice is off", async () => {
    render(<PluginsPage plugin="streaming_voice" />);
    expect(await screen.findByRole("heading", { name: "Streaming Voice" })).toBeVisible();
    await waitFor(() => expect(usePluginsStore.getState().voiceStatus).not.toBeNull());
    const overview = usePluginsStore.getState().overview!;
    const disabledOverview = { ...overview, voice: { ...overview.voice, enabled: false, live_provider: "local_hybrid" as const } };

    // 1. Unavailable build (voiceStatus.error set) while disabled: never tells the user to enable Streaming Voice.
    expect(screen.getByText("Local · Unavailable")).toBeVisible();
    expect(screen.queryByText(/Enable Streaming Voice above/)).toBeNull();

    // 2. Missing model without build error while disabled: reports setup needed instead of suggesting enablement.
    act(() => {
      usePluginsStore.setState({
        overview: disabledOverview,
        voiceStatus: { ready: false, engine: "builtin_sherpa", model_installed: false, listening: false },
        voiceStatusError: null,
      });
    });
    expect(screen.getByText("Local · Setup needed")).toBeVisible();
    expect(screen.getByText(/Local speech model is missing/)).toBeVisible();
    expect(screen.queryByText(/Enable Streaming Voice above/)).toBeNull();

    // 3. Available local engine while disabled: reports Local · Disabled and offers enablement.
    act(() => {
      usePluginsStore.setState({
        overview: disabledOverview,
        voiceStatus: { ready: true, engine: "builtin_sherpa", model_installed: true, listening: false },
        voiceStatusError: null,
      });
    });
    expect(screen.getByText("Local · Disabled")).toBeVisible();
    expect(screen.getByText(/Enable Streaming Voice above to use local full-duplex voice/)).toBeVisible();

    // 4. Genuine status check failure: reports Check failed and keeps Retry reachable.
    act(() => {
      usePluginsStore.setState({
        overview: disabledOverview,
        voiceStatus: null,
        voiceStatusError: new ApiFailure("internal", "Voice daemon offline.", 503),
      });
    });
    expect(screen.getByText("Local · Check failed")).toBeVisible();
    expect(screen.getByRole("button", { name: "Retry speech recognizer" })).toBeEnabled();
  });

  it("renders OS-appropriate voice engine labels on macOS, Windows, and Linux", async () => {
    const origPlatform = Object.getOwnPropertyDescriptor(window.navigator, "platform");
    const setPlatform = (value: string) =>
      Object.defineProperty(window.navigator, "platform", { configurable: true, value });
    try {
      const cases = [
        ["MacIntel", "Option+Shift+Space", /Option\+Shift\+Space or Command\+Shift\+V/, /Keychain, Passwords/],
        ["Win32", "Alt+Shift+Space", /Alt\+Shift\+Space or Ctrl\+Shift\+V/, /Credential Manager/],
        ["Linux x86_64", "Alt+Shift+Space", /Alt\+Shift\+Space or Ctrl\+Shift\+V/, /system keyrings/],
      ] as const;
      for (const [platform, placeholder, hintPattern, excludedPattern] of cases) {
        cleanup();
        resetPluginsStore();
        useLiveVoiceCallStore.getState().reset();
        setPlatform(platform);
        render(<PluginsPage plugin="streaming_voice" />);
        expect(await screen.findByRole("heading", { name: "Streaming Voice" })).toBeVisible();
        expect(screen.getByRole("button", { name: "Live provider" })).toHaveTextContent("Local Speech");
        expect(screen.queryByText(/SAPI|AVSpeechSynthesizer|native Windows speech/i)).toBeNull();
        expect(screen.getByLabelText("Global & in-app shortcut")).toHaveAttribute("placeholder", placeholder);
        expect(screen.getByText(hintPattern)).toBeVisible();
        expect(screen.getByText(excludedPattern)).toBeVisible();
        if (platform !== "MacIntel") {
          expect(screen.queryByText(/Command\+Shift\+V/i)).toBeNull();
        }
      }
    } finally {
      if (origPlatform) Object.defineProperty(window.navigator, "platform", origPlatform);
    }
  });

  it("renders Optional local voice packs, downloads Smart Turn v3, and surfaces download errors", async () => {
    const user = userEvent.setup();
    const remount = () => { cleanup(); resetPluginsStore(); useLiveVoiceCallStore.getState().reset(); installMockFetch(); };
    render(<PluginsPage plugin="streaming_voice" />);
    expect(await screen.findByRole("heading", { name: "Optional local voice packs" })).toBeVisible();
    expect(await screen.findByText("Smart Turn v3 (~9 MB)")).toBeVisible();
    expect(screen.getByText("Turn detector: Heuristic")).toBeVisible();
    await user.click(screen.getByRole("button", { name: "Download Smart Turn v3 (~9 MB)" }));
    expect(await screen.findByText("Turn detector: Smart Turn v3")).toBeVisible();
    expect(await screen.findByText("Installed")).toBeVisible();
    expect(screen.queryByRole("button", { name: "Download Smart Turn v3 (~9 MB)" })).toBeNull();
    remount();
    vi.spyOn(api, "downloadVoiceModel").mockRejectedValueOnce(new Error("Checksum mismatch"));
    render(<PluginsPage plugin="streaming_voice" />);
    await user.click(await screen.findByRole("button", { name: "Download Smart Turn v3 (~9 MB)" }));
    const errText = await screen.findByText("Checksum mismatch");
    expect(errText).toBeVisible();
    expect(errText.closest('[role="alert"]')).not.toBeNull();
    remount();
    vi.spyOn(api, "voiceModels").mockRejectedValueOnce(new Error("Daemon offline"));
    render(<PluginsPage plugin="streaming_voice" />);
    expect(await screen.findByText("Turn detector: Unavailable")).toBeVisible();
    expect(screen.queryByText("Turn detector: Checking…")).toBeNull();
  });

  it("UX-669: avoids false dictation reassurance on project load failure when recognizer is unavailable, exposes distinct Retry buttons, and recovers focus", async () => {
    const user = userEvent.setup();
    vi.spyOn(api, "projects").mockRejectedValueOnce(new Error("projects offline")).mockRejectedValueOnce(new Error("projects offline"))
      .mockResolvedValueOnce([{ id: "atlas", name: "Atlas", path: "/atlas", trusted: true, is_git: true, managed: false, scratch: false, created_at: "2026-01-01" }]);
    vi.spyOn(api, "voiceModels").mockRejectedValueOnce(new Error("packs offline"))
      .mockResolvedValueOnce({ active_turn_detector: "heuristic", packs: [] });

    render(<PluginsPage plugin="streaming_voice" />);
    expect(await screen.findByRole("heading", { name: "Streaming Voice" })).toBeVisible();
    await waitFor(() => expect(usePluginsStore.getState().overview).not.toBeNull());
    await waitFor(() => expect(usePluginsStore.getState().voiceStatus).not.toBeNull());
    const overview = usePluginsStore.getState().overview!;
    const baseStatus = { engine: "builtin_sherpa" as const, listening: false, capabilities: ["smart_dictation"] };

    act(() => usePluginsStore.setState({
      overview: { ...overview, voice: { ...overview.voice, enabled: true } },
      voiceStatus: { ...baseStatus, ready: false, model_installed: false, error: "The built-in speech recognizer is unavailable in this build." },
      voiceStatusError: null,
    }));

    const smartRegion = await screen.findByRole("region", { name: "Smart Dictation" });
    const projectAlert = await within(smartRegion).findByRole("alert");
    expect(projectAlert).toHaveTextContent("Couldn’t load projects. Speech recognition is unavailable.");
    expect(screen.queryByText(/Dictation is still available/i)).toBeNull();
    expect(screen.getAllByText("The built-in speech recognizer is unavailable in this build.")[0]).toBeVisible();

    const projectRetry = within(smartRegion).getByRole("button", { name: "Retry loading projects" });
    const packsRetry = screen.getByRole("button", { name: "Retry local voice packs" });
    expect(projectRetry).toHaveTextContent("Retry");
    expect(packsRetry).toHaveTextContent("Retry");
    expect(projectRetry).not.toBe(packsRetry);

    act(() => usePluginsStore.setState({ voiceStatus: { ...baseStatus, ready: true, model_installed: true }, voiceStatusError: null }));
    expect(projectAlert).toHaveTextContent("Couldn’t load projects. Dictation is still available.");

    projectRetry.focus();
    await user.keyboard("{Enter}");
    expect(within(smartRegion).getByRole("button", { name: "Retry loading projects" })).toHaveFocus();
    await user.keyboard("{Enter}");
    expect(await within(smartRegion).findByRole("button", { name: "Project" })).toHaveFocus();
  });

  it("UX-669: keeps Retry speech recognizer mounted with focus across pending retry and repeated failure, then focuses Refresh status on recovery", async () => {
    const user = userEvent.setup();
    let rejectRetry!: (err: unknown) => void;
    let resolveRecovery!: (v: Awaited<ReturnType<typeof api.voiceStatus>>) => void;
    vi.spyOn(api, "voiceStatus")
      .mockRejectedValueOnce(new ApiFailure("internal", "Voice daemon offline.", 503))
      .mockImplementationOnce(() => new Promise((_, rej) => { rejectRetry = rej; }))
      .mockImplementationOnce(() => new Promise((res) => { resolveRecovery = res; }));
    render(<PluginsPage plugin="streaming_voice" />);
    const retryStatus = await screen.findByRole("button", { name: "Retry speech recognizer" });
    expect(retryStatus).toHaveTextContent("Retry");
    retryStatus.focus();
    await user.keyboard("{Enter}");
    expect(screen.getByRole("alert")).toHaveTextContent("Voice daemon offline.");
    const busyRetry = screen.getByRole("button", { name: "Retrying speech recognizer" });
    expect(busyRetry).toHaveTextContent("Retrying…");
    expect(busyRetry).toHaveFocus();
    await act(async () => { rejectRetry(new ApiFailure("internal", "Still offline.", 503)); });
    expect(screen.getByRole("alert")).toHaveTextContent("Still offline.");
    expect(screen.getByRole("button", { name: "Retry speech recognizer" })).toHaveFocus();
    await user.keyboard("{Enter}");
    expect(screen.getByRole("button", { name: "Retrying speech recognizer" })).toHaveFocus();
    await act(async () => { resolveRecovery({ ready: true, engine: "builtin_sherpa", model_installed: true, listening: false, capabilities: ["smart_dictation"] }); });
    await waitFor(() => expect(screen.queryByRole("button", { name: "Retry speech recognizer" })).toBeNull());
    expect(screen.getByRole("button", { name: "Refresh status" })).toHaveFocus();
  });

  it("UX-631: toggling Streaming Voice and changing settings retains focus during and after save unless user tabs away", async () => {
    const user = userEvent.setup();
    const toggleDef = deferred<Awaited<ReturnType<typeof api.togglePlugin>>>();
    const mode1 = deferred<Awaited<ReturnType<typeof api.updateVoiceConfig>>>();
    const mode2 = deferred<Awaited<ReturnType<typeof api.updateVoiceConfig>>>();
    vi.spyOn(api, "togglePlugin").mockImplementationOnce(() => toggleDef.promise);
    vi.spyOn(api, "updateVoiceConfig").mockImplementationOnce(() => mode1.promise).mockImplementationOnce(() => mode2.promise);

    render(<PluginsPage plugin="streaming_voice" />);
    const toggle = await screen.findByRole("switch", { name: "Enable Streaming Voice" });
    await waitFor(() => expect(usePluginsStore.getState().overview).not.toBeNull());
    const overview = usePluginsStore.getState().overview!;
    const descriptor = overview.plugins.find((p) => p.id === "streaming_voice")!;

    toggle.focus();
    await user.keyboard(" ");
    expect(toggle).toHaveAttribute("aria-disabled", "true");
    expect(toggle).not.toBeDisabled();
    expect(toggle).toHaveFocus();
    await act(async () => { toggleDef.resolve({ ...descriptor, enabled: true }); });
    await waitFor(() => expect(toggle).not.toHaveAttribute("aria-disabled"));
    expect(toggle).toHaveFocus();

    const modeBtn = screen.getByRole("button", { name: "Voice mode" });
    modeBtn.focus();
    await user.keyboard("{Enter}{ArrowDown}{Enter}");
    expect(modeBtn).toHaveAttribute("aria-disabled", "true");
    expect(modeBtn).toHaveAttribute("aria-busy", "true");
    expect(modeBtn).not.toBeDisabled();
    expect(modeBtn).toHaveFocus();
    await act(async () => { mode1.resolve({ ...overview.voice, enabled: true, mode: "push_to_talk" }); });
    await waitFor(() => expect(modeBtn).not.toHaveAttribute("aria-disabled"));
    expect(modeBtn).toHaveTextContent("Push to talk");
    expect(modeBtn).toHaveFocus();

    const shortcutInput = screen.getByLabelText("Global & in-app shortcut");
    await user.keyboard("{Enter}{ArrowDown}{Enter}");
    await user.tab();
    expect(shortcutInput).toHaveFocus();
    await act(async () => { mode2.resolve({ ...overview.voice, enabled: true, mode: "continuous" }); });
    await waitFor(() => expect(modeBtn).not.toHaveAttribute("aria-disabled"));
    expect(shortcutInput).toHaveFocus();
  });

  it("UX-717: failing Voice routing mode save keeps focus, shows inline alert without top error, and supports Retry + Dismiss", async () => {
    const user = userEvent.setup();
    const fail1 = deferred<Awaited<ReturnType<typeof api.updateVoiceConfig>>>();
    const retryFail = deferred<Awaited<ReturnType<typeof api.updateVoiceConfig>>>();
    const retryOk = deferred<Awaited<ReturnType<typeof api.updateVoiceConfig>>>();
    const fail2 = deferred<Awaited<ReturnType<typeof api.updateVoiceConfig>>>();
    vi.spyOn(api, "updateVoiceConfig")
      .mockImplementationOnce(() => fail1.promise).mockImplementationOnce(() => retryFail.promise)
      .mockImplementationOnce(() => retryOk.promise).mockImplementationOnce(() => fail2.promise);

    const { container } = render(<PluginsPage plugin="streaming_voice" />);
    const liveRegion = await screen.findByRole("region", { name: "Full-duplex live voice and voice picker" });
    await waitFor(() => expect(usePluginsStore.getState().overview).not.toBeNull());
    const baseVoice = usePluginsStore.getState().overview!.voice;

    try {
      const routingBtn = within(liveRegion).getByRole("button", { name: "Voice routing mode" });
      routingBtn.focus();
      await user.keyboard("{Enter}{ArrowUp}{Enter}");
      await act(async () => { fail1.reject(new ApiFailure("internal", "Routing save failed.", 500)); });
      await waitFor(() => expect(routingBtn).not.toHaveAttribute("aria-disabled"));
      expect(routingBtn).toHaveFocus();
      expect(useLiveVoiceCallStore.getState().chiefChat).toBe(false);
      expect(container.querySelector('[data-plugins-error="detail"]')).toBeNull();

      const alert = within(liveRegion).getByRole("alert");
      expect(alert).toHaveTextContent("Routing save failed.");
      expect(routingBtn.compareDocumentPosition(alert) & Node.DOCUMENT_POSITION_FOLLOWING).toBeTruthy();
      expect(alert.compareDocumentPosition(within(liveRegion).getByText("Curated voices")) & Node.DOCUMENT_POSITION_FOLLOWING).toBeTruthy();

      await user.tab();
      expect(within(alert).getByRole("button", { name: "Retry saving Voice routing mode" })).toHaveFocus();
      await user.keyboard("{Enter}");
      const busyRetry = within(alert).getByRole("button", { name: "Retrying saving Voice routing mode" });
      expect(busyRetry).toHaveAttribute("aria-busy", "true");
      expect(busyRetry).toHaveFocus();
      await act(async () => { retryFail.reject(new ApiFailure("internal", "Still offline.", 503)); });
      expect(alert).toHaveTextContent("Still offline.");
      expect(within(alert).getByRole("button", { name: "Retry saving Voice routing mode" })).toHaveFocus();

      await user.keyboard("{Enter}");
      await act(async () => { retryOk.resolve({ ...baseVoice, routing_mode: "chief_chat", live_provider: "local_hybrid" }); });
      await waitFor(() => expect(within(liveRegion).queryByRole("alert")).toBeNull());
      expect(screen.getByRole("status")).toHaveTextContent("Voice routing mode saved.");
      expect(routingBtn).toHaveFocus();

      await user.keyboard("{Enter}{ArrowDown}{Enter}");
      await act(async () => { fail2.reject(new ApiFailure("internal", "Dismissible error.", 500)); });
      const dismissBtn = await within(liveRegion).findByRole("button", { name: "Dismiss Voice routing mode error" });
      dismissBtn.focus();
      await user.keyboard("{Enter}");
      await waitFor(() => expect(within(liveRegion).queryByRole("alert")).toBeNull());
      expect(routingBtn).toHaveFocus();
      expect(usePluginsStore.getState().error).toBeNull();
      expect(container.querySelector('[data-plugins-error="detail"]')).toBeNull();
    } finally {
      requireChiefChat(false);
    }
  });

  it("InlineSaveErrorBanner guards retrying clicks and restores focus to recoveryTargetRef or fallbackRef", async () => {
    const user = userEvent.setup();
    const onRetry = vi.fn();
    let clearBanner!: () => void;
    function BannerHarness({ withTarget }: { withTarget: boolean }) {
      const [state, setState] = useState<{ msg: string | null; retrying: boolean }>({ msg: "Save failed.", retrying: false });
      const containerRef = useRef<HTMLDivElement>(null), fallbackRef = useRef<HTMLHeadingElement>(null), targetRef = useRef<HTMLButtonElement>(null);
      clearBanner = () => setState({ msg: null, retrying: false });
      return (
        <div ref={containerRef}>
          <h2 ref={fallbackRef} tabIndex={-1}>Section</h2>
          {withTarget ? <button ref={targetRef} type="button">Target</button> : null}
          <InlineSaveErrorBanner
            message={state.msg} targetLabel="Voice mode" retrying={state.retrying}
            containerRef={containerRef} fallbackRef={fallbackRef} recoveryTargetRef={withTarget ? targetRef : undefined}
            onRetry={() => { onRetry(); setState((s) => ({ ...s, retrying: true })); }}
            onDismiss={() => setState({ msg: null, retrying: false })}
          />
        </div>
      );
    }
    const { rerender } = render(<BannerHarness withTarget />);
    screen.getByRole("button", { name: "Retry saving Voice mode" }).focus();
    await user.keyboard("{Enter}");
    const busy = screen.getByRole("button", { name: "Retrying saving Voice mode" });
    expect(busy).toHaveAttribute("aria-busy", "true");
    await user.click(busy);
    expect(onRetry).toHaveBeenCalledTimes(1);
    await user.tab();
    expect(screen.getByRole("button", { name: "Dismiss Voice mode error" })).toHaveFocus();
    act(() => clearBanner());
    expect(screen.getByRole("button", { name: "Target" })).toHaveFocus();

    rerender(<BannerHarness key="fallback" withTarget={false} />);
    screen.getByRole("button", { name: "Dismiss Voice mode error" }).focus();
    await user.keyboard("{Enter}");
    expect(screen.getByRole("heading", { name: "Section" })).toHaveFocus();
  });
});
