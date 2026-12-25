type TauriCallback = (event: unknown) => void;

export interface MockTauriEnv {
  emit: (eventName: string, payload: unknown) => void;
  listenCalls: Array<{ event: string; target: unknown }>;
  unlistenCalls: Array<{ event: string; eventId: number }>;
  invokeCalls: Array<{ command: string; args?: Record<string, unknown> }>;
  cleanup: () => void;
}

export interface MockTauriOptions {
  initialEventId?: number;
  onInvoke?: (command: string, args?: Record<string, unknown>) => unknown;
}

/** Installs an in-memory `window.__TAURI_INTERNALS__` event-bus and invoke mock for Computer Use tests. */
export function installMockTauri(options?: MockTauriOptions): MockTauriEnv {
  let nextCallbackId = 1;
  let nextEventId = options?.initialEventId ?? 200;
  const callbacks = new Map<number, TauriCallback>();
  const listeners = new Map<string, Map<number, number>>();
  const listenCalls: Array<{ event: string; target: unknown }> = [];
  const unlistenCalls: Array<{ event: string; eventId: number }> = [];
  const invokeCalls: Array<{ command: string; args?: Record<string, unknown> }> = [];

  const internals = {
    transformCallback: (cb: TauriCallback) => {
      const id = nextCallbackId++;
      callbacks.set(id, cb);
      return id;
    },
    unregisterCallback: (id: number) => {
      callbacks.delete(id);
    },
    invoke: async (command: string, args?: Record<string, unknown>) => {
      if (command === "plugin:event|listen" && args) {
        const eventName = String(args.event);
        const handlerId = Number(args.handler);
        const eventId = nextEventId++;
        listenCalls.push({ event: eventName, target: args.target });
        if (!listeners.has(eventName)) listeners.set(eventName, new Map());
        listeners.get(eventName)?.set(eventId, handlerId);
        return eventId;
      }
      if (command === "plugin:event|unlisten" && args) {
        const eventName = String(args.event);
        const eventId = Number(args.eventId);
        unlistenCalls.push({ event: eventName, eventId });
        listeners.get(eventName)?.delete(eventId);
        return undefined;
      }
      invokeCalls.push({ command, args });
      return options?.onInvoke ? options.onInvoke(command, args) : { ok: true };
    },
  };

  (window as unknown as { __TAURI_INTERNALS__?: unknown }).__TAURI_INTERNALS__ = internals;

  return {
    emit: (eventName, payload) => {
      const entries = listeners.get(eventName);
      if (!entries) return;
      for (const handlerId of entries.values()) {
        callbacks.get(handlerId)?.({ event: eventName, payload });
      }
    },
    listenCalls,
    unlistenCalls,
    invokeCalls,
    cleanup: () => {
      delete (window as unknown as { __TAURI_INTERNALS__?: unknown }).__TAURI_INTERNALS__;
    },
  };
}
