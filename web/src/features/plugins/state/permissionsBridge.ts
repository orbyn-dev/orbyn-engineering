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
    typeof raw.all_granted === "boolean" ? raw.all_granted : accessibility && screenRecording && microphone;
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

function fromSystemStatus(status: SystemPermissionStatus): PermissionsGuideStatus {
  const allGranted = status.accessibility && status.screen_recording && status.microphone;
  return {
    supported: false,
    platform: status.platform,
    accessibility: status.accessibility,
    screen_recording: status.screen_recording,
    microphone: status.microphone,
    all_granted: allGranted,
    polling: false,
    panes: buildPanes(status.accessibility, status.screen_recording, status.microphone),
    ...(status.detail !== undefined ? { detail: status.detail } : {}),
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
 * Reads OS permission status via Tauri `computer_permissions_status` when inside the desktop shell,
 * falling back to `GET /api/computer/permissions` outside Tauri.
 */
export async function readPermissionsGuideStatus(signal?: AbortSignal): Promise<PermissionsGuideStatus> {
  const internals = getBridge();
  if (typeof internals?.invoke === "function") {
    try {
      const raw = await Promise.resolve(internals.invoke.call(internals, "computer_permissions_status"));
      const parsed = parseDesktopStatus(raw);
      if (parsed) return parsed;
    } catch {
      // Fall through to HTTP service capability check when desktop command is unavailable.
    }
  }
  const fallback = await api.computerPermissions(signal);
  return fromSystemStatus(fallback);
}

/**
 * Opens the requested OS System Settings privacy pane via Tauri `computer_permissions_open_pane`.
 * Returns `false` when running outside the desktop shell.
 */
export async function openPermissionPane(pane: PermissionPane): Promise<boolean> {
  const internals = getBridge();
  if (typeof internals?.invoke !== "function") return false;
  await Promise.resolve(internals.invoke.call(internals, "computer_permissions_open_pane", { pane }));
  return true;
}

/**
 * Starts the 1000ms desktop permission poll via `computer_permissions_start_poll`,
 * falling back to a single non-polling capability read outside Tauri.
 */
export async function startPermissionsPoll(panes?: PermissionPane[]): Promise<PermissionsGuideStatus> {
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
  return readPermissionsGuideStatus();
}

/** Stops any active desktop permission poll via `computer_permissions_stop_poll`. */
export async function stopPermissionsPoll(): Promise<PermissionsGuideStatus | null> {
  const internals = getBridge();
  if (typeof internals?.invoke !== "function") return null;
  const raw = await Promise.resolve(internals.invoke.call(internals, "computer_permissions_stop_poll"));
  return parseDesktopStatus(raw);
}

/**
 * Subscribes to `"computer:permissions_updated"` Tauri events without importing `@tauri-apps/*`.
 * Safely no-ops in browser / Vitest environments lacking `__TAURI_INTERNALS__`.
 */
export function subscribePermissionsUpdates(
  handler: (status: PermissionsGuideStatus) => void,
): () => void {
  const internals = getBridge();
  const invoke = internals?.invoke;
  const transform = internals?.transformCallback;
  if (typeof invoke !== "function" || typeof transform !== "function") {
    return () => undefined;
  }

  let disposed = false;
  let unregistered = false;
  let resolvedEventId: number | null = null;

  const callbackId = transform.call(internals, (message) => {
    if (disposed) return;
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
    if (disposed) return;
    disposed = true;
    if (resolvedEventId !== null) {
      detach(resolvedEventId);
    }
  };
}
