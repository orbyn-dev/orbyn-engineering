import { act, cleanup, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { api, ApiFailure } from "../../../api/client";
import { installMockFetch } from "../../../test-support";
import { requireChiefChat, useLiveVoiceCallStore } from "../../voice";
import { PluginsPage } from "../PluginsPage";
import { resetPluginsStore, usePluginsStore } from "../state/pluginsStore";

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
});
