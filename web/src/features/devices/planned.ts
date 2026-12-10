/**
 * PROVISIONAL: the pieces the Devices frames need that this web client has no production method for (tool checks and
 * versions, the setup hub's access sample). There is NO production web implementation: the
 * default client below answers `null` and calls nothing, so the UI draws the frame's Planned or unavailable state. The
 * dev-only mock (`web/mock/devices.ts`) installs a typed client for tests and `#/preview/devices`. H26's tools and H27's
 * agent permission have their own real clients (`toolsApi.ts` and `agentApi.ts`).
 */

import { useEffect, useState } from "react";
import type { DeviceToolsState } from "../../generated/DeviceToolsState";
import { ApiFailure } from "../../api/client";
import type { Device, DeviceToolList, Platform } from "./contract";
import { pointerDevice, typeDevice, type DevicePoint, type DevicePointerInput } from "./liveInput";
import { streamDeviceFrames, type LiveStreamOptions } from "./liveStream";

/** A row's state in the setup hub. `not_checked` is an installed version whose update was not checked; `installing` is the
 * agent-device row between the click and the service's one answer, not a service state. */
export type ToolState = "ready" | "missing" | "update" | "not_checked" | "checking" | "installing" | "failed";

/** The vendor's own instructions. Text is untrusted as everywhere: it is drawn capped, never as markup. */
export interface ToolStep {
  title: string;
  text: string;
  command?: string;
  url?: string;
  domain?: string;
}

export interface DeviceTool {
  /** A fixed id from this client; never used as a command or a selector. */
  id: string;
  name: string;
  /** Required tools block Continue; agent-device is optional. */
  required: boolean;
  state: ToolState;
  version: string | null;
  /** The latest tested version, when a check answered. */
  latest: string | null;
  /** A byte label the service sent, such as `212 of 340 KB`. */
  size?: string;
  note?: string;
  steps?: ToolStep;
}

/** What the one install Orbyn runs reports. The mock emits these; the production client never starts. */
export interface InstallProgress {
  state: "installing" | "failed" | "done";
  done: number;
  total: number;
  line: string;
  error?: string;
  lines: string[];
}

export interface ToolSnapshot {
  platform: Platform;
  tools: DeviceTool[];
  /** The setup hub's agent-access sample (H21); the H27 permission surface reads and writes the real routes. */
  access: boolean;
  /** A display string, when a check has run. */
  checkedAt: string | null;
  offline: boolean;
  install: InstallProgress | null;
}

export interface ToolVersions {
  tools: DeviceTool[];
  checkedAt: string | null;
  offline: boolean;
}

export interface DevicesPlannedApi extends DeviceToolsPlannedApi {
  /** Whether the setup and tool checks exist at all. `null` is "Planned": no route answers. */
  status(signal?: AbortSignal): Promise<{ supported: boolean } | null>;
  tools(platform: Platform, signal?: AbortSignal): Promise<ToolSnapshot | null>;
  check(platform: Platform, signal?: AbortSignal): Promise<ToolSnapshot | null>;
  install(
    platform: Platform,
    onProgress: (progress: InstallProgress) => void,
    signal?: AbortSignal,
  ): Promise<ToolSnapshot | null>;
  setAccess(on: boolean): Promise<boolean | null>;
  versions(signal?: AbortSignal): Promise<ToolVersions | null>;
}

/** The production tools read, supplied by `api.ts` so this file never imports it (the api -> planned graph stays acyclic). */
let readServiceTools: ((signal?: AbortSignal) => Promise<DeviceToolList>) | null = null;
export function setServiceToolsSource(read: (signal?: AbortSignal) => Promise<DeviceToolList>): void {
  readServiceTools = read;
}

const checkedClock = (stamp: string): string | null => {
  const at = new Date(stamp);
  return Number.isNaN(at.getTime()) ? null : at.toLocaleTimeString([], { hour: "2-digit", minute: "2-digit", hour12: false });
};

/** The installed versions the service reports (`GET /api/devices/tools`). A `404` is an older service: Planned (`null`). */
async function serviceVersions(signal?: AbortSignal): Promise<ToolVersions | null> {
  if (!readServiceTools) return null;
  try {
    const list = await readServiceTools(signal);
    if (typeof list !== "object" || list === null || !Array.isArray(list.tools)) return null;
    return {
      tools: list.tools.map((row) => ({
        id: row.id,
        name: row.name,
        required: row.required,
        state: row.state === "update" ? "ready" : row.state,
        version: row.version ?? null,
        latest: null,
        note: row.state === "failed" ? row.note ?? undefined : undefined,
      })),
      checkedAt: checkedClock(list.checked_at),
      offline: false,
    };
  } catch (error) {
    if (error instanceof ApiFailure && error.status === 404) return null;
    throw error;
  }
}

/** Production: every read but the tool versions answers `null` and sends nothing; versions read the service's tools route. */
const absent: DevicesPlannedApi = {
  status: async () => null,
  tools: async () => null,
  check: async () => null,
  install: async () => null,
  setAccess: async () => null,
  versions: serviceVersions,
  deviceTools: async () => null,
};

let current: DevicesPlannedApi = absent;
let version = 0;
const listeners = new Set<() => void>();

export const devicesPlannedApi = (): DevicesPlannedApi => current;

/** Tests and the dev-only preview install a client here; `null` puts the absent production client back. */
export function setDevicesPlannedApi(next: DevicesPlannedApi | null): void {
  current = next ?? absent;
  version += 1;
  for (const listener of listeners) listener();
}

