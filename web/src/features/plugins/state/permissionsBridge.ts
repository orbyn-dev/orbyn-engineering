import { bridge } from "../../../api/bridge";
import type { SystemPermissionStatus } from "../../../api/types";
import { api } from "../api";

export const PERMISSIONS_UPDATED_EVENT = "computer:permissions_updated";

export type PermissionPane = "accessibility" | "screen_recording" | "microphone";

export interface PermissionPaneStatus {
  pane: PermissionPane;
  granted: boolean;
  settings_url: string;
}

export interface PermissionsGuideStatus {
  supported: boolean;
  platform: string;
  accessibility: boolean;
  screen_recording: boolean;
  microphone: boolean;
  all_granted: boolean;
  polling: boolean;
  panes: PermissionPaneStatus[];
  detail?: string;
  screen_recording_requires_relaunch?: boolean;
  ad_hoc_signed?: boolean;
  helper_installed?: boolean;
  helper_running?: boolean;
  helper_bundle_id?: string;
  helper_bundle_path?: string;
}

const HELPER_POLL_INTERVAL_MS = 1000;

let helperModeActive: boolean | null = null;
let helperProbeInflight: Promise<SystemPermissionStatus | null> | null = null;
let helperPollTimer: ReturnType<typeof setInterval> | null = null;
let helperPollInflight = false;
let helperPollGen = 0;
let bridgeResetSeq = 0;
const helperSubscribers = new Set<(status: PermissionsGuideStatus) => void>();

function clearHelperPollTimer(): void {
  if (helperPollTimer !== null) {
    clearInterval(helperPollTimer);
    helperPollTimer = null;
  }
  helperPollInflight = false;
}

function emitHelperUpdate(status: PermissionsGuideStatus): void {
  for (const listener of [...helperSubscribers]) {
    listener(status);
  }
}

function isAbortError(error: unknown, signal?: AbortSignal): boolean {
  if (signal?.aborted) return true;
  return (
    (error instanceof Error && error.name === "AbortError") ||
    (isRecord(error) && error.name === "AbortError")
  );
}

function isHelperPollDone(status: SystemPermissionStatus, panes?: PermissionPane[]): boolean {
  const required = panes?.filter((pane) => pane !== "microphone");
  if (panes && panes.length > 0 && (!required || required.length === 0)) {
    return true;
  }
  return status.accessibility && status.screen_recording;
}

/** Resets helper-backed mode and polling state (used by store reset / tests). */
export function resetPermissionsBridge(): void {
  bridgeResetSeq += 1;
  helperPollGen += 1;
  clearHelperPollTimer();
  helperModeActive = null;
  helperProbeInflight = null;
  helperSubscribers.clear();
}

async function probeHelperMode(): Promise<SystemPermissionStatus | null> {
  if (helperProbeInflight) return helperProbeInflight;
  const rSeq = bridgeResetSeq;
  const pending = api
    .computerPermissions()
    .then((daemon) => {
      if (rSeq === bridgeResetSeq) {
        helperModeActive = daemon.helper_installed === true;
      }
      return daemon;
    })
    .catch((error) => {
      if (isAbortError(error)) throw error;
      if (rSeq === bridgeResetSeq && helperModeActive === null) {
        helperModeActive = false;
      }
      return null;
    })
    .finally(() => {
      if (helperProbeInflight === pending) helperProbeInflight = null;
    });
  helperProbeInflight = pending;
  return pending;
}

type TauriEventBridge = {
  invoke?: (command: string, args?: Record<string, unknown>) => unknown;
  transformCallback?: (callback: (event: unknown) => void, once?: boolean) => number;
  unregisterCallback?: (id: number) => void;
};

const MACOS_PANE_URLS: Record<PermissionPane, string> = {
  accessibility: "x-apple.systempreferences:com.apple.preference.security?Privacy_Accessibility",
  screen_recording: "x-apple.systempreferences:com.apple.preference.security?Privacy_ScreenCapture",
  microphone: "x-apple.systempreferences:com.apple.preference.security?Privacy_Microphone",
};

