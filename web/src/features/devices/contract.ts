/**
 * The device contract of docs/devices.md, answered by the service (#1250; not yet run against a real adb or simctl by the web).
 * Hand-written so the frames' extra states (`frozen`, `crashed`) can sit beside the service's two; `generatedContract.test.ts`
 * holds every other field to the generated types in web/src/generated/Device*.ts.
 */

import type { DeviceToolInstallResult } from "../../generated/DeviceToolInstallResult";
import type { DeviceToolList } from "../../generated/DeviceToolList";
export type { DeviceToolInstallResult } from "../../generated/DeviceToolInstallResult";
export type { DeviceToolList } from "../../generated/DeviceToolList";
export type { DeviceToolRow } from "../../generated/DeviceToolRow";
/** H26: the three tools routes' generated bodies (`toolsApi.ts`). */
export type { DeviceToolChange } from "../../generated/DeviceToolChange";
export type { DeviceToolsState } from "../../generated/DeviceToolsState";
export type { PushOutcome } from "../../generated/PushOutcome";
export type { PushRequest } from "../../generated/PushRequest";
export type { ToolControl } from "../../generated/ToolControl";

export type Platform = "android" | "ios";
/**
 * The service answers `booted`, `shutdown`, `booting` and `frozen` (with `unresponsive_secs`); `crashed` is in its
 * contract (with `exit_code` and `ended_secs_ago`) but not sent yet. `booting` has no label here until its frame is
 * built, so it reads as Unknown; a word the service adds later is shown as Unknown.
 */
export type DeviceState = "shutdown" | "booted" | "booting" | "frozen" | "crashed";
/** The device's current orientation in the contract's order. Only when the device is booted and the tool reports it. */
export type Orientation = "portrait" | "landscape_left" | "portrait_upside_down" | "landscape_right";
/** `flipped` and `tent` are read only. The web renders whatever posture the service returns and never assumes one. */
export type Posture = "closed" | "half_opened" | "opened" | "flipped" | "tent";

export interface Fold {
  /** `null` when the tool reports none. */
  posture: Posture | null;
  /** Degrees, or `null` when the tool does not report it. */
  hinge_angle: number | null;
}

export interface Device {
  /** `android:<avd>` or `ios:<udid>`. Only ever taken from the list the service gave. */
  id: string;
  name: string;
  platform: Platform;
  state: DeviceState;
  version: string;
  foldable: boolean;
  /** The orientation the service read, when the device is booted and the tool reports it; absent when unreadable. */
  orientation?: Orientation;
  /** Only when `foldable` and the device is booted. */
  fold?: Fold;
  /** `frozen` only: whole seconds the device has not answered. */
  unresponsive_secs?: number;
  /** `crashed` only, when the tool reported it: the process's exit code. */
  exit_code?: number;
  /** `crashed` only, when known: whole seconds since it ended. */
  ended_secs_ago?: number;
}

export interface PlatformStatus {
  platform: Platform;
  available: boolean;
  code?: string;
  message?: string;
}

export interface DeviceList {
  devices: Device[];
  platforms: PlatformStatus[];
}

export type ActionType = "screenshot" | "frame" | "tap" | "swipe" | "type_text" | "rotate" | "button" | "power_off" | "fold" | "unfold" | "hinge" | "hinge_preset";
export type ButtonName = "home" | "back" | "recents";
export type HingePreset = "closed" | "half_open" | "open";

/** The typed body of `POST /api/devices/{id}/actions`. The body never carries a device id. */
export type DeviceAction =
  | { type: "screenshot" }
  | { type: "frame" }
  | { type: "tap"; x: number; y: number }
  | { type: "swipe"; x1: number; y1: number; x2: number; y2: number; duration_ms: number }
  | { type: "type_text"; text: string }
  | { type: "rotate"; value: Orientation }
  | { type: "button"; value: ButtonName }
  | { type: "power_off" }
  | { type: "fold" }
  | { type: "unfold" }
  | { type: "hinge"; angle: number }
  | { type: "hinge_preset"; preset: HingePreset };

/** `GET /api/devices/{id}`: the device and the action types it supports right now. */
export interface DeviceDetail extends Device {
  actions: ActionType[];
}

/** `{ok: true, device}` with the state read back; a screenshot also answers `image`, a PNG as base64. */
export interface ActionResult {
  ok: true;
  device: Device;
  image?: string;
}

/** The hinge's bounds (provisional until adb confirms). Closed and Open sit outside it: only a preset, Fold or Unfold reaches them. */
export const HINGE_MIN = 1;
export const HINGE_MAX = 179;

export interface DevicesApi {
  /** The device list, or `null` when the service has no devices route (`404`): the feature is hidden, with no error. */
  list(signal?: AbortSignal): Promise<DeviceList | null>;
  detail(id: string, signal?: AbortSignal): Promise<DeviceDetail>;
  /** A write. Person-class (`PERSON_ROUTES`): a key-less client is answered 403 `person_required`, a shell-less service 403 `desktop_required`. */
  act(id: string, action: DeviceAction): Promise<ActionResult>;
  /** `GET /api/devices/tools`: the platform tools and the optional agent-device row. A local read. */
  tools(signal?: AbortSignal): Promise<DeviceToolList>;
  /** `POST /api/devices/tools/agent-device/install`, the one install Orbyn runs. Person-class, empty body, one answer, no progress. */
  installAgentDevice(): Promise<DeviceToolInstallResult>;
  /** `POST /api/devices/{id}/start`: starts a device that is stopped or crashed; answers the device row after the call. Person-class, empty body. */
  start(id: string): Promise<Device>;
  /** `POST /api/devices/{id}/restart`: stops a running device and starts it again; answers the device row. Person-class, empty body. */
  restart(id: string): Promise<Device>;
}
