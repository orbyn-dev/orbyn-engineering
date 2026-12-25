import { HINGE_MAX, HINGE_MIN, type ActionType, type Device, type DeviceDetail, type DeviceState, type Orientation, type Platform, type Posture } from "./contract";

/** Text the service chose (a device name, a message): cut so no line can grow the panel. React escapes it; it is never markup. */
export const plain = (text: unknown, max = 80): string => {
  const whole = typeof text === "string" ? text : "";
  return whole.length > max ? `${whole.slice(0, max)}…` : whole;
};

const STATES = new Map<string, string>([
  ["shutdown", "Shut down"],
  ["booted", "Running"],
  ["booting", "Starting"],
  // Android emulator states sent by the service (frozen in state.rs; crashed in emulator.rs).
  ["frozen", "Not responding"],
  ["crashed", "Stopped"],
]);
/** The frozen overlay (only an Android emulator freezes): with the seconds the service counted when it sent them, without when it did not. */
export function frozenSentence(secs: number | undefined): string {
  if (typeof secs !== "number" || !Number.isFinite(secs) || secs < 0) return "The emulator has not answered.";
  const whole = Math.round(secs);
  return `The emulator has not answered for ${whole} ${whole === 1 ? "second" : "seconds"}.`;
}

/** The crashed overlay's number line, "Exit code 9 · 0:04 ago", from only the parts the service sent; null when it sent neither. */
export function crashedNumbers(device: { exit_code?: number; ended_secs_ago?: number }): string | null {
  const parts: string[] = [];
  if (typeof device.exit_code === "number" && Number.isFinite(device.exit_code)) parts.push(`Exit code ${Math.round(device.exit_code)}`);
  if (typeof device.ended_secs_ago === "number" && Number.isFinite(device.ended_secs_ago) && device.ended_secs_ago >= 0) {
    const secs = Math.round(device.ended_secs_ago);
    parts.push(`${Math.floor(secs / 60)}:${String(secs % 60).padStart(2, "0")} ago`);
  }
  return parts.length > 0 ? parts.join(" · ") : null;
}

export const stateLabel = (state: DeviceState | string): string => STATES.get(state) ?? "Unknown";

const ORIENTATIONS: readonly Orientation[] = ["portrait", "landscape_left", "portrait_upside_down", "landscape_right"];
const ORIENTATION_LABELS = new Map<string, string>([
  ["portrait", "Portrait"],
  ["landscape_left", "Landscape left"],
  ["portrait_upside_down", "Portrait upside down"],
  ["landscape_right", "Landscape right"],
]);
/** The orientation the service reported, in words, or `null` for a word this app does not know: nothing is invented. */
export const orientationLabel = (orientation: Orientation | string | null | undefined): string | null => ORIENTATION_LABELS.get(orientation ?? "") ?? null;
/** The next orientation in the contract's order. With none reported, start from portrait and send its first next one. */
export function nextOrientation(orientation: Orientation | string | null | undefined): Orientation {
  const at = ORIENTATIONS.indexOf(orientation as Orientation);
  return ORIENTATIONS[(at < 0 ? 1 : at + 1) % ORIENTATIONS.length]!;
}

const PLATFORMS = new Map<string, string>([["android", "Android"], ["ios", "iOS"]]);
export const platformLabel = (platform: Platform | string): string => PLATFORMS.get(platform) ?? "Unknown";

const POSTURES = new Map<string, string>([["closed", "Closed"], ["half_opened", "Half open"], ["opened", "Open"], ["flipped", "Flipped"], ["tent", "Tent"]]);
/** The posture the service returned, in words. A word this app does not know is shown as it came, cut. Never assumed from an angle. */
export function postureLabel(posture: Posture | string | null | undefined): string {
  if (posture === null || posture === undefined) return "Not reported";
  return POSTURES.get(posture) ?? plain(posture, 24);
}

export function hingeLabel(angle: number | null | undefined): string {
  return typeof angle === "number" && Number.isFinite(angle) ? `${Math.round(angle)}°` : "not reported";
}

/** The widest PNG the contract allows is 16 MiB; as base64 that is ceil(16 MiB / 3) * 4 characters. */
export const MAX_IMAGE_CHARS = Math.ceil((16 * 1024 * 1024) / 3) * 4;
const PNG_PREFIX = "iVBORw0KGgo";

/** A screenshot as an image source, or `null` for anything that is not a PNG within the cap. The type is fixed here, never taken from the answer. */
export function screenshotSrc(image: unknown): string | null {
  if (typeof image !== "string" || image.length === 0 || image.length > MAX_IMAGE_CHARS) return null;
  return image.startsWith(PNG_PREFIX) && /^[A-Za-z0-9+/]+={0,2}$/.test(image) ? `data:image/png;base64,${image}` : null;
}

/** What one device's toolbar can do. Android and iOS differ (Eng 4's ruling); the service's own `actions` is the rest of the answer. */
export interface Controls {
  /** Back, Home and Recents: Android only. */
  buttons: boolean;
  rotate: boolean;
  screenshot: boolean;
  powerOff: boolean;
  fold: boolean;
  hinge: boolean;
  /** Controls the platform will get but cannot do yet, drawn disabled with a Planned pill. */
  planned: string[];
}

const has = (actions: readonly ActionType[], type: ActionType) => actions.includes(type);

/**
 * iOS: screenshot and power off only, never fold or hinge, and Rotate and Home are Planned. Android: what the service lists, with the
 * fold controls only on a device that is foldable and booted. Nothing is offered that the service did not list.
 */
export function controlsFor(device: Pick<Device, "platform" | "foldable" | "state">, actions: readonly ActionType[]): Controls {
  const booted = device.state === "booted";
  const android = device.platform === "android";
  const foldable = android && device.foldable && booted;
  return {
    buttons: android && booted && has(actions, "button"),
    rotate: android && booted && has(actions, "rotate"),
    screenshot: booted && has(actions, "screenshot"),
    powerOff: booted && has(actions, "power_off"),
    fold: foldable && has(actions, "fold") && has(actions, "unfold"),
    hinge: foldable && (has(actions, "hinge") || has(actions, "hinge_preset")),
    planned: device.platform === "ios" ? ["Rotate", "Home"] : [],
  };
}

export const clampAngle = (value: number): number => Math.min(HINGE_MAX, Math.max(HINGE_MIN, Math.round(value)));

/** The detail the panel shows: the one the service read back after a write replaces the list's copy. */
export const merged = (detail: DeviceDetail | null, device: Device): DeviceDetail | null => (detail && detail.id === device.id ? { ...detail, ...device } : detail);

/** A tab name is the person's own label: one line, cut, and never a device id or any markup. */
export const tabName = (name: unknown, fallback: string): string => {
  const label = typeof name === "string" ? name.trim() : "";
  const chosen = label === "" ? fallback : label;
  return plain(chosen, 60);
};

/** A vendor URL the tool steps may link to. Only http(s) is ever used as an href. */
export function safeHref(url: unknown): string | null {
  const text = typeof url === "string" ? url.trim() : "";
  return /^https?:\/\/[^\s<>"']+$/i.test(text) ? text : null;
}

/** One fraction of the screen: clamped to 0..1, a non-number is the middle. */
export const fraction = (value: number): number => Math.min(1, Math.max(0, Number.isFinite(value) ? value : 0.5));

/** A count of bytes for an install line, when the client sent one. */
export function installPercent(done: number, total: number): number {
  if (!Number.isFinite(done) || !Number.isFinite(total) || total <= 0) return 0;
  return Math.min(100, Math.max(0, Math.round((done / total) * 100)));
}
