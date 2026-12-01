/**
 * The real client for the agent-device permission routes of docs/devices.md (H27): `GET /api/devices/agent-access`
 * (Local read, `AgentAccessState`), `PUT /api/devices/agent-access` (one `AgentAccessSetting`, Person-class), `POST
 * /api/devices/agent-access/requests/{id}/answer` (one `AgentDeviceAnswer`, Person-class) and `DELETE
 * /api/devices/agent-access/grant` (Person-class; one grant, a thread's grants, or every grant). It copies `toolsApi.ts`:
 * `request` adds the person key for the three writes through `personKey.ts`, the id in a path is encoded and only ever one
 * the service gave, and the generated contract types are the only shape the permission surface draws.
 *
 * The panel keeps no Planned client for the read: a `404` from `GET /api/devices/agent-access` means an older service with
 * no route, and `agentRouteMissing` is the fallback signal the panel draws its Planned note from.
 */
import { useEffect, useState } from "react";
import { ApiFailure, request } from "../../api/client";
import type { AgentAccessSetting } from "../../generated/AgentAccessSetting";
import type { AgentAccessState } from "../../generated/AgentAccessState";
import type { AgentDeviceAnswer } from "../../generated/AgentDeviceAnswer";
import type { AgentDeviceDecision } from "../../generated/AgentDeviceDecision";
import type { AgentDeviceGrant } from "../../generated/AgentDeviceGrant";
import type { AgentGrantPause } from "../../generated/AgentGrantPause";
import type { AgentDeviceRequest } from "../../generated/AgentDeviceRequest";

export type { AgentAccessState, AgentDeviceDecision, AgentDeviceGrant, AgentDeviceRequest };

const q = encodeURIComponent;

/** A `404` from the read means an older service has no agent-access route; any other failure is a real error. */
export const agentRouteMissing = (error: unknown): boolean => error instanceof ApiFailure && error.status === 404;

/** The filters the revoke route reads; each is optional, and none means every grant on this computer. */
export interface AgentGrantFilter {
  project?: string;
  thread?: string;
  device?: string;
}

export interface AgentApi {
  /** `GET /api/devices/agent-access`: one Local read of the switch, the newest waiting request and the newest thread grant. */
  read(signal?: AbortSignal): Promise<AgentAccessState>;
  /** `PUT /api/devices/agent-access`: the person's switch, answered with the state read back. Person-class. */
  setAccess(enabled: boolean): Promise<AgentAccessState>;
  /** `POST /api/devices/agent-access/requests/{id}/answer`: one person's decision, answered with the state. Person-class. */
  answer(id: string, decision: AgentDeviceDecision, reply?: string): Promise<AgentAccessState>;
  /** `DELETE /api/devices/agent-access/grant`: drops matching grants; the device itself keeps running. Person-class. */
  revoke(filter?: AgentGrantFilter): Promise<AgentAccessState>;
  /** `PUT /api/devices/agent-access/grant/paused`: take the device over from the agent (`true`) or hand it back. The grant stays. Person-class. */
  setPaused(thread: string, device: string, paused: boolean): Promise<AgentAccessState>;
}

const http: AgentApi = {
  read: (signal) => request<AgentAccessState>("GET", "/api/devices/agent-access", undefined, signal),
  setAccess: (enabled) =>
    request<AgentAccessState>("PUT", "/api/devices/agent-access", { enabled } satisfies AgentAccessSetting),
  answer: (id, decision, reply) =>
    request<AgentAccessState>(
      "POST",
      `/api/devices/agent-access/requests/${q(id)}/answer`,
      { decision, ...(reply === undefined ? {} : { reply }) } satisfies AgentDeviceAnswer,
    ),
  revoke: (filter = {}) => {
    const query = new URLSearchParams();
    if (filter.project !== undefined) query.set("project", filter.project);
    if (filter.thread !== undefined) query.set("thread", filter.thread);
    if (filter.device !== undefined) query.set("device", filter.device);
    const encoded = query.toString();
    const suffix = encoded ? `?${encoded}` : "";
    return request<AgentAccessState>("DELETE", `/api/devices/agent-access/grant${suffix}`);
  },
  setPaused: (thread, device, paused) =>
    request<AgentAccessState>("PUT", "/api/devices/agent-access/grant/paused", { thread, device, paused } satisfies AgentGrantPause),
};

let current: AgentApi = http;
let version = 0;
const listeners = new Set<() => void>();

export const agentApi = (): AgentApi => current;

/** Tests and the dev-only preview install a mock here; `null` puts the real client back. */
export function setAgentApi(next: AgentApi | null): void {
  current = next ?? http;
  version += 1;
  for (const listener of listeners) listener();
}

/** Changes when the client is swapped, so an open panel reads from the new one. */
export function useAgentApiVersion(): number {
  const [seen, setSeen] = useState(version);
  useEffect(() => {
    const listener = () => setSeen(version);
    listeners.add(listener);
    listener();
    return () => { listeners.delete(listener); };
  }, []);
  return seen;
}
