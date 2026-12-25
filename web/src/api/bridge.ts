/** What the desktop shell hands a page: the Tauri bridge the window has. */
export type Bridge = {
  invoke?: (command: string, args?: Record<string, unknown>) => unknown;
  transformCallback?: (callback: (event: unknown) => void, once?: boolean) => number;
  unregisterCallback?: (id: number) => void;
};

export interface BridgeEventTransport {
  invoke(command: string, args?: Record<string, unknown>): Promise<unknown>;
  listen(event: string, handler: (payload: unknown) => void): Promise<() => void>;
}

export const bridge = (): Bridge | undefined =>
  typeof window === "undefined"
    ? undefined
    : (window as unknown as { __TAURI_INTERNALS__?: Bridge }).__TAURI_INTERNALS__;

/** Extracts the Tauri event `.payload` envelope when present, returning raw messages unchanged. */
export function unwrapEventPayload(message: unknown): unknown {
  return typeof message === "object" && message !== null && "payload" in message
    ? (message as { payload: unknown }).payload
    : message;
}

/** Invokes a Tauri bridge command when running inside the desktop shell, returning `null` if unavailable or on error. */
export async function invokeBridge(command: string, args?: Record<string, unknown>): Promise<unknown> {
  const internals = bridge();
  if (typeof internals?.invoke !== "function") return null;
  try {
    return await Promise.resolve(internals.invoke.call(internals, command, args));
  } catch {
    return null;
  }
}

/**
 * Subscribes to a Tauri event via `window.__TAURI_INTERNALS__` without importing `@tauri-apps/*`.
 * Passes the Tauri v2 `{ target: { kind: "Any" } }` listener target and guarantees both
 * `plugin:event|unlisten` and `unregisterCallback` run even when unmounted mid-registration.
 * Safely no-ops in plain browser / Vitest environments where `__TAURI_INTERNALS__` is absent.
 */
export function listenBridgeEvent(
  eventName: string,
  handler: (payload: unknown) => void,
): () => void {
  const internals = bridge();
  const invoke = internals?.invoke;
  const transform = internals?.transformCallback;
  if (typeof invoke !== "function" || typeof transform !== "function") {
    return () => undefined;
  }

  let disposed = false;
  let unregistered = false;
  let listenStarted = false;
  let resolvedEventId: number | null = null;

  const callbackId = transform.call(internals, (message) => {
    if (!disposed) handler(unwrapEventPayload(message));
  });

  const unregister = () => {
    if (unregistered) return;
    unregistered = true;
    try {
      internals?.unregisterCallback?.call(internals, callbackId);
    } catch {
      // Ignore bridge cleanup errors after disposal.
    }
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
      return invoke.call(internals, "plugin:event|listen", {
        event: eventName,
        target: { kind: "Any" },
        handler: callbackId,
      });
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

/** Creates an async invoke/listen transport over `window.__TAURI_INTERNALS__`, or `null` when absent. */
export function createBridgeEventTransport(): BridgeEventTransport | null {
  const internals = bridge();
  const invoke = internals?.invoke;
  if (!internals || typeof invoke !== "function") return null;
  const unregister = (id: number) => {
    try {
      internals.unregisterCallback?.call(internals, id);
    } catch {
      // Ignore bridge cleanup errors after disposal.
    }
  };
  return {
    invoke: async (command, args) => invoke.call(internals, command, args),
    listen: async (event, handler) => {
      const transform = internals.transformCallback;
      if (typeof transform !== "function") return () => undefined;
      let disposed = false;
      const callbackId = transform.call(internals, (message) => {
        if (!disposed) handler(unwrapEventPayload(message));
      });
      let rawEventId: unknown;
      try {
        rawEventId = await invoke.call(internals, "plugin:event|listen", {
          event,
          target: { kind: "Any" },
          handler: callbackId,
        });
      } catch (err) {
        unregister(callbackId);
        throw err;
      }
      const eventId = typeof rawEventId === "number" ? rawEventId : callbackId;
      return () => {
        if (disposed) return;
        disposed = true;
        let call: unknown;
        try {
          call = invoke.call(internals, "plugin:event|unlisten", { event, eventId });
        } catch {
          call = undefined;
        }
        void Promise.resolve(call).catch(() => undefined).finally(() => unregister(callbackId));
      };
    },
  };
}
