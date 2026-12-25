import { bridge } from "../../../api/bridge";
import { DOUBLE_ESC_WINDOW_MS } from "../../../product/shell/shortcutLabels";

export { DOUBLE_ESC_WINDOW_MS };

export interface ComputerSafetyStartOptions {
  pointerPause?: boolean;
  doubleEscAbort?: boolean;
  initialAnchor?: { x: number; y: number } | null;
}

export interface ComputerSafetyConfigureOptions {
  pointerPause?: boolean;
  doubleEscAbort?: boolean;
}

type TauriBridge = {
  invoke?: (command: string, args?: Record<string, unknown>) => unknown;
  transformCallback?: (callback: (event: unknown) => void, once?: boolean) => number;
  unregisterCallback?: (id: number) => void;
};

function isRecord(value: unknown): value is Record<string, unknown> {
  return typeof value === "object" && value !== null && !Array.isArray(value);
}

function unwrapEventPayload(message: unknown): unknown {
  return isRecord(message) && "payload" in message ? message.payload : message;
}

function getSafetyBridge(): TauriBridge | undefined {
  if (typeof window === "undefined") return undefined;
  return bridge() as TauriBridge | undefined;
}

let helperOwnedSafety = false;
const helperOwnedListeners = new Set<(owned: boolean) => void>();

/** Marks whether the privileged `Orbyn Computer Use.app` helper owns macOS safety hooks. */
export function setComputerSafetyHelperOwned(owned: boolean): void {
  if (helperOwnedSafety === owned) return;
  helperOwnedSafety = owned;
  for (const listener of [...helperOwnedListeners]) {
    listener(owned);
  }
}

/** Subscribes to changes in helper safety ownership (e.g. cold-start disarm). */
export function subscribeComputerSafetyHelperOwned(
  listener: (owned: boolean) => void,
): () => void {
  helperOwnedListeners.add(listener);
  return () => {
    helperOwnedListeners.delete(listener);
  };
}

/** Whether the privileged `Orbyn Computer Use.app` helper owns native safety hooks. */
export function isComputerSafetyHelperOwned(): boolean {
  return helperOwnedSafety;
}

export function hasComputerSafetyBridge(): boolean {
  return typeof getSafetyBridge()?.invoke === "function";
}

function invokeSafety(
  command: string,
  args?: Record<string, unknown>,
  throwOnError = false,
): Promise<unknown> {
  const internals = getSafetyBridge();
  if (typeof internals?.invoke !== "function") return Promise.resolve();
  try {
    const result = internals.invoke.call(internals, command, args);
    const pending = result instanceof Promise ? result : Promise.resolve(result);
    return throwOnError ? pending : pending.catch(() => undefined);
  } catch (error) {
    if (throwOnError) return Promise.reject(error);
    return Promise.resolve();
  }
}

/** Arms the native desktop Computer Use safety monitor (pointer-pause & Esc×2 hooks). */
export function computerSafetyStart(
  options: ComputerSafetyStartOptions = {},
  { throwOnError = false }: { throwOnError?: boolean } = {},
): Promise<unknown> {
  const args: Record<string, unknown> = {
    pointerPause: options.pointerPause ?? true,
    doubleEscAbort: options.doubleEscAbort ?? true,
    ...(options.initialAnchor ? { initialAnchor: options.initialAnchor } : {}),
  };
  return invokeSafety("computer_safety_start", args, throwOnError);
}

/** Updates pointer-pause / double-Esc safety toggles in-flight on the native safety monitor. */
export function computerSafetyConfigure(
  options: ComputerSafetyConfigureOptions,
): Promise<unknown> {
  const args: Record<string, unknown> = {
    ...(options.pointerPause !== undefined ? { pointerPause: options.pointerPause } : {}),
    ...(options.doubleEscAbort !== undefined ? { doubleEscAbort: options.doubleEscAbort } : {}),
  };
  return invokeSafety("computer_safety_configure", args);
}

/** Disarms the native desktop Computer Use safety monitor cleanly when returning to idle. */
export function computerSafetyStop(): Promise<unknown> {
  return invokeSafety("computer_safety_stop");
}

/** Immediately fires the native panic-stop command, releasing any held input. */
export function computerSafetyPanicStop(): Promise<unknown> {
  return invokeSafety("computer_safety_panic_stop");
}

/** Clears any active native Computer Use click-through overlay marks. */
export function computerOverlayClear(): Promise<unknown> {
  return invokeSafety("computer_overlay_clear");
}

/**
 * Subscribes to a Tauri event via `window.__TAURI_INTERNALS__` without `@tauri-apps/*`.
 * Safely no-ops in Vitest/browsers lacking `__TAURI_INTERNALS__`.
 */
export function listenComputerEvent(
  eventName: string,
  handler: (payload: unknown) => void,
): () => void {
  const internals = getSafetyBridge();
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
    handler(unwrapEventPayload(message));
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
    void Promise.resolve()
      .then(() => invoke.call(internals, "plugin:event|unlisten", { event: eventName, eventId }))
      .catch(() => undefined);
  };

  void Promise.resolve()
    .then(() =>
      invoke.call(internals, "plugin:event|listen", {
        event: eventName,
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
    } else {
      unregister();
    }
  };
}

/** Attaches a window-level double-Esc panic-abort keydown listener within `DOUBLE_ESC_WINDOW_MS`. */
export function installDoubleEscListener(onAbort: () => void): () => void {
  if (typeof window === "undefined") return () => undefined;
  let lastEscapeAt = 0;
  let resetTimer: ReturnType<typeof setTimeout> | null = null;
  const clear = () => { if (resetTimer !== null) { clearTimeout(resetTimer); resetTimer = null; } };
  const onKeyDown = (e: KeyboardEvent) => {
    if (e.key !== "Escape" || e.repeat || e.defaultPrevented || e.metaKey || e.ctrlKey || e.altKey || e.shiftKey) return;
    const now = Date.now();
    clear();
    if (lastEscapeAt > 0 && now - lastEscapeAt <= DOUBLE_ESC_WINDOW_MS) {
      lastEscapeAt = 0; e.preventDefault(); onAbort(); return;
    }
    lastEscapeAt = now;
    resetTimer = setTimeout(() => { resetTimer = null; lastEscapeAt = 0; }, DOUBLE_ESC_WINDOW_MS);
  };
  window.addEventListener("keydown", onKeyDown);
  return () => { window.removeEventListener("keydown", onKeyDown); clear(); };
}