const ALL_PANES: readonly PermissionPane[] = ["accessibility", "screen_recording", "microphone"];

function isRecord(value: unknown): value is Record<string, unknown> {
  return typeof value === "object" && value !== null && !Array.isArray(value);
}

function isPane(value: unknown): value is PermissionPane {
  return value === "accessibility" || value === "screen_recording" || value === "microphone";
}

function unwrapEventPayload(message: unknown): unknown {
  if (isRecord(message) && "payload" in message) {
    return message.payload;
  }
  return message;
}

function buildPanes(accessibility: boolean, screenRecording: boolean, microphone: boolean): PermissionPaneStatus[] {
  const grantedByPane: Record<PermissionPane, boolean> = {
    accessibility,
    screen_recording: screenRecording,
    microphone,
  };
  return ALL_PANES.map((pane) => ({
    pane,
    granted: grantedByPane[pane],
    settings_url: MACOS_PANE_URLS[pane],
  }));
}

function parseDesktopStatus(raw: unknown): PermissionsGuideStatus | null {
  if (!isRecord(raw)) return null;
  const accessibility = raw.accessibility === true;
  const screenRecording = raw.screen_recording === true;
  const microphone = raw.microphone === true;
  const platform = typeof raw.platform === "string" ? raw.platform : "unknown";
  const allGranted =
    typeof raw.all_granted === "boolean" ? raw.all_granted : accessibility && screenRecording;
  const polling = raw.polling === true;
  const parsedPanes: PermissionPaneStatus[] = Array.isArray(raw.panes)
    ? raw.panes.flatMap((item): PermissionPaneStatus[] => {
        if (!isRecord(item) || !isPane(item.pane)) return [];
        return [
          {
            pane: item.pane,
            granted: item.granted === true,
            settings_url: typeof item.settings_url === "string" ? item.settings_url : MACOS_PANE_URLS[item.pane],
          },
        ];
      })
    : buildPanes(accessibility, screenRecording, microphone);

  return {
    supported: true,
    platform,
    accessibility,
    screen_recording: screenRecording,
    microphone,
    all_granted: allGranted,
    polling,
    panes: parsedPanes.length > 0 ? parsedPanes : buildPanes(accessibility, screenRecording, microphone),
    ...(typeof raw.screen_recording_requires_relaunch === "boolean"
      ? { screen_recording_requires_relaunch: raw.screen_recording_requires_relaunch }
      : {}),
    ...(typeof raw.ad_hoc_signed === "boolean" ? { ad_hoc_signed: raw.ad_hoc_signed } : {}),
  };
}

function fromSystemStatus(status: SystemPermissionStatus, polling = false): PermissionsGuideStatus {
  const helperInstalled = status.helper_installed === true;
  const allGranted = status.accessibility && status.screen_recording;
  return {
    supported: helperInstalled,
    platform: status.platform,
    accessibility: status.accessibility,
    screen_recording: status.screen_recording,
    microphone: status.microphone,
    all_granted: allGranted,
    polling,
    panes: buildPanes(status.accessibility, status.screen_recording, status.microphone),
    ...(status.detail !== undefined ? { detail: status.detail } : {}),
    ...(typeof status.helper_installed === "boolean" ? { helper_installed: status.helper_installed } : {}),
    ...(typeof status.helper_running === "boolean" ? { helper_running: status.helper_running } : {}),
    ...(typeof status.helper_bundle_id === "string" ? { helper_bundle_id: status.helper_bundle_id } : {}),
    ...(typeof status.helper_bundle_path === "string" ? { helper_bundle_path: status.helper_bundle_path } : {}),
    ...(typeof status.ad_hoc_signed === "boolean" ? { ad_hoc_signed: status.ad_hoc_signed } : {}),
    ...(typeof status.screen_recording_requires_relaunch === "boolean"
      ? { screen_recording_requires_relaunch: status.screen_recording_requires_relaunch }
      : {}),
  };
}

