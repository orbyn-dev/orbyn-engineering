import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { useUi } from "../../../product/state/ui";
import { installMockFetch } from "../../../test-support";
import { api } from "../api";
import {
  PERMISSIONS_UPDATED_EVENT,
  isPermissionsBridgeAvailable,
  readPermissionsGuideStatus,
  subscribePermissionsUpdates,
} from "./permissionsBridge";
import { resetPluginsStore, usePluginsStore } from "./pluginsStore";

function clearBridge() {
  delete (window as unknown as { __TAURI_INTERNALS__?: unknown }).__TAURI_INTERNALS__;
}

describe("pluginsStore and plugins mock API", () => {
  let mock: ReturnType<typeof installMockFetch>;

  beforeEach(() => {
    clearBridge();
    resetPluginsStore();
    mock = installMockFetch();
  });

  afterEach(() => {
    clearBridge();
    resetPluginsStore();
    vi.restoreAllMocks();
  });

  it("loads overview with builtin, beta, and installed plugins", async () => {
    const overview = await usePluginsStore.getState().loadOverview();
    expect(overview).not.toBeNull();
    const ids = overview!.plugins.map((plugin) => plugin.id);
    expect(ids).toEqual(
      expect.arrayContaining([
        "streaming_voice",
        "snap_shot",
        "browser",
        "sem",
        "code_mode",
        "devices",
        "computer_use",
        "labs",
        "mcp:github",
        "mcp:postgres-dev",
        "connector:linear",
        "connector:openbot-agui",
        "antigravity:orbyn-skills",
        "claude:vercel-plugin",
      ]),
    );
    expect(overview!.computer_use).toEqual({
      enabled: false,
      mode: "off",
      pointer_pause: true,
      double_esc_abort: true,
    });
    expect(overview!.voice).toEqual({
      enabled: false,
      engine: "builtin_sherpa",
      hotkey: "Option+Shift+Space",
      floating_pill: true,
      tts_replies: false,
      include_active_window_default: false,
      mode: "dictation",
      live_provider: "local_hybrid",
    });
  });

  it("keeps Computer Use and Streaming Voice strictly decoupled across toggles and config saves", async () => {
    await usePluginsStore.getState().loadOverview();

    // Enable Computer Use -> normalizes mode to guide_only without touching voice.
    const cuEnabled = await usePluginsStore.getState().togglePlugin("computer_use", true);
    expect(cuEnabled?.enabled).toBe(true);
    let state = usePluginsStore.getState();
    expect(state.overview?.computer_use).toEqual({
      enabled: true,
      mode: "guide_only",
      pointer_pause: true,
      double_esc_abort: true,
    });
    expect(state.overview?.voice.enabled).toBe(false);
    expect(state.overview?.plugins.find((p) => p.id === "streaming_voice")?.enabled).toBe(false);

    // Enable, then disable Streaming Voice -> leaves Computer Use enabled and untouched.
    const voiceEnabled = await usePluginsStore.getState().togglePlugin("streaming_voice", true);
    expect(voiceEnabled?.enabled).toBe(true);
    expect(usePluginsStore.getState().overview?.computer_use.mode).toBe("guide_only");
    const voiceDisabled = await usePluginsStore.getState().togglePlugin("streaming_voice", false);
    expect(voiceDisabled?.enabled).toBe(false);
    state = usePluginsStore.getState();
    expect(state.overview?.voice.enabled).toBe(false);
    expect(state.overview?.computer_use).toEqual({
      enabled: true,
      mode: "guide_only",
      pointer_pause: true,
      double_esc_abort: true,
    });
    expect(state.overview?.plugins.find((p) => p.id === "computer_use")?.enabled).toBe(true);

    // Save Voice config -> updates only voice.
    const savedVoice = await usePluginsStore.getState().saveVoiceConfig({
      enabled: true,
      engine: "os_native",
      hotkey: "Command+Shift+V",
      floating_pill: false,
      tts_replies: true,
      include_active_window_default: true,
      mode: "push_to_talk",
      live_provider: "local_hybrid",
    });
    expect(savedVoice?.engine).toBe("os_native");
    expect(usePluginsStore.getState().overview?.computer_use.mode).toBe("guide_only");

    // Save Computer Use config -> updates only computer_use.
    const savedComputer = await usePluginsStore.getState().saveComputerConfig({
      enabled: true,
      mode: "controlled",
      pointer_pause: false,
      double_esc_abort: true,
    });
    expect(savedComputer?.mode).toBe("controlled");
    expect(usePluginsStore.getState().overview?.voice).toEqual(savedVoice);

    // Reload directly from mock API to verify persistence in mock state.
    const freshOverview = await api.pluginsOverview();
    expect(freshOverview.computer_use.mode).toBe("controlled");
    expect(freshOverview.voice.hotkey).toBe("Command+Shift+V");
  });

  it("rolls back optimistic toggle and surfaces error when server rejects invalid hotkey or unknown plugin", async () => {
    await usePluginsStore.getState().loadOverview();

    const badVoice = await usePluginsStore
      .getState()
      .togglePlugin("streaming_voice", true, { hotkey: "Option+Banana" });
    expect(badVoice).toBeNull();
    expect(usePluginsStore.getState().error?.code).toBe("invalid_input");
    expect(usePluginsStore.getState().overview?.voice.enabled).toBe(false);
    expect(usePluginsStore.getState().overview?.plugins.find((p) => p.id === "streaming_voice")?.enabled).toBe(false);

    const missing = await usePluginsStore.getState().togglePlugin("unknown_plugin", true);
    expect(missing).toBeNull();
    expect(usePluginsStore.getState().error?.status).toBe(404);
  });

  it("toggles installed URL-encoded plugin IDs and reads voice status", async () => {
    await usePluginsStore.getState().loadOverview();

    const toggled = await usePluginsStore.getState().togglePlugin("mcp:github", false);
    expect(toggled?.id).toBe("mcp:github");
    expect(toggled?.enabled).toBe(false);
    expect(usePluginsStore.getState().overview?.plugins.find((p) => p.id === "mcp:github")?.enabled).toBe(false);

    const status = await usePluginsStore.getState().loadVoiceStatus();
    expect(status).toEqual({
      ready: false,
      engine: "builtin_sherpa",
      model_installed: false,
      model_name: "sherpa-onnx-streaming-zipformer-en",
      listening: false,
      error: "The built-in speech recognizer is unavailable in this build.",
    });
  });

  it("refreshes voice status after saving a different speech engine", async () => {
    await usePluginsStore.getState().loadOverview();
    await usePluginsStore.getState().loadVoiceStatus();
    expect(usePluginsStore.getState().voiceStatus).toMatchObject({
      engine: "builtin_sherpa", model_name: "sherpa-onnx-streaming-zipformer-en",
      error: "The built-in speech recognizer is unavailable in this build.",
    });
    const voice = usePluginsStore.getState().overview!.voice;
    const saved = await usePluginsStore.getState().saveVoiceConfig({ ...voice, enabled: true, engine: "os_native" });
    expect(saved?.engine).toBe("os_native");
    expect(usePluginsStore.getState().voiceStatus).toMatchObject({
      ready: false, engine: "os_native", model_installed: false, model_name: "os-native-speech", listening: false,
      error: "OS speech recognition is unavailable in this build.",
    });
  });

  it("upserts, rejects protected apps, lists, and revokes per-app consent grants", async () => {
    const safari = await usePluginsStore.getState().upsertGrant({
      app_id: "com.apple.Safari",
      bundle_or_aumid: "com.apple.Safari",
      display_name: "Safari",
      decision: "always_allow",
    });
    expect(safari?.app_id).toBe("com.apple.Safari");
    expect(usePluginsStore.getState().grants).toHaveLength(1);

    // Protected password/keychain apps must be rejected with invalid_input.
    const blocked = await usePluginsStore.getState().upsertGrant({
      app_id: "1password",
      bundle_or_aumid: "com.agilebits.onepassword7",
      display_name: "1Password",
      decision: "always_allow",
    });
    expect(blocked).toBeNull();
    expect(usePluginsStore.getState().error?.code).toBe("invalid_input");
    expect(usePluginsStore.getState().grants).toHaveLength(1);

    // Empty fields rejected too.
    const empty = await usePluginsStore.getState().upsertGrant({
      app_id: " ",
      bundle_or_aumid: "com.example.App",
      display_name: "App",
      decision: "allow_once",
    });
    expect(empty).toBeNull();
    expect(usePluginsStore.getState().error?.code).toBe("invalid_input");

    const revoked = await usePluginsStore.getState().revokeGrant("com.apple.Safari");
    expect(revoked).toBe(true);
    expect(usePluginsStore.getState().grants).toEqual([]);
  });

  it("loads computer history with thread_id and limit filters and falls back outside Tauri", async () => {
    expect(isPermissionsBridgeAvailable()).toBe(false);
    await usePluginsStore.getState().loadComputerDetails();
    expect(usePluginsStore.getState().history).toHaveLength(2);
    expect(usePluginsStore.getState().permissions).toMatchObject({
      supported: false,
      platform: "macos",
      accessibility: false,
      screen_recording: false,
      microphone: false,
      all_granted: false,
      polling: false,
    });

    const filtered = await api.listComputerHistory({ thread_id: "t-done", limit: 1 });
    expect(filtered).toHaveLength(1);
    expect(filtered[0]?.app_id).toBe("com.apple.Safari");

    expect(await usePluginsStore.getState().openPermissionPane("accessibility")).toBe(false);
    const pollFallback = await usePluginsStore.getState().startPermissionPoll(["accessibility"]);
    expect(pollFallback?.supported).toBe(false);
    expect(pollFallback?.polling).toBe(false);
  });

  it("integrates with Tauri permissions guide commands and live event updates", async () => {
    const callbacks = new Map<number, (event: unknown) => void>();
    let nextCb = 1;
    const invoke = vi.fn(async (command: string, args?: Record<string, unknown>) => {
      if (command === "computer_permissions_status") {
        return {
          platform: "macos",
          accessibility: false,
          screen_recording: true,
          microphone: false,
          all_granted: false,
          polling: false,
          panes: [],
        };
      }
      if (command === "computer_permissions_open_pane") {
        expect(args).toEqual({ pane: "accessibility" });
        return null;
      }
      if (command === "computer_permissions_start_poll") {
        return {
          platform: "macos",
          accessibility: false,
          screen_recording: true,
          microphone: false,
          all_granted: false,
          polling: true,
          panes: [],
        };
      }
      if (command === "computer_permissions_stop_poll") {
        return {
          platform: "macos",
          accessibility: false,
          screen_recording: true,
          microphone: false,
          all_granted: false,
          polling: false,
          panes: [],
        };
      }
      if (command === "plugin:event|listen") {
        expect(args?.event).toBe(PERMISSIONS_UPDATED_EVENT);
        expect(args?.target).toEqual({ kind: "Any" });
        return 77;
      }
      if (command === "plugin:event|unlisten") {
        return null;
      }
      return null;
    });

    (window as unknown as { __TAURI_INTERNALS__?: unknown }).__TAURI_INTERNALS__ = {
      invoke,
      transformCallback: (cb: (event: unknown) => void) => {
        const id = nextCb++;
        callbacks.set(id, cb);
        return id;
      },
    };

    expect(isPermissionsBridgeAvailable()).toBe(true);
    const initial = await readPermissionsGuideStatus();
    expect(initial.supported).toBe(true);
    expect(initial.screen_recording).toBe(true);

    expect(await usePluginsStore.getState().openPermissionPane("accessibility")).toBe(true);
    expect(invoke).toHaveBeenCalledWith("computer_permissions_start_poll", {
      panes: ["accessibility"],
    });
    expect(usePluginsStore.getState().permissions?.polling).toBe(true);

    const polling = await usePluginsStore.getState().startPermissionPoll(["accessibility"]);
    expect(polling?.polling).toBe(true);

    // Simulate Tauri emitting all_granted=true -> updates store and automatically unlistens.
    const listener = callbacks.get(nextCb - 1);
    expect(listener).toBeDefined();
    listener!({
      payload: {
        platform: "macos",
        accessibility: true,
        screen_recording: true,
        microphone: true,
        all_granted: true,
        polling: false,
        panes: [],
      },
    });
    expect(usePluginsStore.getState().permissions?.all_granted).toBe(true);
    expect(usePluginsStore.getState().permissions?.polling).toBe(false);

    await Promise.resolve();
    expect(invoke).toHaveBeenCalledWith("plugin:event|unlisten", {
      event: PERMISSIONS_UPDATED_EVENT,
      eventId: 77,
    });

    await usePluginsStore.getState().stopPermissionPoll();
    expect(invoke).toHaveBeenCalledWith("computer_permissions_stop_poll");
    void mock;
  });

  it("cleans up callbacks on early dispose or listen rejection in subscribePermissionsUpdates", async () => {
    let resolveListen!: (id: number) => void;
    const unregisterCallback = vi.fn();
    const invoke = vi.fn((command: string, args?: Record<string, unknown>) => {
      if (command === "plugin:event|listen") {
        expect(args?.target).toEqual({ kind: "Any" });
        return new Promise<number>((resolve) => {
          resolveListen = resolve;
        });
      }
      return Promise.resolve(null);
    });

    (window as unknown as { __TAURI_INTERNALS__?: unknown }).__TAURI_INTERNALS__ = {
      invoke,
      transformCallback: () => 11,
      unregisterCallback,
    };

    const unlisten = subscribePermissionsUpdates(() => undefined);
    unlisten();
    resolveListen(99);
    await Promise.resolve();
    await Promise.resolve();

    expect(invoke).toHaveBeenCalledWith("plugin:event|unlisten", {
      event: PERMISSIONS_UPDATED_EVENT,
      eventId: 99,
    });
    expect(unregisterCallback).toHaveBeenCalledWith(11);

    // Also verify cleanup when plugin:event|listen rejects.
    unregisterCallback.mockClear();
    const rejectingInvoke = vi.fn((command: string) =>
      command === "plugin:event|listen"
        ? Promise.reject(new Error("missing target"))
        : Promise.resolve(null),
    );
    (window as unknown as { __TAURI_INTERNALS__?: unknown }).__TAURI_INTERNALS__ = {
      invoke: rejectingInvoke,
      transformCallback: () => 22,
      unregisterCallback,
    };
    subscribePermissionsUpdates(() => undefined);
    await Promise.resolve();
    await Promise.resolve();
    expect(unregisterCallback).toHaveBeenCalledWith(22);
  });

  it("prevents stale loadOverview from overwriting newer toggles or null-overview saves", async () => {
    let resolveOverview!: (value: Awaited<ReturnType<typeof api.pluginsOverview>>) => void;
    const realOverview = api.pluginsOverview.bind(api);
    const snapshot = await realOverview();
    vi.spyOn(api, "pluginsOverview").mockImplementationOnce(
      () =>
        new Promise((resolve) => {
          resolveOverview = resolve;
        }),
    );

    const overviewPromise = usePluginsStore.getState().loadOverview();
    const savedVoice = await usePluginsStore.getState().saveVoiceConfig({
      enabled: false,
      engine: "os_native",
      hotkey: "Option+V",
      floating_pill: false,
      tts_replies: true,
      include_active_window_default: true,
      mode: "push_to_talk",
      live_provider: "local_hybrid",
    });
    expect(savedVoice?.enabled).toBe(false);
    expect(usePluginsStore.getState().voiceConfig).toEqual(savedVoice);

    // Stale loadOverview resolves while overview was initially null -> preserves savedVoice.
    resolveOverview(snapshot);
    await overviewPromise;
    expect(usePluginsStore.getState().voiceConfig).toEqual(savedVoice);
    expect(usePluginsStore.getState().overview?.voice).toEqual(savedVoice);
    expect(
      usePluginsStore.getState().overview?.plugins.find((p) => p.id === "streaming_voice")?.enabled,
    ).toBe(false);

    // Second race: overview is already loaded; toggle computer_use while a slower loadOverview is in flight.
    vi.spyOn(api, "pluginsOverview").mockImplementationOnce(
      () =>
        new Promise((resolve) => {
          resolveOverview = resolve;
        }),
    );
    const secondLoad = usePluginsStore.getState().loadOverview();
    await usePluginsStore.getState().togglePlugin("computer_use", true);
    resolveOverview(snapshot);
    await secondLoad;
    expect(usePluginsStore.getState().overview?.computer_use.enabled).toBe(true);
    expect(usePluginsStore.getState().computerConfig?.enabled).toBe(true);
  });

  it("guards startPermissionPoll vs stopPermissionPoll races, isolates voiceStatusError, and preserves Tauri errors", async () => {
    // 1. Secondary voice status failure does not clear unrelated error.
    await usePluginsStore.getState().togglePlugin("unknown_plugin", true);
    expect(usePluginsStore.getState().error?.status).toBe(404);
    vi.spyOn(api, "voiceStatus").mockRejectedValueOnce(new Error("voice offline"));
    expect(await usePluginsStore.getState().loadVoiceStatus()).toBeNull();
    expect(usePluginsStore.getState().error?.status).toBe(404);
    expect(usePluginsStore.getState().voiceStatusError?.message).toBe("Something went wrong.");

    // 2. Poll race: stopPermissionPoll during pending startPermissionPoll prevents stale polling: true.
    let resolveStart!: (value: unknown) => void;
    const unregisterCallback = vi.fn();
    const invoke = vi.fn((command: string) => {
      if (command === "computer_permissions_start_poll") {
        return new Promise((resolve) => {
          resolveStart = resolve;
        });
      }
      if (command === "computer_permissions_stop_poll") {
        return Promise.resolve({
          platform: "macos",
          accessibility: false,
          screen_recording: false,
          microphone: false,
          all_granted: false,
          polling: false,
          panes: [],
        });
      }
      if (command === "plugin:event|listen") {
        return Promise.resolve(55);
      }
      if (command === "computer_permissions_open_pane") {
        return Promise.reject(new Error("System Settings unavailable"));
      }
      return Promise.resolve(null);
    });
    (window as unknown as { __TAURI_INTERNALS__?: unknown }).__TAURI_INTERNALS__ = {
      invoke,
      transformCallback: () => 33,
      unregisterCallback,
    };

    const startPromise = usePluginsStore.getState().startPermissionPoll(["accessibility"]);
    await vi.waitFor(() => expect(resolveStart).toBeDefined());
    await usePluginsStore.getState().stopPermissionPoll();
    resolveStart({
      platform: "macos",
      accessibility: false,
      screen_recording: false,
      microphone: false,
      all_granted: false,
      polling: true,
      panes: [],
    });
    await startPromise;
    expect(usePluginsStore.getState().permissions?.polling).toBe(false);

    // 3. Preserves real OS error text from Tauri IPC failures.
    expect(await usePluginsStore.getState().openPermissionPane("accessibility")).toBe(false);
    expect(usePluginsStore.getState().error?.code).toBe("desktop_bridge");
    expect(usePluginsStore.getState().error?.message).toBe("System Settings unavailable");
  });


  it("keeps only the latest voice status check: superseded calls resolve undefined and never set error", async () => {
    type Status = Awaited<ReturnType<typeof api.voiceStatus>>;
    const oldStatus: Status = { ready: false, engine: "builtin_sherpa", model_installed: false, model_name: "old", listening: false };
    const latest: Status = { ready: true, engine: "builtin_sherpa", model_installed: true, model_name: "latest", listening: false };
    let resolveOld!: (value: Status) => void;
    let resolveLatest!: (value: Status) => void;
    vi.spyOn(api, "voiceStatus")
      .mockImplementationOnce(() => new Promise((resolve) => { resolveOld = resolve; }))
      .mockImplementationOnce(() => new Promise((resolve) => { resolveLatest = resolve; }));

    const oldCheck = usePluginsStore.getState().loadVoiceStatus();
    const latestCheck = usePluginsStore.getState().loadVoiceStatus();
    resolveLatest(latest);
    expect(await latestCheck).toEqual(latest);
    expect(usePluginsStore.getState().voiceStatus?.model_name).toBe("latest");
    // The superseded call resolves after the newer success: it neither reports failure nor overwrites the status.
    resolveOld(oldStatus);
    expect(await oldCheck).toBeUndefined();
    expect(usePluginsStore.getState().voiceStatus?.model_name).toBe("latest");
    expect(usePluginsStore.getState().voiceStatusError).toBeNull();

    // A genuine failure is still null + voiceStatusError, and a later success clears the error.
    vi.spyOn(api, "voiceStatus").mockRejectedValueOnce(new Error("voice offline"));
    expect(await usePluginsStore.getState().loadVoiceStatus()).toBeNull();
    expect(usePluginsStore.getState().voiceStatusError?.message).toBe("Something went wrong.");
    vi.spyOn(api, "voiceStatus").mockResolvedValueOnce(latest);
    expect(await usePluginsStore.getState().loadVoiceStatus()).toEqual(latest);
    expect(usePluginsStore.getState().voiceStatusError).toBeNull();
  });

  it("keeps snap_shot plugin enabled state unified two-way with useUi.snapshotEnabled", async () => {
    useUi.getState().setPrefs({ snapshotEnabled: false });
    resetPluginsStore();
    await usePluginsStore.getState().loadOverview();
    expect(useUi.getState().snapshotEnabled).toBe(true);

    // Turning snap_shot off in Plugins updates useUi.snapshotEnabled.
    await usePluginsStore.getState().togglePlugin("snap_shot", false);
    expect(useUi.getState().snapshotEnabled).toBe(false);

    // Flipping useUi.snapshotEnabled back on propagates to snap_shot plugin toggle.
    const spy = vi.spyOn(api, "togglePlugin");
    useUi.getState().setPrefs({ snapshotEnabled: true });
    await vi.waitFor(() =>
      expect(usePluginsStore.getState().overview?.plugins.find((p) => p.id === "snap_shot")?.enabled).toBe(true),
    );
    expect(spy).toHaveBeenCalledWith("snap_shot", { enabled: true });

    // Failed toggle rolls back both plugin descriptor and useUi.snapshotEnabled.
    spy.mockRejectedValueOnce(new Error("toggle failed"));
    expect(await usePluginsStore.getState().togglePlugin("snap_shot", false)).toBeNull();
    expect(useUi.getState().snapshotEnabled).toBe(true);
  });

  it("queues user snapshotEnabled toggles during overview load and in-flight saves so the user wins", async () => {
    const overview = await api.pluginsOverview();
    let resolveOverview!: (value: typeof overview) => void;
    vi.spyOn(api, "pluginsOverview").mockImplementationOnce(() => new Promise((r) => { resolveOverview = r; }));
    const toggleSpy = vi.spyOn(api, "togglePlugin");

    // Race 1: user switches Snap Shot off while loadOverview() is still in flight.
    const loading = usePluginsStore.getState().loadOverview();
    useUi.getState().setPrefs({ snapshotEnabled: false });
    resolveOverview(overview);
    await loading;
    await vi.waitFor(() => expect(toggleSpy).toHaveBeenCalledWith("snap_shot", { enabled: false }));
    expect(useUi.getState().snapshotEnabled).toBe(false);
    expect(usePluginsStore.getState().overview?.plugins.find((p) => p.id === "snap_shot")?.enabled).toBe(false);

    // Race 2: user flips Snap Shot back off while an enable save is in flight.
    type Descriptor = NonNullable<Awaited<ReturnType<typeof api.togglePlugin>>>;
    let resolveFirst!: (value: Descriptor) => void;
    const snapDesc = overview.plugins.find((p) => p.id === "snap_shot")!;
    toggleSpy
      .mockImplementationOnce(() => new Promise((r) => { resolveFirst = r; }))
      .mockResolvedValueOnce({ ...snapDesc, enabled: false });
    const first = usePluginsStore.getState().togglePlugin("snap_shot", true);
    useUi.getState().setPrefs({ snapshotEnabled: false });
    resolveFirst({ ...snapDesc, enabled: true });
    await first;
    await vi.waitFor(() => expect(toggleSpy).toHaveBeenLastCalledWith("snap_shot", { enabled: false }));
    expect(useUi.getState().snapshotEnabled).toBe(false);
    expect(usePluginsStore.getState().overview?.plugins.find((p) => p.id === "snap_shot")?.enabled).toBe(false);
  });
});
