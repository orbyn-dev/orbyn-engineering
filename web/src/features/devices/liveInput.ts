/**
 * Production touch, swipe, scroll and typing for the live screen (H23): the service's `tap`, `swipe` and `type_text`
 * actions (`POST /api/devices/{id}/actions`), which the detail lists only for a booted Android device.
 *
 * Each call answers `null` when the detail does not list the action (iOS: simctl has no touch or text input), so the
 * view keeps its Planned sentence. A write waits for the frame request in flight and retries a `device_busy` answer
 * a few times, because the service allows one writer per device. Nothing is sent for text the service would refuse.
 */
import { ApiFailure } from "../../api/client";
import type { ActionType, DeviceAction } from "./contract";
import { liveDevicesApi, whenLiveIdle } from "./liveStream";

/** A point as fractions of the device screen (0 to 1), never a device pixel or a device-chosen selector. */
export interface DevicePoint {
  x: number;
  y: number;
}

/** Touch, swipe and scroll as normalized screen coordinates. */
export type DevicePointerInput =
  | { type: "tap"; x: number; y: number }
  | { type: "swipe"; from: DevicePoint; to: DevicePoint; durationMs: number }
  | { type: "scroll"; x: number; y: number; deltaY: number };

/** The characters the service accepts: letters, digits, space, `. , _ - @ : / + =` and Return. */
const TYPING = /^[A-Za-z0-9 .,_\-@:/+=\n]*$/;
const MAX_TEXT = 200;
const MIN_SWIPE_MS = 50;
const MAX_SWIPE_MS = 2000;
const BUSY_RETRIES = 4;
const BUSY_WAIT_MS = 250;
/** How far one wheel notch (deltaY of 1) moves the finger, as a fraction of the screen. */
const SCROLL_REACH = 0.3;
const SCROLL_MS = 300;

const unit = (value: number): number => (Number.isFinite(value) ? Math.min(1, Math.max(0, value)) : 0.5);
const pause = (ms: number) => new Promise<void>((resolve) => setTimeout(resolve, ms));

/** True when every character of `text` can be typed on a device. */
export const canTypeText = (text: string): boolean => TYPING.test(text);

const toActions = (input: DevicePointerInput): DeviceAction[] => {
  if (input.type === "tap") return [{ type: "tap", x: unit(input.x), y: unit(input.y) }];
  const swipe = (from: DevicePoint, to: DevicePoint, durationMs: number): DeviceAction => ({
    type: "swipe",
    x1: unit(from.x),
    y1: unit(from.y),
    x2: unit(to.x),
    y2: unit(to.y),
    duration_ms: Math.min(MAX_SWIPE_MS, Math.max(MIN_SWIPE_MS, Math.round(Number.isFinite(durationMs) ? durationMs : SCROLL_MS))),
  });
  if (input.type === "swipe") return [swipe(input.from, input.to, input.durationMs)];
  // Scrolling down moves the finger up.
  const y = unit(input.y);
  return [swipe({ x: input.x, y }, { x: input.x, y: unit(y - input.deltaY * SCROLL_REACH) }, SCROLL_MS)];
};

async function send(id: string, actions: DeviceAction[], needs: ActionType): Promise<boolean | null> {
  const api = liveDevicesApi();
  if (!api) return null;
  const detail = await api.detail(id);
  if (!Array.isArray(detail.actions) || !detail.actions.includes(needs)) return null;
  for (const action of actions) {
    for (let attempt = 0; ; attempt += 1) {
      await whenLiveIdle(id);
      try {
        await api.act(id, action);
        break;
      } catch (error) {
        const busy = error instanceof ApiFailure && error.code === "device_busy";
        if (!busy || attempt >= BUSY_RETRIES) throw error;
        await pause(BUSY_WAIT_MS);
      }
    }
  }
  return true;
}

export const pointerDevice = (id: string, input: DevicePointerInput): Promise<boolean | null> =>
  send(id, toActions(input), input.type === "tap" ? "tap" : "swipe");

/** Splits at the service's 200-character limit, in order. */
const chunks = (text: string): string[] => {
  const parts: string[] = [];
  for (let at = 0; at < text.length; at += MAX_TEXT) parts.push(text.slice(at, at + MAX_TEXT));
  return parts;
};

export async function typeDevice(id: string, text: string): Promise<boolean | null> {
  if (!canTypeText(text)) {
    throw new ApiFailure("invalid_action", "Only letters, digits, space and . , _ - @ : / + = can be typed on a device.", 400);
  }
  return send(id, chunks(text).map((part): DeviceAction => ({ type: "type_text", text: part })), "type_text");
}
