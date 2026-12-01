/**
 * Who holds one device, read from the service's agent-access grant (frames device-agent-driving and device-agent-paused):
 * a thread grant for this device means an agent can use it (the service does not say it is acting now), and `grant.paused` means the person has taken it over.
 * Take over and Hand back are the service's `PUT /api/devices/agent-access/grant/paused`. With no grant for this device
 * the answer is `null` and the caller keeps its own (Planned or preview) agent state.
 */
import { useState } from "react";
import { ApiFailure } from "../../../api/client";
import { agentApi } from "../agentApi";
import type { DeviceAgentState } from "../planned";
import { plain } from "../model";
import { useAgentAccess } from "./useAgentAccess";

export interface DeviceAgent {
  /** The agent's hold on this device, or `null` when the service holds no grant for it. */
  state: DeviceAgentState | null;
  /** Take over (`true`) or hand back (`false`); refused text is returned, `null` when it worked. */
  setPaused(paused: boolean): Promise<string | null>;
}

export function useDeviceAgent(deviceId: string): DeviceAgent {
  const read = useAgentAccess("device-view");
  const [pending, setPending] = useState(false);
  const grant = read.data && !read.data.planned ? read.data.state?.grant ?? null : null;
  const mine = grant !== null && grant.device === deviceId && grant.thread !== null ? grant : null;
  return {
    state: mine ? { status: mine.paused ? "paused" : "granted", name: mine.agent } : null,
    async setPaused(paused) {
      if (!mine || mine.thread === null || pending) return null;
      setPending(true);
      try {
        const answer = await agentApi().setPaused(mine.thread, mine.device, paused);
        read.setData({ state: answer, planned: false });
        return null;
      } catch (error) {
        return error instanceof ApiFailure ? plain(error.message, 200) : "Something went wrong.";
      } finally {
        setPending(false);
      }
    },
  };
}