/** Changes when the planned client is swapped, so a screen reads again from the new one. */
export function usePlannedApiVersion(): number {
  const [seen, setSeen] = useState(version);
  useEffect(() => {
    const listener = () => setSeen(version);
    listeners.add(listener);
    listener();
    return () => { listeners.delete(listener); };
  }, []);
  return seen;
}

/** Whether the planned surface answers. `null` while asking; `false` in production (the setup and checks are Planned). */
export function usePlannedSupport(): boolean | null {
  const seen = usePlannedApiVersion();
  const [supported, setSupported] = useState<boolean | null>(null);
  useEffect(() => {
    let live = true;
    void devicesPlannedApi().status().then(
      (answer) => { if (live) setSupported(answer?.supported === true); },
      () => { if (live) setSupported(false); },
    );
    return () => { live = false; };
  }, [seen]);
  return supported;
}

/** The restart action's own words, shared by the frozen and crashed overlays. */
export const restartLabel = (state: Device["state"]): string => (state === "crashed" ? "Start it again" : "Restart device");

/* ------------------------------------------------------------------------------------------------------------------ */
/* H26 device tools and H27 agent permission. Both have their own real clients (`toolsApi.ts` and `agentApi.ts`), so    */
/* this block keeps only H26's fallback read: a `404` from `GET /api/devices/{id}/tools` means an older service, and     */
/* production answers `null` here, so the drawer draws its Planned unavailable note with no control. H27's 404 is the    */
/* same signal but is answered directly by `agentApi.ts`'s caller. The dev-only mocks fill the preview states in.         */
/* ------------------------------------------------------------------------------------------------------------------ */

export type { DeviceToolsState } from "../../generated/DeviceToolsState";

/**
 * The one H26 Planned member kept: the fallback read for a `404` from the real route. Production answers `null`, which
 * is the "older service has no tools route" case the drawer draws as its Planned unavailable note.
 */
export interface DeviceToolsPlannedApi {
  deviceTools(id: string, signal?: AbortSignal): Promise<DeviceToolsState | null>;
}
/* ---------------------------------------------------------------------------------------------------------------- */
/* Phase 2 (H22, H23, H27): the live screen stream, its pointer and text input, and the agent that may be driving.  */
/* docs/devices.md defines none of this yet. The members live on their own typed surface below so this block stays  */
/* additive: the production default answers `null` and sends nothing, and the dev-only mock supplies the frames.     */
/* ---------------------------------------------------------------------------------------------------------------- */

export type { DevicePoint, DevicePointerInput } from "./liveInput";

/** One live screen frame: a PNG as base64, plus the agent's cursor when it is driving. */
export interface DeviceLiveFrame {
  image: string;
  cursor?: DevicePoint;
}

/**
 * Who holds the device: the person (off), the agent acting now (driving), the agent paused by the person, or an agent
 * that holds a grant and may use it (granted: the service does not say it is acting, so nothing claims it is).
 */
export interface DeviceAgentState {
  status: "off" | "driving" | "paused" | "granted";
  /** The agent's own name, untrusted text: it is drawn capped and escaped, never as markup. */
  name: string | null;
}

/**
 * The live members. `stream` has a production implementation now (the polled `frame` action), and so do pointer and
 * typing (the Android `tap`, `swipe` and `type_text` actions); each answers `null` for a device whose detail does not
 * list its action. The agent's hold is read from the service's grant (`agent/useDeviceAgent.ts`), so this surface keeps
 * `agentState` as its one placeholder: production answers `null` and sends nothing.
 */
export interface DevicesLivePlannedApi {
  /** Start the stream. `null` is Planned (the detail does not list `frame`); `true` means frames may arrive until `signal` aborts. */
  stream(
    id: string,
    onFrame: (frame: DeviceLiveFrame) => void,
    signal?: AbortSignal,
    options?: LiveStreamOptions,
  ): Promise<boolean | null>;
  /** Send one touch, swipe or scroll. `null` is Planned. */
  pointer(id: string, input: DevicePointerInput): Promise<boolean | null>;
  /** Type text into the focused device field; `\n` is Return. `null` is Planned. */
  typeText(id: string, text: string): Promise<boolean | null>;
  /** Read the agent's hold on the device, or ask for it (`take_over`) or release it (`hand_back`). `null` is Planned. */
  agentState(id: string, change?: "take_over" | "hand_back", signal?: AbortSignal): Promise<DeviceAgentState | null>;
}

/** Production: the live screen polls `frame`, and pointer and typing send `tap`, `swipe` and `type_text`; only the agent state here is a placeholder. */
const productionLive: DevicesLivePlannedApi = {
  stream: streamDeviceFrames,
  pointer: pointerDevice,
  typeText: typeDevice,
  agentState: async () => null,
};

const liveMembers = (api: DevicesPlannedApi): DevicesLivePlannedApi | null => {
  const candidate = api as Partial<DevicesLivePlannedApi>;
  return typeof candidate.stream === "function"
    && typeof candidate.pointer === "function"
    && typeof candidate.typeText === "function"
    && typeof candidate.agentState === "function"
    ? candidate as DevicesLivePlannedApi
    : null;
};

/** The live surface of the installed Planned client, or production: a real frame stream, real pointer and typing, and a placeholder agent state that only an installed client fills. */
export const devicesLivePlannedApi = (): DevicesLivePlannedApi => liveMembers(current) ?? productionLive;

/** True when the live surface is the production one, not an installed Planned client such as the dev mock: only then does the live screen stop being Planned. */
export const liveScreenIsReal = (): boolean => liveMembers(current) === null;
