import { bridge } from "../../api/bridge";
import type { LivePillApprovalDecision, LivePillMode, LivePillSnapshot } from "./livePillModel";

export const LIVE_PILL_STATE_EVENT = "live-pill://state";
export const LIVE_PILL_SYNC_EVENT = "live-pill://sync";
export const LIVE_PILL_ACTION_EVENT = "live-pill://action";
export const VOICE_TRANSCRIPT_EVENT = "orbyn://voice-transcript";
export const COMPUTER_PAUSED_EVENT = "computer:paused_by_human";
export const COMPUTER_INTERRUPTED_EVENT = "computer:interrupted";
export const COMPUTER_ABORTED_EVENT = "computer:aborted";

type TauriEventBridge = {
  invoke?: (command: string, args?: Record<string, unknown>) => unknown;
  transformCallback?: (callback: (event: unknown) => void, once?: boolean) => number;
  unregisterCallback?: (id: number) => void;
};

export interface NativeLivePillState {
  visible: boolean;
  mode: LivePillMode;
  x: number;
  y: number;
  width: number;
  height: number;
  non_activating: boolean;
  screen_capture_excluded: boolean;
  anti_self_click_installed: boolean;
}

export type LivePillActionPayload =
  | { kind: "control_computer" }
  | { kind: "dock_in_app" }
  | { kind: "dismiss" }
  | { kind: "voice_end" }
  | { kind: "voice_toggle_mute"; muted: boolean }
  | { kind: "speaker_toggle_mute"; muted: boolean }
  | { kind: "computer_resume" }
  | { kind: "computer_pause" }
  | { kind: "computer_panic_stop" }
  | { kind: "approval_decide"; approvalId: string; decision: LivePillApprovalDecision };

function getBridge(): TauriEventBridge | undefined {
  if (typeof window === "undefined") return undefined;
  return bridge() as TauriEventBridge | undefined;
}

function isRecord(value: unknown): value is Record<string, unknown> {
  return typeof value === "object" && value !== null && !Array.isArray(value);
}

function unwrapEventPayload(message: unknown): unknown {
  if (isRecord(message) && "payload" in message) {
    return message.payload;
  }
  return message;
}

async function invokeBridge<T>(command: string, args?: Record<string, unknown>): Promise<T | null> {
  const internals = getBridge();
  if (typeof internals?.invoke !== "function") return null;
  try {
    const result = await Promise.resolve(internals.invoke.call(internals, command, args));
    return (result as T) ?? null;
  } catch {
    return null;
  }
}

