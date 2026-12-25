import { invokeBridge, listenBridgeEvent } from "../../../api/bridge";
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

export interface OverlayBridgeHandlers {
  onCommand: (command: DesktopOverlayCommand) => void;
  onMode?: (mode: OverlayMode | null) => void;
}

export { listenBridgeEvent as listenOverlayEvent };

export function subscribeDesktopOverlay(handlers: OverlayBridgeHandlers): () => void {
  const unlistenCommand = listenBridgeEvent(OVERLAY_COMMAND_EVENT, (payload) => {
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

  const unlistenMode = listenBridgeEvent(OVERLAY_MODE_EVENT, (payload) => {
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
  return parseOverlayStateSnapshot(await invokeBridge(OVERLAY_STATE_COMMAND));
}
