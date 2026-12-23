import { request } from "../../api/client";
import type { BrowserProfile } from "../../api/types";
import type { DeviceToolList } from "../../generated/DeviceToolList";

export { ApiFailure, api } from "../../api/client";
export { queryPreferences, updatePreferences } from "../../api/preferences";
export { semStatus } from "../../api/sem";

const q = encodeURIComponent;

/** Lists named browser profiles managed by the service. */
export function listBrowserProfiles(signal?: AbortSignal) {
  return request<BrowserProfile[]>("GET", "/api/browser-profiles", undefined, signal);
}

/** Creates a named browser profile. */
export function createBrowserProfile(name: string) {
  return request<BrowserProfile>("POST", "/api/browser-profiles", { name });
}

/** Renames a browser profile without closing an active Browser tab. */
export function renameBrowserProfile(id: string, name: string) {
  return request<BrowserProfile>("POST", `/api/browser-profiles/${q(id)}/rename`, { name });
}

/** Clears cookies, storage, and history for a browser profile. */
export function clearBrowserProfile(id: string) {
  return request<void>("POST", `/api/browser-profiles/${q(id)}/clear`);
}

/** Deletes a browser profile. */
export function deleteBrowserProfile(id: string) {
  return request<void>("DELETE", `/api/browser-profiles/${q(id)}`);
}

/** Lists platform and `agent-device` toolchain status for Devices & Simulators. */
export function deviceTools(signal?: AbortSignal) {
  return request<DeviceToolList>("GET", "/api/devices/tools", undefined, signal);
}