function getBridge(): TauriEventBridge | undefined {
  if (typeof window === "undefined") return undefined;
  return bridge() as TauriEventBridge | undefined;
}

/** Whether the Tauri desktop permissions guide commands are available. */
export function isPermissionsBridgeAvailable(): boolean {
  return typeof getBridge()?.invoke === "function";
}

/**
 * Reads OS permission status. Queries `GET /api/computer/permissions` first: when the
 * privileged `Orbyn Computer Use.app` helper is installed (`helper_installed === true`),
 * the daemon status is authoritative so the Tauri shell never overwrites helper TCC state.
 * Otherwise falls back to Tauri `computer_permissions_status` on desktop, or the daemon response.
 */
export async function readPermissionsGuideStatus(signal?: AbortSignal): Promise<PermissionsGuideStatus> {
  // Starting, stopping or resetting a poll supersedes any older status read.
  const gen = helperPollGen;
  const wasHelperMode = helperModeActive === true;
  let daemonStatus: SystemPermissionStatus | null = null;
  let daemonError: unknown = null;
  try {
    daemonStatus = await api.computerPermissions(signal);
    if (gen !== helperPollGen) return fromSystemStatus(daemonStatus, false);
    if (daemonStatus.helper_installed === true) {
      helperModeActive = true;
      return fromSystemStatus(daemonStatus, helperPollTimer !== null);
    }
    helperModeActive = false;
    clearHelperPollTimer();
  } catch (error) {
    if (isAbortError(error, signal) || wasHelperMode || gen !== helperPollGen) {
      throw error;
    }
    daemonError = error;
  }

  const internals = getBridge();
  if (typeof internals?.invoke === "function") {
    try {
      const raw = await Promise.resolve(internals.invoke.call(internals, "computer_permissions_status"));
      const parsed = parseDesktopStatus(raw);
      if (parsed) {
        if (gen === helperPollGen) helperModeActive = false;
        return parsed;
      }
    } catch {
      // Fall through to daemon response or error when desktop command is unavailable.
    }
  }
  if (daemonStatus) return fromSystemStatus(daemonStatus, false);
  throw daemonError;
}

/**
 * Opens the requested OS System Settings privacy pane.
 * Uses `POST /api/computer/permissions/open` when helper-backed mode is active so
 * `Orbyn Computer Use.app` registers itself in System Settings; otherwise uses Tauri.
 */
export async function openPermissionPane(pane: PermissionPane): Promise<boolean> {
  if (helperModeActive === null) {
    await probeHelperMode();
  }
  if (helperModeActive === true) {
    const res = await api.openComputerPermissionPane(pane);
    return res.opened;
  }
  const internals = getBridge();
  if (typeof internals?.invoke !== "function") return false;
  await Promise.resolve(internals.invoke.call(internals, "computer_permissions_open_pane", { pane }));
  return true;
}

/**
 * Starts the 1000ms permission poll.
 * In helper-backed mode, polls `GET /api/computer/permissions` until required panes are granted
 * without calling Tauri `computer_permissions_start_poll`. Otherwise uses Tauri or a single read.
 */
