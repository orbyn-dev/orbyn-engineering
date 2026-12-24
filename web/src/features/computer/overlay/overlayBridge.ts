import { bridge } from "../../../api/bridge";
import {
  OVERLAY_COMMAND_EVENT,
  OVERLAY_MODE_EVENT,
  parseOverlayCommandEvent,
  parseOverlayModePayload,
  parseOverlayStateSnapshot,
  type DesktopOverlayCommand,
  type OverlayMode,
  type OverlayStateSnapshot,
} from "./overlayModel";

export const OVERLAY_STATE_COMMAND = "computer_overlay_state";

type TauriEventBridge = {
  invoke?: (command: string, args?: Record<string, unknown>) => unknown;
  transformCallback?: (callback: (event: unknown) => void, once?: boolean) => number;
  unregisterCallback?: (id: number) => void;
};

export interface OverlayBridgeHandlers {
  onCommand: (command: DesktopOverlayCommand) => void;
  onMode?: (mode: OverlayMode | null) => void;
}

function unwrapEventPayload(message: unknown): unknown {
  if (typeof message === "object" && message !== null && "payload" in message) {
    return (message as { payload: unknown }).payload;
  }
  return message;
}

/**
 * Subscribes to a Tauri event via `window.__TAURI_INTERNALS__` without importing `@tauri-apps/*`.
 * Passes the Tauri v2 `{ target: { kind: "Any" } }` listener target and guarantees both
 * `plugin:event|unlisten` and `unregisterCallback` run even when unmounted mid-registration.
 * Safely no-ops in plain browser / Vitest environments where `__TAURI_INTERNALS__` is absent.
 */
export function listenOverlayEvent(
  eventName: string,
  handler: (payload: unknown) => void,
): () => void {
  if (typeof window === "undefined") return () => undefined;

  const internals = bridge() as TauriEventBridge | undefined;
  const invoke = internals?.invoke;
  const transform = internals?.transformCallback;
  if (typeof invoke !== "function" || typeof transform !== "function") {
    return () => undefined;
  }

  let disposed = false, unregistered = false, listenStarted = false;
  let resolvedEventId: number | null = null;
  const callbackId = transform.call(internals, (msg) => { if (!disposed) handler(unwrapEventPayload(msg)); });
  const unregister = () => {
    if (unregistered) return;
    unregistered = true;
    try { internals?.unregisterCallback?.call(internals, callbackId); } catch { /* ignore */ }
  };
  const detach = (eventId: number) => {
    unregister();
    void Promise.resolve()
      .then(() => invoke.call(internals, "plugin:event|unlisten", { event: eventName, eventId }))
      .catch(() => undefined);
  };
  void Promise.resolve()
    .then(() => {
      if (disposed) return undefined;
      listenStarted = true;
      return invoke.call(internals, "plugin:event|listen", { event: eventName, target: { kind: "Any" }, handler: callbackId });
    })
    .then((result) => {
      if (!listenStarted) return;
      const eventId = typeof result === "number" ? result : callbackId;
      if (disposed) detach(eventId);
      else resolvedEventId = eventId;
    })
    .catch(() => unregister());
  return () => {
    if (disposed) return;
    disposed = true;
    if (resolvedEventId !== null) detach(resolvedEventId);
    else unregister();
  };
}

export function subscribeDesktopOverlay(handlers: OverlayBridgeHandlers): () => void {
  const unlistenCommand = listenOverlayEvent(OVERLAY_COMMAND_EVENT, (payload) => {
    const event = parseOverlayCommandEvent(payload);
    if (event) {
      if (event.mode !== undefined) {
        handlers.onMode?.(event.mode);
      }
      handlers.onCommand(event.command);
      return;
    }
    const mode = parseOverlayModePayload(payload);
    if (mode !== undefined) {
      handlers.onMode?.(mode);
    }
  });

  const unlistenMode = listenOverlayEvent(OVERLAY_MODE_EVENT, (payload) => {
    const mode = parseOverlayModePayload(payload);
    if (mode !== undefined) {
      handlers.onMode?.(mode);
    }
  });

  return () => {
    unlistenCommand();
    unlistenMode();
  };
}

/**
 * Fetches initial overlay state from Tauri (`computer_overlay_state`) right after listener
 * attachment so commands emitted before mount are not missed. Fails silently when unavailable.
 */
export async function fetchOverlayState(): Promise<OverlayStateSnapshot | null> {
  if (typeof window === "undefined") return null;

  const internals = bridge() as TauriEventBridge | undefined;
  const invoke = internals?.invoke;
  if (typeof invoke !== "function") return null;

  try {
    const raw = await Promise.resolve(invoke.call(internals, OVERLAY_STATE_COMMAND));
    return parseOverlayStateSnapshot(raw);
  } catch {
    return null;
  }
}
