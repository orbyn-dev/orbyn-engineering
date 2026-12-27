import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { installMockFetch, withTauriBridge as clearBridge } from "../../../test-support";
import { api } from "../api";
import {
  PERMISSIONS_UPDATED_EVENT,
  openPermissionPane,
  readPermissionsGuideStatus,
  resetPermissionsBridge,
  startPermissionsPoll,
  stopPermissionsPoll,
  subscribePermissionsUpdates,
  type PermissionsGuideStatus,
} from "./permissionsBridge";
import { resetPluginsStore, usePluginsStore } from "./pluginsStore";

function installStaleTauriBridge() {
  const callbacks = new Map<number, (event: unknown) => void>();
  let nextCb = 1;
  const invoke = vi.fn(async (command: string) => {
    if (command === "computer_permissions_status") {
      return {
        platform: "macos",
        accessibility: true,
        screen_recording: true,
        microphone: true,
        all_granted: true,
        polling: false,
        panes: [],
      };
    }
    if (command === "computer_permissions_open_pane") return { ok: true };
    if (command === "computer_permissions_start_poll") {
      return {
        platform: "macos",
        accessibility: false,
        screen_recording: false,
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
        screen_recording: false,
        microphone: false,
        all_granted: false,
        polling: false,
        panes: [],
      };
    }
    if (command === "plugin:event|listen") return 404;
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

  return { invoke, callbacks };
}

describe("permissionsBridge single-owner helper mode", () => {
  let mock: ReturnType<typeof installMockFetch>;

  beforeEach(() => {
    clearBridge();
    resetPluginsStore();
    resetPermissionsBridge();
    mock = installMockFetch();
  });

  afterEach(() => {
    vi.useRealTimers();
    clearBridge();
    resetPluginsStore();
    resetPermissionsBridge();
    vi.restoreAllMocks();
  });

  it("uses daemon helper TCC status authoritatively over stale Tauri shell status and routes pane open to POST /api/computer/permissions/open", async () => {
    const { invoke, callbacks } = installStaleTauriBridge();
    mock.plugins.setPermissions({
      platform: "macos",
      accessibility: false,
      screen_recording: true,
      microphone: false,
      helper_installed: true,
      helper_running: true,
      helper_bundle_id: "com.orbyn.computer-use",
      helper_bundle_path: "/Users/dev/Library/Application Support/Orbyn/Orbyn Computer Use.app",
      ad_hoc_signed: true,
      screen_recording_requires_relaunch: false,
    });

    const status = await readPermissionsGuideStatus();
    expect(status).toMatchObject({
      supported: true,
      platform: "macos",
      accessibility: false,
      screen_recording: true,
      microphone: false,
      helper_installed: true,
      helper_running: true,
      helper_bundle_id: "com.orbyn.computer-use",
      helper_bundle_path: "/Users/dev/Library/Application Support/Orbyn/Orbyn Computer Use.app",
      ad_hoc_signed: true,
      screen_recording_requires_relaunch: false,
    });
    expect(invoke).not.toHaveBeenCalledWith("computer_permissions_status");

    const openSpy = vi.spyOn(api, "openComputerPermissionPane");
    const opened = await openPermissionPane("accessibility");
    expect(opened).toBe(true);
    expect(openSpy).toHaveBeenCalledExactlyOnceWith("accessibility");
    expect(invoke).not.toHaveBeenCalledWith("computer_permissions_open_pane", expect.anything());

    // Stale Tauri shell events are ignored while helper mode is active.
    const updates: PermissionsGuideStatus[] = [];
    const unlisten = subscribePermissionsUpdates((next) => updates.push(next));
    const tauriCb = callbacks.get(1);
    expect(tauriCb).toBeDefined();
    tauriCb!({
      event: PERMISSIONS_UPDATED_EVENT,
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
    expect(updates).toEqual([]);
    unlisten();
  });

  it("polls GET /api/computer/permissions on a 1000ms interval in helper mode until required panes are granted without touching Tauri poll", async () => {
    vi.useFakeTimers();
    const { invoke } = installStaleTauriBridge();
    mock.plugins.setPermissions({
      platform: "macos",
      accessibility: false,
      screen_recording: false,
      microphone: false,
      helper_installed: true,
      helper_running: true,
      helper_bundle_id: "com.orbyn.computer-use",
    });

    const updates: PermissionsGuideStatus[] = [];
    const unlisten = subscribePermissionsUpdates((next) => updates.push(next));

    await readPermissionsGuideStatus();
    const started = await startPermissionsPoll(["accessibility"]);
    expect(started.polling).toBe(true);
    expect(started.helper_installed).toBe(true);
    expect(invoke).not.toHaveBeenCalledWith("computer_permissions_start_poll", expect.anything());

    // First tick: accessibility granted, screen_recording still pending -> keeps polling.
    mock.plugins.setPermissions({ accessibility: true, screen_recording: false });
    await vi.advanceTimersByTimeAsync(1000);
    expect(updates.at(-1)).toMatchObject({
      accessibility: true,
      screen_recording: false,
      polling: true,
    });

    // Second tick: both required panes granted -> emits polling: false and stops interval.
    mock.plugins.setPermissions({ accessibility: true, screen_recording: true });
    await vi.advanceTimersByTimeAsync(1000);
    expect(updates.at(-1)).toMatchObject({
      accessibility: true,
      screen_recording: true,
      polling: false,
    });

    const countAfterDone = updates.length;
    await vi.advanceTimersByTimeAsync(2000);
    expect(updates.length).toBe(countAfterDone);

    await stopPermissionsPoll();
    expect(invoke).not.toHaveBeenCalledWith("computer_permissions_stop_poll");
    unlisten();
  });

  it("preserves Tauri desktop permissions commands identically when helper_installed is false or absent", async () => {
    const { invoke } = installStaleTauriBridge();
    mock.plugins.setPermissions({
      platform: "windows",
      accessibility: false,
      screen_recording: false,
      microphone: false,
      helper_installed: false,
    });

    const status = await readPermissionsGuideStatus();
    expect(status.supported).toBe(true);
    expect(status.accessibility).toBe(true);
    expect(invoke).toHaveBeenCalledWith("computer_permissions_status");

    const openSpy = vi.spyOn(api, "openComputerPermissionPane");
    expect(await openPermissionPane("screen_recording")).toBe(true);
    expect(openSpy).not.toHaveBeenCalled();
    expect(invoke).toHaveBeenCalledWith("computer_permissions_open_pane", {
      pane: "screen_recording",
    });

    const poll = await startPermissionsPoll(["screen_recording"]);
    expect(poll.polling).toBe(true);
    expect(invoke).toHaveBeenCalledWith("computer_permissions_start_poll", {
      panes: ["screen_recording"],
    });

    await stopPermissionsPoll();
    expect(invoke).toHaveBeenCalledWith("computer_permissions_stop_poll");
  });

  it("restarts the helper via usePluginsStore.restartHelper and refreshes permissions immediately", async () => {
    mock.plugins.setPermissions({
      platform: "macos",
      accessibility: true,
      screen_recording: false,
      microphone: false,
      helper_installed: true,
      helper_running: false,
      helper_bundle_id: "com.orbyn.computer-use",
    });
    await usePluginsStore.getState().refreshPermissions();
    expect(usePluginsStore.getState().permissions?.helper_running).toBe(false);

    const restartSpy = vi.spyOn(api, "restartComputerHelper");
    const result = await usePluginsStore.getState().restartHelper();
    expect(restartSpy).toHaveBeenCalledTimes(1);
    expect(result).toMatchObject({ installed: true, running: true });
    expect(usePluginsStore.getState().permissions?.helper_running).toBe(true);
    expect(usePluginsStore.getState().helperRestartError).toBeNull();
  });

  it("probes daemon on cold load when helperModeActive is null inside Tauri, deduplicates probes, and gates Tauri events until helperModeActive is false", async () => {
    const { invoke, callbacks } = installStaleTauriBridge();
    let resolveProbe!: (value: Awaited<ReturnType<typeof api.computerPermissions>>) => void;
    const permSpy = vi.spyOn(api, "computerPermissions").mockImplementation(
      () =>
        new Promise((resolve) => {
          resolveProbe = resolve;
        }),
    );
    const openSpy = vi
      .spyOn(api, "openComputerPermissionPane")
      .mockResolvedValue({ opened: true, ok: true, pane: "accessibility" });

    // While helperModeActive is null, Tauri events must NOT be forwarded.
    const updates: PermissionsGuideStatus[] = [];
    const unlisten = subscribePermissionsUpdates((next) => updates.push(next));
    callbacks.get(1)?.({
      event: PERMISSIONS_UPDATED_EVENT,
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
    expect(updates).toEqual([]);

    // Concurrent openPermissionPane + startPermissionsPoll on cold load deduplicate to one daemon probe.
    const openPromise = openPermissionPane("accessibility");
    const pollPromise = startPermissionsPoll(["accessibility"]);
    expect(permSpy).toHaveBeenCalledTimes(1);

    resolveProbe({
      platform: "macos",
      accessibility: false,
      screen_recording: false,
      microphone: false,
      helper_installed: true,
      helper_running: true,
    });
    expect(await openPromise).toBe(true);
    const pollStatus = await pollPromise;
    expect(pollStatus.helper_installed).toBe(true);
    expect(pollStatus.polling).toBe(true);
    expect(openSpy).toHaveBeenCalledExactlyOnceWith("accessibility");
    expect(invoke).not.toHaveBeenCalledWith("computer_permissions_open_pane", expect.anything());
    expect(invoke).not.toHaveBeenCalledWith("computer_permissions_start_poll", expect.anything());
    await stopPermissionsPoll();
    unlisten();
  });

  it("rethrows AbortError and helper-mode daemon errors without falling back to stale Tauri shell status", async () => {
    const { invoke } = installStaleTauriBridge();

    // 1. AbortError rethrows immediately without consulting Tauri.
    const controller = new AbortController();
    controller.abort();
    const abortErr = Object.assign(new Error("aborted"), { name: "AbortError" });
    vi.spyOn(api, "computerPermissions").mockRejectedValueOnce(abortErr);
    await expect(readPermissionsGuideStatus(controller.signal)).rejects.toBe(abortErr);
    expect(invoke).not.toHaveBeenCalledWith("computer_permissions_status");

    // 2. Once helper mode is confirmed active, a transient daemon error rethrows instead of falling back to Tauri.
    mock.plugins.setPermissions({
      platform: "macos",
      accessibility: false,
      screen_recording: false,
      microphone: false,
      helper_installed: true,
      helper_running: true,
    });
    await readPermissionsGuideStatus();
    const daemonErr = new Error("daemon restarting");
    vi.spyOn(api, "computerPermissions").mockRejectedValueOnce(daemonErr);
    await expect(readPermissionsGuideStatus()).rejects.toBe(daemonErr);
    expect(invoke).not.toHaveBeenCalledWith("computer_permissions_status");
  });

  it("sequence-guards permissions in loadComputerDetails against newer refreshPermissions updates", async () => {
    type Perm = Awaited<ReturnType<typeof api.computerPermissions>>;
    let resolveStale!: (value: Perm) => void;
    const stalePromise = new Promise<Perm>((resolve) => {
      resolveStale = resolve;
    });
    vi.spyOn(api, "computerPermissions")
      .mockImplementationOnce(() => stalePromise)
      .mockResolvedValueOnce({
        platform: "macos",
        accessibility: true,
        screen_recording: true,
        microphone: true,
        helper_installed: true,
        helper_running: true,
      });

    const loadDetails = usePluginsStore.getState().loadComputerDetails();
    await usePluginsStore.getState().refreshPermissions();
    expect(usePluginsStore.getState().permissions).toMatchObject({
      accessibility: true,
      helper_installed: true,
    });

    // Stale loadComputerDetails permissions finishes later and must not overwrite newer state.
    resolveStale({
      platform: "macos",
      accessibility: false,
      screen_recording: false,
      microphone: false,
      helper_installed: false,
    });
    await loadDetails;
    expect(usePluginsStore.getState().permissions).toMatchObject({
      accessibility: true,
      helper_installed: true,
    });
  });

  it("populates permissions, grants, and history immediately while listComputerApps is still pending, then updates runningApps with sequence guards", async () => {
    type Apps = Awaited<ReturnType<typeof api.listComputerApps>>;
    let resolveSlowApps!: (apps: Apps) => void;
    const appsSpy = vi
      .spyOn(api, "listComputerApps")
      .mockImplementationOnce(() => new Promise<Apps>((resolve) => { resolveSlowApps = resolve; }));

    mock.plugins.setPermissions({
      platform: "macos", accessibility: true, screen_recording: true, microphone: false,
      helper_installed: true, helper_running: true,
    });
    await usePluginsStore.getState().upsertGrant({
      app_id: "com.apple.Safari", bundle_or_aumid: "com.apple.Safari", display_name: "Safari", decision: "always_allow",
    });

    await usePluginsStore.getState().loadComputerDetails();
    expect(usePluginsStore.getState().permissions).toMatchObject({ accessibility: true, screen_recording: true, helper_installed: true });
    expect(usePluginsStore.getState().grants.map((g) => g.app_id)).toEqual(["com.apple.Safari"]);
    expect(usePluginsStore.getState().history).toHaveLength(2);
    expect(usePluginsStore.getState().runningApps).toEqual([]);
    expect(appsSpy).toHaveBeenCalledTimes(1);

    const safariApp = { id: "com.apple.Safari", name: "Safari", pid: 42, bundle_id: "com.apple.Safari", is_active: true };
    resolveSlowApps([safariApp]);
    await vi.waitFor(() => expect(usePluginsStore.getState().runningApps).toEqual([safariApp]));

    // Sequence guard: slower loadComputerDetails runningApps must not overwrite a newer loadRunningApps.
    let resolveStaleApps!: (apps: Apps) => void;
    const notesApp = { id: "com.apple.Notes", name: "Notes", pid: 99, bundle_id: "com.apple.Notes", is_active: false };
    appsSpy
      .mockImplementationOnce(() => new Promise<Apps>((resolve) => { resolveStaleApps = resolve; }))
      .mockResolvedValueOnce([notesApp]);
    await usePluginsStore.getState().loadComputerDetails();
    await usePluginsStore.getState().loadRunningApps();
    expect(usePluginsStore.getState().runningApps).toEqual([notesApp]);
    resolveStaleApps([safariApp]);
    await Promise.resolve();
    await Promise.resolve();
    expect(usePluginsStore.getState().runningApps).toEqual([notesApp]);
  });

  it("keeps details when a superseded permission read fails after the helper poll starts", async () => {
    let rejectRead!: (error: Error) => void;
    vi.spyOn(api, "computerPermissions")
      .mockImplementationOnce(() => new Promise<never>((_, reject) => { rejectRead = reject; }))
      .mockResolvedValue({
        platform: "macos", accessibility: false, screen_recording: true, microphone: false,
        helper_installed: true, helper_running: true,
      });

    const details = usePluginsStore.getState().loadComputerDetails();
    expect((await usePluginsStore.getState().startPermissionPoll())?.polling).toBe(true);
    rejectRead(new Error("superseded daemon read"));
    await details;
    expect(usePluginsStore.getState().error).toBeNull();
    expect(usePluginsStore.getState().history).toHaveLength(2);
    expect(usePluginsStore.getState().permissions).toMatchObject({ polling: true, helper_installed: true });
  });

  it("keeps a new helper poll alive when an older refresh reports no helper", async () => {
    vi.useFakeTimers();
    type Perm = Awaited<ReturnType<typeof api.computerPermissions>>;
    const base: Perm = {
      platform: "macos",
      accessibility: false,
      screen_recording: true,
      microphone: false,
      helper_installed: true,
      helper_running: true,
    };
    let finishRefresh!: (status: Perm) => void;
    const read = vi.spyOn(api, "computerPermissions")
      .mockImplementationOnce(() => new Promise<Perm>((resolve) => { finishRefresh = resolve; }))
      .mockResolvedValueOnce(base)
      .mockResolvedValue({ ...base, accessibility: true });

    const stale = usePluginsStore.getState().refreshPermissions();
    expect((await usePluginsStore.getState().startPermissionPoll())?.polling).toBe(true);
    finishRefresh({ ...base, helper_installed: false, helper_running: false });
    expect(await stale).toBeNull();
    await vi.advanceTimersByTimeAsync(1000);
    expect(read).toHaveBeenCalledTimes(3);
    expect(usePluginsStore.getState().permissions).toMatchObject({
      helper_installed: true, accessibility: true, polling: false,
    });
    await vi.advanceTimersByTimeAsync(2000);
    expect(read).toHaveBeenCalledTimes(3);
  });

  it("guards helperPollInflight reset with poll generation and stops active helper poll on focus refresh", async () => {
    vi.useFakeTimers();
    type Perm = Awaited<ReturnType<typeof api.computerPermissions>>;
    const pending: Array<(value: Perm) => void> = [];
    const base: Perm = {
      platform: "macos",
      accessibility: false,
      screen_recording: false,
      microphone: false,
      helper_installed: true,
      helper_running: true,
    };

    mock.plugins.setPermissions(base);
    await readPermissionsGuideStatus();

    const permSpy = vi
      .spyOn(api, "computerPermissions")
      .mockResolvedValueOnce(base) // startPermissionsPoll #1 initial
      .mockImplementationOnce(() => new Promise<Perm>((r) => pending.push(r))) // gen 1 tick 1 (hangs)
      .mockResolvedValueOnce(base) // startPermissionsPoll #2 initial
      .mockImplementationOnce(() => new Promise<Perm>((r) => pending.push(r))) // gen 2 tick 1 (in flight)
      .mockResolvedValueOnce({ ...base, accessibility: true, screen_recording: true }); // gen 2 tick 2 (should NOT fire while tick 1 is still in flight)

    await startPermissionsPoll();
    await vi.advanceTimersByTimeAsync(1000);
    expect(pending).toHaveLength(1);

    // Restart poll (gen 2) and trigger its first tick (in flight).
    await startPermissionsPoll();
    await vi.advanceTimersByTimeAsync(1000);
    expect(pending).toHaveLength(2);

    // Resolve stale gen 1 tick: its .finally must NOT clear gen 2's helperPollInflight!
    pending[0]!(base);
    await Promise.resolve();
    await Promise.resolve();

    const callsBeforeExtraTick = permSpy.mock.calls.length;
    await vi.advanceTimersByTimeAsync(1000);
    expect(permSpy.mock.calls.length).toBe(callsBeforeExtraTick);

    // Now finish gen 2 tick 1; focus refresh with all required panes granted stops polling cleanly.
    pending[1]!(base);
    await Promise.resolve();
    await Promise.resolve();
    permSpy.mockResolvedValueOnce({ ...base, accessibility: true, screen_recording: true });
    const refreshed = await usePluginsStore.getState().refreshPermissions();
    expect(refreshed?.polling).toBe(false);
    expect(refreshed?.accessibility).toBe(true);
    expect(refreshed?.screen_recording).toBe(true);

    // Mock returns 422 when helper is not installed.
    mock.plugins.setPermissions({ helper_installed: false });
    await expect(api.restartComputerHelper()).rejects.toMatchObject({ status: 422 });
  });

  it("computes all_granted from accessibility && screen_recording without requiring helper microphone permission", async () => {
    mock.plugins.setPermissions({
      platform: "macos",
      accessibility: true,
      screen_recording: true,
      microphone: false,
      helper_installed: true,
      helper_running: true,
      helper_bundle_id: "com.orbyn.computer-use",
    });
    const granted = await readPermissionsGuideStatus();
    expect(granted.all_granted).toBe(true);
    expect(granted.microphone).toBe(false);

    mock.plugins.setPermissions({
      accessibility: true,
      screen_recording: false,
      microphone: true,
    });
    const missingScreen = await readPermissionsGuideStatus();
    expect(missingScreen.all_granted).toBe(false);
  });

  it("does not spin forever on helper microphone polling", async () => {
    vi.useFakeTimers();
    mock.plugins.setPermissions({
      platform: "macos",
      accessibility: false,
      screen_recording: false,
      microphone: false,
      helper_installed: true,
      helper_running: true,
      helper_bundle_id: "com.orbyn.computer-use",
    });
    await readPermissionsGuideStatus();

    const permSpy = vi.spyOn(api, "computerPermissions");
    const micOnly = await startPermissionsPoll(["microphone"]);
    expect(micOnly.polling).toBe(false);
    const callsAfterMicOnly = permSpy.mock.calls.length;
    await vi.advanceTimersByTimeAsync(3000);
    expect(permSpy.mock.calls.length).toBe(callsAfterMicOnly);

    // Mixed panes stop polling as soon as accessibility + screen_recording are granted even if microphone stays false.
    const updates: PermissionsGuideStatus[] = [];
    const unlisten = subscribePermissionsUpdates((next) => updates.push(next));
    const mixed = await startPermissionsPoll(["accessibility", "microphone"]);
    expect(mixed.polling).toBe(true);
    mock.plugins.setPermissions({ accessibility: true, screen_recording: true, microphone: false });
    await vi.advanceTimersByTimeAsync(1000);
    expect(updates.at(-1)).toMatchObject({
      accessibility: true,
      screen_recording: true,
      microphone: false,
      polling: false,
    });
    const callsAfterMixed = permSpy.mock.calls.length;
    await vi.advanceTimersByTimeAsync(3000);
    expect(permSpy.mock.calls.length).toBe(callsAfterMixed);
    unlisten();
  });
});
