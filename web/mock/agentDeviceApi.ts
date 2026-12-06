/**
 * MOCK of the H27 agent-device permission routes, for jsdom tests and `#/preview/devices`. It is installed through
 * `setAgentApi` from `src/features/devices/agentApi.ts`, the same way `createDeviceToolsApiMock` stands in for the real
 * tools client. It answers the generated contract (`AgentAccessState`, `AgentDeviceDecision`), refuses with the service's
 * own sentences, and records every write so a test can prove one press made one request.
 *
 * The default state is off, as on a real service. `installed: false` models a switch that is on while the pinned
 * agent-device install is missing: the state stays off and carries the service's "Install agent-device first." sentence.
 */
import { ApiFailure } from "../src/api/client.ts";
import type { AgentAccessState } from "../src/generated/AgentAccessState.ts";
import type { AgentDeviceDecision } from "../src/generated/AgentDeviceDecision.ts";
import type { AgentDeviceGrant } from "../src/generated/AgentDeviceGrant.ts";
import type { AgentDeviceRequest } from "../src/generated/AgentDeviceRequest.ts";
import type { AgentApi, AgentGrantFilter } from "../src/features/devices/agentApi.ts";

const SWITCH_OFF = "Agent device access is built, but this build keeps it off. It has not run on a real device yet.";
const INSTALL_FIRST = "Install agent-device first.";
const OFF = "Agent access is off.";

const STATUS: Record<string, [number, string]> = {
  not_found: [404, "No such route."],
  invalid_input: [400, SWITCH_OFF],
  agent_access_off: [403, OFF],
  person_required: [403, "This action needs the person at the desktop app."],
  desktop_required: [403, "This action is only available in the desktop app."],
};

const refuse = (code: string): never => {
  const [status, message] = STATUS[code] ?? [502, "The service could not do that."];
  throw new ApiFailure(code, message, status);
};

const clone = <T,>(value: T): T => structuredClone(value);

export type AgentWrite =
  | { type: "access"; enabled: boolean }
  | { type: "answer"; id: string; decision: AgentDeviceDecision; reply?: string }
  | { type: "revoke"; filter: AgentGrantFilter }
  | { type: "paused"; thread: string; device: string; paused: boolean };

export interface AgentDeviceApiMock extends AgentApi {
  /** How many state reads answered or failed. */
  readonly reads: number;
  /** Every write the surface sent, in order (a refused write included). */
  readonly writes: AgentWrite[];
  /** The current state, copied. */
  readState(): AgentAccessState;
  setState(state: AgentAccessState): void;
  /** Whether the pinned install exists; `false` makes a switch that is on resolve off with the install sentence. */
  setInstalled(installed: boolean): void;
  /** Make the next read fail with this code (`not_found` is the older-service 404). */
  failNextRead(code: string | null): void;
  /** Make the next write fail with this code. */
  failNextWrite(code: string | null): void;
  /** Make the next switch write fail with the switch-off sentence, or one this test names. */
  refuseNextAccess(message?: string): void;
  /** Holds the next write until the returned function runs, so a test can press again during one request. */
  holdNextWrite(): () => void;
}

/** The short name for callers that read this mock beside the `agentApi` client. */
export const createAgentMock = createAgentDeviceApiMock;

export function createAgentDeviceApiMock(init: {
  access?: boolean;
  request?: AgentDeviceRequest | null;
  requests?: AgentDeviceRequest[];
  grant?: AgentDeviceGrant | null;
  installed?: boolean;
  delayMs?: number;
} = {}): AgentDeviceApiMock {
  let setting = init.access === true;
  let installed = init.installed !== false;
  let requests: AgentDeviceRequest[] = init.requests ? clone(init.requests) : init.request ? [clone(init.request)] : [];
  let grant: AgentDeviceGrant | null = init.grant ?? null;
  let readFail: string | null = null;
  let writeFail: string | null = null;
  let accessFail: string | null = null;
  let gate: Promise<void> | null = null;
  let release: (() => void) | null = null;
  let reads = 0;
  const writes: AgentWrite[] = [];
  const wait = () => new Promise<void>((resolve) => setTimeout(resolve, init.delayMs ?? 0));
  const take = (held: string | null): string | null => held;
  const snapshot = (): AgentAccessState => {
    const on = setting && installed;
    const waiting = on ? clone(requests) : [];
    return {
      enabled: on,
      request: waiting.at(-1) ?? null,
      ...(waiting.length > 0 ? { requests: waiting } : {}),
      grant: on && grant ? clone(grant) : null,
      ...(setting && !installed ? { reason: INSTALL_FIRST } : {}),
    };
  };
  const enter = async (): Promise<void> => {
    await wait();
    const held = gate;
    if (held) await held;
    const code = take(writeFail);
    writeFail = null;
    if (code !== null) refuse(code);
  };
  return {
    get reads() { return reads; },
    writes,
    readState: snapshot,
    setState(next) {
      setting = next.enabled;
      installed = true;
      requests = next.requests?.length ? clone(next.requests) : next.request ? [clone(next.request)] : [];
      grant = next.grant ? clone(next.grant) : null;
    },
    setInstalled(next) { installed = next; },
    failNextRead(code) { readFail = code; },
    failNextWrite(code) { writeFail = code; },
    refuseNextAccess(message = SWITCH_OFF) { accessFail = message; },
    holdNextWrite() {
      gate = new Promise<void>((resolve) => { release = resolve; });
      return () => {
        const go = release;
        gate = null;
        release = null;
        go?.();
      };
    },
    async read() {
      reads += 1;
      await wait();
      const code = take(readFail);
      readFail = null;
      if (code !== null) refuse(code);
      return snapshot();
    },
    async setAccess(enabled) {
      writes.push({ type: "access", enabled });
      await enter();
      const refusal = accessFail;
      accessFail = null;
      if (refusal !== null) throw new ApiFailure("invalid_input", refusal, 400);
      setting = enabled;
      if (!enabled) {
        // Turning the switch off clears every grant and waiting request; the device itself keeps running.
        requests = [];
        grant = null;
      }
      return snapshot();
    },
    async answer(id, decision, reply) {
      writes.push({ type: "answer", id, decision, ...(reply === undefined ? {} : { reply }) });
      await enter();
      if (!(setting && installed)) refuse("agent_access_off");
      const index = requests.findIndex((one) => one.id === id);
      if (index === -1) return refuse("not_found");
      const waiting = requests[index]!;
      requests = requests.filter((one) => one.id !== id);
      if (decision === "thread") {
        grant = {
          agent: waiting.agent,
          device: waiting.device,
          scope: "thread",
          thread: waiting.thread,
          paused: false,
        };
      }
      // `once` covers this turn only, so it stores no thread grant; `deny` leaves an earlier grant alone.
      return snapshot();
    },
    async setPaused(thread, device, paused) {
      writes.push({ type: "paused", thread, device, paused });
      await enter();
      if (!(setting && installed)) refuse("agent_access_off");
      if (grant === null || grant.thread !== thread || grant.device !== device) return refuse("not_found");
      grant = { ...grant, paused };
      return snapshot();
    },
    async revoke(filter = {}) {
      writes.push({ type: "revoke", filter: { ...filter } });
      await enter();
      const matches = grant !== null
        && (filter.thread === undefined || grant.thread === filter.thread)
        && (filter.device === undefined || grant.device === filter.device);
      const every = filter.project === undefined && filter.thread === undefined && filter.device === undefined;
      if (grant !== null && (every || matches)) grant = null;
      return snapshot();
    },
  };
}