export async function startPermissionsPoll(panes?: PermissionPane[]): Promise<PermissionsGuideStatus> {
  const rSeq = bridgeResetSeq;
  clearHelperPollTimer();
  const gen = ++helperPollGen;
  let initialDaemon: SystemPermissionStatus | null = null;
  if (helperModeActive === null) {
    initialDaemon = await probeHelperMode();
    if (rSeq !== bridgeResetSeq || gen !== helperPollGen) {
      return fromSystemStatus(
        initialDaemon ?? { accessibility: false, screen_recording: false, microphone: false, platform: "unknown" },
        false,
      );
    }
  }

  if (helperModeActive === true) {
    const daemon = initialDaemon ?? (await api.computerPermissions());
    if (rSeq !== bridgeResetSeq || gen !== helperPollGen) return fromSystemStatus(daemon, false);
    if (daemon.helper_installed === true) {
      const done = isHelperPollDone(daemon, panes);
      if (!done) {
        helperPollTimer = setInterval(() => {
          if (helperPollInflight || gen !== helperPollGen || rSeq !== bridgeResetSeq) return;
          helperPollInflight = true;
          void api
            .computerPermissions()
            .then((next) => {
              if (gen !== helperPollGen || rSeq !== bridgeResetSeq) return;
              const finished = next.helper_installed !== true || isHelperPollDone(next, panes);
              if (finished) clearHelperPollTimer();
              emitHelperUpdate(fromSystemStatus(next, !finished));
            })
            .catch(() => undefined)
            .finally(() => {
              if (gen === helperPollGen) helperPollInflight = false;
            });
        }, HELPER_POLL_INTERVAL_MS);
      }
      return fromSystemStatus(daemon, !done);
    }
    if (rSeq === bridgeResetSeq) helperModeActive = false;
  }

  const internals = getBridge();
  if (typeof internals?.invoke === "function") {
    const args = panes && panes.length > 0 ? { panes } : {};
    const raw = await Promise.resolve(
      internals.invoke.call(internals, "computer_permissions_start_poll", args),
    );
    const parsed = parseDesktopStatus(raw);
    if (parsed) return parsed;
    throw new Error("Invalid desktop permissions poll response.");
  }
  return initialDaemon ? fromSystemStatus(initialDaemon, false) : readPermissionsGuideStatus();
}

/** Stops any active helper-backed or desktop permission poll. */
export async function stopPermissionsPoll(): Promise<PermissionsGuideStatus | null> {
  helperPollGen += 1;
  const hadHelperPoll = helperPollTimer !== null;
  clearHelperPollTimer();
  if (helperModeActive || hadHelperPoll) return null;
  const internals = getBridge();
  if (typeof internals?.invoke !== "function") return null;
  const raw = await Promise.resolve(internals.invoke.call(internals, "computer_permissions_stop_poll"));
  return parseDesktopStatus(raw);
}

/**
 * Subscribes to helper-backed poll updates and `"computer:permissions_updated"` Tauri events
 * without importing `@tauri-apps/*`. Tauri shell events are ignored while helper mode is active.
 */
export function subscribePermissionsUpdates(
  handler: (status: PermissionsGuideStatus) => void,
): () => void {
  helperSubscribers.add(handler);
  const internals = getBridge();
  const invoke = internals?.invoke;
  const transform = internals?.transformCallback;
  if (typeof invoke !== "function" || typeof transform !== "function") {
    return () => {
      helperSubscribers.delete(handler);
    };
  }

  let disposed = false;
  let unregistered = false;
  let resolvedEventId: number | null = null;

  const callbackId = transform.call(internals, (message) => {
    if (disposed || helperModeActive !== false) return;
    const parsed = parseDesktopStatus(unwrapEventPayload(message));
    if (parsed) handler(parsed);
  });

  const unregisterCallback = internals?.unregisterCallback;
  const unregister = () => {
    if (unregistered) return;
    unregistered = true;
    if (typeof unregisterCallback === "function") {
      try {
        unregisterCallback.call(internals, callbackId);
      } catch {
        // Ignore bridge cleanup errors after disposal.
      }
    }
  };

  const detach = (eventId: number) => {
    unregister();
    void Promise.resolve(
      invoke.call(internals, "plugin:event|unlisten", {
        event: PERMISSIONS_UPDATED_EVENT,
        eventId,
      }),
    ).catch(() => undefined);
  };

  void Promise.resolve(
    invoke.call(internals, "plugin:event|listen", {
      event: PERMISSIONS_UPDATED_EVENT,
      target: { kind: "Any" },
      handler: callbackId,
    }),
  )
    .then((result) => {
      const eventId = typeof result === "number" ? result : callbackId;
      if (disposed) {
        detach(eventId);
      } else {
        resolvedEventId = eventId;
      }
    })
    .catch(() => {
      unregister();
    });

  return () => {
    helperSubscribers.delete(handler);
    if (disposed) return;
    disposed = true;
    if (resolvedEventId !== null) {
      detach(resolvedEventId);
    }
  };
}
