import { bridge, invokeBridge as invokeDesktopBridge, listenBridgeEvent } from "../../api/bridge";
import { isRecord } from "../../lib/storage";
import type { LivePillApprovalDecision, LivePillMode, LivePillSnapshot } from "./livePillModel";

export const LIVE_PILL_STATE_EVENT = "live-pill://state";
export const LIVE_PILL_SYNC_EVENT = "live-pill://sync";
export const LIVE_PILL_ACTION_EVENT = "live-pill://action";
export const VOICE_TRANSCRIPT_EVENT = "orbyn://voice-transcript";
export const COMPUTER_PAUSED_EVENT = "computer:paused_by_human";
export const COMPUTER_INTERRUPTED_EVENT = "computer:interrupted";
export const COMPUTER_ABORTED_EVENT = "computer:aborted";

export interface NativeLivePillState {
  visible: boolean;
  mode: LivePillMode;
  x: number;
  y: number;
  width: number;
  height: number;
  non_activating: boolean;
  keyboard_focused?: boolean;
  screen_capture_excluded: boolean;
  anti_self_click_installed: boolean;
}

export type LivePillActionPayload =
  | { kind: "control_computer" }
  | { kind: "dock_in_app" }
  | { kind: "dismiss" }
  | { kind: "release_focus" }
  | { kind: "voice_start" }
  | { kind: "voice_end" }
  | { kind: "voice_toggle_mute"; muted: boolean }
  | { kind: "speaker_toggle_mute"; muted: boolean }
  | { kind: "computer_resume" }
  | { kind: "computer_pause" }
  | { kind: "computer_panic_stop" }
  | {
      kind: "approval_decide";
      approvalId: string;
      decision: LivePillApprovalDecision;
      appId?: string | null;
      bundleOrAumid?: string | null;
      displayName?: string | null;
    };

async function invokeTypedBridge<T>(command: string, args?: Record<string, unknown>): Promise<T | null> {
  const result = await invokeDesktopBridge(command, args);
  return (result as T) ?? null;
}

/** Invokes a critical Tauri IPC command, returning `null` when no bridge exists but rethrowing real IPC failures. */
async function invokeBridgeStrict<T>(command: string, args?: Record<string, unknown>): Promise<T | null> {
  const internals = bridge();
  if (typeof internals?.invoke !== "function") return null;
  try {
    const result = await Promise.resolve(internals.invoke.call(internals, command, args));
    return (result as T) ?? null;
  } catch (error) {
    console.error(`[live-pill] IPC command "${command}" failed:`, error);
    throw error;
  }
}

/** Subscribes to a Tauri event via `window.__TAURI_INTERNALS__` (zero `@tauri-apps/*` imports). */
export { listenBridgeEvent as listenLivePillEvent };

export function invokeLivePillShow(options?: {
  mode?: LivePillMode;
  width?: number;
  height?: number;
  focus?: boolean;
}): Promise<NativeLivePillState | null> {
  return invokeTypedBridge<NativeLivePillState>("live_pill_show", options ? { options } : undefined);
}

export function invokeLivePillHide(): Promise<NativeLivePillState | null> {
  return invokeTypedBridge<NativeLivePillState>("live_pill_hide");
}

export function invokeLivePillToggle(options?: {
  mode?: LivePillMode;
  width?: number;
  height?: number;
  focus?: boolean;
}): Promise<NativeLivePillState | null> {
  return invokeTypedBridge<NativeLivePillState>("live_pill_toggle", options ? { options } : undefined);
}

export function invokeLivePillSetBounds(bounds: {
  x?: number;
  y?: number;
  width: number;
  height: number;
}): Promise<NativeLivePillState | null> {
  return invokeTypedBridge<NativeLivePillState>("live_pill_set_bounds", { bounds });
}

export function invokeLivePillState(): Promise<NativeLivePillState | null> {
  return invokeTypedBridge<NativeLivePillState>("live_pill_state");
}

export function startLivePillDrag(): void {
  void invokeDesktopBridge("plugin:window|start_dragging");
}

/** Routes a typed action strictly from `"live-pill"` to `"main"` via Rust `live_pill_action`. */
export function emitLivePillAction(action: LivePillActionPayload): Promise<void> {
  return invokeBridgeStrict("live_pill_action", { action }).then(() => undefined);
}

/** Releases explicit keyboard focus from `"live-pill"` back to non-activating mode. */
export function releaseLivePillFocus(): Promise<void> {
  return emitLivePillAction({ kind: "release_focus" });
}

/** Pushes a typed state patch strictly from `"main"` to `"live-pill"` via Rust `live_pill_sync`. */
export function emitLivePillSync(payload: Partial<LivePillSnapshot>): Promise<void> {
  return invokeDesktopBridge("live_pill_sync", { payload }).then(() => undefined);
}

export function invokePillComputerPanicStop(): Promise<unknown> {
  return invokeBridgeStrict("computer_safety_panic_stop");
}

export function invokePillComputerSafetyStop(): Promise<unknown> {
  return invokeBridgeStrict("computer_safety_stop");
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
      listenBridgeEvent(LIVE_PILL_STATE_EVENT, (payload) => {
        if (isRecord(payload) && typeof payload.visible === "boolean") {
          cb(payload as unknown as NativeLivePillState);
        }
      }),
    );
  }

  if (handlers.onSync) {
    const cb = handlers.onSync;
    unsubs.push(
      listenBridgeEvent(LIVE_PILL_SYNC_EVENT, (payload) => {
        if (isRecord(payload)) {
          cb(payload as Partial<LivePillSnapshot>);
        }
      }),
    );
  }

  if (handlers.onTranscript) {
    const cb = handlers.onTranscript;
    unsubs.push(
      listenBridgeEvent(VOICE_TRANSCRIPT_EVENT, (payload) => {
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
      listenBridgeEvent(COMPUTER_PAUSED_EVENT, (payload) => {
        const message =
          isRecord(payload) && typeof payload.message === "string" ? payload.message : null;
        cb(message);
      }),
    );
  }

  if (handlers.onAborted) {
    const cb = handlers.onAborted;
    unsubs.push(listenBridgeEvent(COMPUTER_ABORTED_EVENT, () => cb()));
  }

  if (handlers.onInterrupted) {
    const cb = handlers.onInterrupted;
    unsubs.push(listenBridgeEvent(COMPUTER_INTERRUPTED_EVENT, () => cb()));
  }

  return () => {
    for (const unsub of unsubs) unsub();
  };
}