/** Subscribes to a Tauri event via `window.__TAURI_INTERNALS__` (zero `@tauri-apps/*` imports). */
export function listenLivePillEvent(
  eventName: string,
  handler: (payload: unknown) => void,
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
    handler(unwrapEventPayload(message));
  });

  const unregister = () => {
    if (unregistered) return;
    unregistered = true;
    internals?.unregisterCallback?.(callbackId);
  };

  const detach = (eventId: number) => {
    void Promise.resolve(
      invoke.call(internals, "plugin:event|unlisten", { event: eventName, eventId }),
    )
      .catch(() => undefined)
      .finally(unregister);
  };

  void Promise.resolve(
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

export function invokeLivePillShow(options?: {
  mode?: LivePillMode;
  width?: number;
  height?: number;
}): Promise<NativeLivePillState | null> {
  return invokeBridge<NativeLivePillState>("live_pill_show", options ? { options } : undefined);
}

export function invokeLivePillHide(): Promise<NativeLivePillState | null> {
  return invokeBridge<NativeLivePillState>("live_pill_hide");
}

export function invokeLivePillToggle(options?: {
  mode?: LivePillMode;
  width?: number;
  height?: number;
}): Promise<NativeLivePillState | null> {
  return invokeBridge<NativeLivePillState>("live_pill_toggle", options ? { options } : undefined);
}

export function invokeLivePillSetBounds(bounds: {
  x?: number;
  y?: number;
  width: number;
  height: number;
}): Promise<NativeLivePillState | null> {
  return invokeBridge<NativeLivePillState>("live_pill_set_bounds", { bounds });
}

export function invokeLivePillState(): Promise<NativeLivePillState | null> {
  return invokeBridge<NativeLivePillState>("live_pill_state");
}

export function startLivePillDrag(): void {
  void invokeBridge("plugin:window|start_dragging");
}

export function emitLivePillAction(action: LivePillActionPayload): Promise<void> {
  return invokeBridge("plugin:event|emit", {
    event: LIVE_PILL_ACTION_EVENT,
    payload: action,
  }).then(() => undefined);
}

export function emitLivePillSync(snapshot: Partial<LivePillSnapshot>): Promise<void> {
  return invokeBridge("plugin:event|emit", {
    event: LIVE_PILL_SYNC_EVENT,
    payload: snapshot,
  }).then(() => undefined);
}

export function invokePillVoiceStart(): Promise<unknown> {
  return invokeBridge("voice_start", { options: {} });
}

export function invokePillVoiceStop(): Promise<unknown> {
  return invokeBridge("voice_stop");
}

export function invokePillVoiceCancel(): Promise<unknown> {
  return invokeBridge("voice_cancel");
}

export function invokePillComputerPanicStop(): Promise<unknown> {
  return invokeBridge("computer_safety_panic_stop");
}

export function invokePillComputerSafetyStop(): Promise<unknown> {
  return invokeBridge("computer_safety_stop");
}

export interface LivePillEventHandlers {
  onNativeState?: (state: NativeLivePillState) => void;
  onSync?: (patch: Partial<LivePillSnapshot>) => void;
  onTranscript?: (event: { text: string; isFinal: boolean; vadActive: boolean; audioLevel: number }) => void;
  onPausedByHuman?: (message: string | null) => void;
  onAborted?: () => void;
  onInterrupted?: () => void;
}

export function subscribeLivePillEvents(handlers: LivePillEventHandlers): () => void {
  const unsubs: Array<() => void> = [];

  if (handlers.onNativeState) {
    const cb = handlers.onNativeState;
    unsubs.push(
      listenLivePillEvent(LIVE_PILL_STATE_EVENT, (payload) => {
        if (isRecord(payload) && typeof payload.visible === "boolean") {
          cb(payload as unknown as NativeLivePillState);
        }
      }),
    );
  }

  if (handlers.onSync) {
    const cb = handlers.onSync;
    unsubs.push(
      listenLivePillEvent(LIVE_PILL_SYNC_EVENT, (payload) => {
        if (isRecord(payload)) {
          cb(payload as Partial<LivePillSnapshot>);
        }
      }),
    );
  }

  if (handlers.onTranscript) {
    const cb = handlers.onTranscript;
    unsubs.push(
      listenLivePillEvent(VOICE_TRANSCRIPT_EVENT, (payload) => {
        if (!isRecord(payload)) return;
        cb({
          text: typeof payload.text === "string" ? payload.text : "",
          isFinal: payload.is_final === true,
          vadActive: payload.vad_active === true,
          audioLevel: typeof payload.audio_level === "number" ? payload.audio_level : 0,
        });
      }),
    );
  }

  if (handlers.onPausedByHuman) {
    const cb = handlers.onPausedByHuman;
    unsubs.push(
      listenLivePillEvent(COMPUTER_PAUSED_EVENT, (payload) => {
        const message =
          isRecord(payload) && typeof payload.message === "string" ? payload.message : null;
        cb(message);
      }),
    );
  }

  if (handlers.onAborted) {
    const cb = handlers.onAborted;
    unsubs.push(listenLivePillEvent(COMPUTER_ABORTED_EVENT, () => cb()));
  }

  if (handlers.onInterrupted) {
    const cb = handlers.onInterrupted;
    unsubs.push(listenLivePillEvent(COMPUTER_INTERRUPTED_EVENT, () => cb()));
  }

  return () => {
    for (const unsub of unsubs) unsub();
  };
}
