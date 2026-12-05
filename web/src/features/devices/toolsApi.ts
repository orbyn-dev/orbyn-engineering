/**
 * The real client for the Device tools routes of docs/devices.md (H26): `GET /api/devices/{id}/tools` (Local read,
 * `DeviceToolsState`), `PUT /api/devices/{id}/tools` (one `DeviceToolChange`, Person-class) and `POST
 * /api/devices/{id}/push` (one `PushRequest`, Person-class, iOS only), plus the Local read `GET
 * /api/devices/{id}/elements` (show elements, Android only). It copies `api.ts`: `request` adds the person key
 * for the two writes through `personKey.ts`, the id in a path is encoded and only ever one the device list gave, and
 * the generated contract types are the only shape the drawer draws.
 *
 * The drawer keeps the Planned client for one thing only: a `404` from the read means an older service with no tools
 * route, and `planned.ts`'s `deviceTools` answers `null` there, so the drawer draws its Planned unavailable note.
 */
import { useEffect, useState } from "react";
import { ApiFailure, request } from "../../api/client";
import type { DeviceElements } from "../../generated/DeviceElements";
import type { DeviceToolChange } from "../../generated/DeviceToolChange";
import type { DeviceToolsState } from "../../generated/DeviceToolsState";
import type { PushOutcome } from "../../generated/PushOutcome";
import type { PushRequest } from "../../generated/PushRequest";

export type { DeviceElement } from "../../generated/DeviceElement";
export type { DeviceElements } from "../../generated/DeviceElements";
export type { ElementBounds } from "../../generated/ElementBounds";
export type { DeviceToolChange } from "../../generated/DeviceToolChange";
export type { DeviceToolsState } from "../../generated/DeviceToolsState";
export type { PushOutcome } from "../../generated/PushOutcome";
export type { PushRequest } from "../../generated/PushRequest";
export type { ToolControl } from "../../generated/ToolControl";

const q = encodeURIComponent;

/** A `404` from the read means an older service has no tools route; any other failure is a real error. */
export const toolsRouteMissing = (error: unknown): boolean => error instanceof ApiFailure && error.status === 404;

export interface DeviceToolsApi {
  /** `GET /api/devices/{id}/tools`: a Local read; a failed field is `null`, never an error. */
  read(id: string, signal?: AbortSignal): Promise<DeviceToolsState>;
  /** `PUT /api/devices/{id}/tools`: one typed change, answered with the state read back. Person-class. */
  change(id: string, change: DeviceToolChange): Promise<DeviceToolsState>;
  /** `POST /api/devices/{id}/push`: the iOS-only test notification. Person-class. */
  push(id: string, body: PushRequest): Promise<PushOutcome>;
  /**
   * `GET /api/devices/{id}/elements`: a Local read of the labelled elements on the Android screen now. Never called
   * for iOS, whose service answer is `action_unsupported`; a failure is the service's own sentence in an `ApiFailure`.
   */
  elements(id: string, signal?: AbortSignal): Promise<DeviceElements>;
}

const http: DeviceToolsApi = {
  read: (id, signal) => request<DeviceToolsState>("GET", `/api/devices/${q(id)}/tools`, undefined, signal),
  change: (id, change) => request<DeviceToolsState>("PUT", `/api/devices/${q(id)}/tools`, change),
  push: (id, body) => request<PushOutcome>("POST", `/api/devices/${q(id)}/push`, body),
  elements: (id, signal) => request<DeviceElements>("GET", `/api/devices/${q(id)}/elements`, undefined, signal),
};

let current: DeviceToolsApi = http;
let version = 0;
const listeners = new Set<() => void>();

export const deviceToolsApi = (): DeviceToolsApi => current;

/** Tests and the dev-only preview install a mock here; `null` puts the real client back. */
export function setDeviceToolsApi(next: DeviceToolsApi | null): void {
  current = next ?? http;
  version += 1;
  for (const listener of listeners) listener();
}

/** Changes when the client is swapped, so an open drawer reads from the new one. */
export function useDeviceToolsApiVersion(): number {
  const [seen, setSeen] = useState(version);
  useEffect(() => {
    const listener = () => setSeen(version);
    listeners.add(listener);
    listener();
    return () => { listeners.delete(listener); };
  }, []);
  return seen;
}

// The short names beside the file's own name, so a caller reads `toolsApi` exactly as `api.ts`'s callers read `devicesApi`.
export const toolsApi = deviceToolsApi;
export const setToolsApi = setDeviceToolsApi;
export const useToolsApiVersion = useDeviceToolsApiVersion;
export type ToolsApi = DeviceToolsApi;
