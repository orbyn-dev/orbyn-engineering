/**
 * The tool rows and the one agent-device install of docs/devices.md, shared by the feature mock
 * (`createDevicesMock`) and the service mock (`createMockApi`). Nothing here is a production route:
 * tests and the dev previews install it, and the real client is `web/src/features/devices/api.ts`.
 */
import { ApiFailure } from "../src/api/client.ts";
import type { DeviceToolInstallResult } from "../src/generated/DeviceToolInstallResult.ts";
import type { DeviceToolList } from "../src/generated/DeviceToolList.ts";
import type { DeviceToolRow } from "../src/generated/DeviceToolRow.ts";
import type { DeviceToolState } from "../src/generated/DeviceToolState.ts";

/** The pin this build installs; the service reports the same version once installed. */
export const AGENT_DEVICE_VERSION = "0.21.44";
export const AGENT_DEVICE_ID = "agent-device";
export const AGENT_DEVICE_NEEDS_NODE = "agent-device needs Node.js.";
export const INSTALL_FAILED = "agent-device could not be installed. Try again.";
export const INSTALL_BUSY = "Another agent-device install is already running.";
export const PERSON_REQUIRED = "This action needs the person at the desktop app.";

const defaultRows = (): DeviceToolRow[] => [
  { id: "adb", name: "adb", required: true, state: "ready" },
  { id: "emulator", name: "emulator", required: true, state: "ready" },
  { id: "xcrun", name: "xcrun", required: true, state: "ready" },
  { id: AGENT_DEVICE_ID, name: AGENT_DEVICE_ID, required: false, state: "missing" },
];

/** What the next install answers: a result, or a refusal thrown as the service's `ApiFailure`. */
export type NextInstall =
  | { state: "done" }
  | { state: "failed"; error?: string }
  | { code: string; status?: number; message?: string };

export interface DeviceToolsMock {
  /** How many times `GET /api/devices/tools` answered. */
  readonly reads: number;
  /** How many install requests started, a refused one included. */
  readonly installs: number;
  /** Replaces every row, for a platform whose tools are missing. */
  setRows(rows: DeviceToolRow[]): void;
  /** Replaces the agent-device row's state, version and note. */
  setAgentDevice(state: DeviceToolState, details?: { version?: string | null; note?: string | null }): void;
  /** What the next install answers. `null` is the normal idempotent success. */
  nextInstall(answer: NextInstall | null): void;
  /** Holds the next install until the returned function runs, so a test can see the one busy state. */
  holdInstall(): () => void;
  /** The `GET /api/devices/tools` body, copied. */
  list(): DeviceToolList;
  /** The install result after the next hold, for the feature client. */
  install(): Promise<DeviceToolInstallResult>;
  /** The install result immediately, for the sync service mock. */
  installResult(): DeviceToolInstallResult;
  reset(): void;
}

export function createDeviceToolsMock(): DeviceToolsMock {
  let rows = defaultRows();
  let next: NextInstall | null = null;
  let gate: Promise<void> | null = null;
  let release: (() => void) | null = null;
  let reads = 0;
  let installs = 0;

  const setAgentDevice = (state: DeviceToolState, details: { version?: string | null; note?: string | null } = {}) => {
    const row: DeviceToolRow = { id: AGENT_DEVICE_ID, name: AGENT_DEVICE_ID, required: false, state };
    if (details.version) row.version = details.version;
    if (details.note) row.note = details.note;
    const at = rows.findIndex((entry) => entry.id === AGENT_DEVICE_ID);
    rows = at === -1 ? [...rows, row] : [...rows.slice(0, at), row, ...rows.slice(at + 1)];
  };

  const isRefusal = (value: NextInstall | null): value is { code: string; status?: number; message?: string } => value !== null && "code" in value;

  const answer = (): DeviceToolInstallResult => {
    const queued = next;
    next = null;
    if (isRefusal(queued)) {
      const status = queued.status ?? (queued.code === "install_busy" ? 409 : queued.code === "person_required" || queued.code === "desktop_required" ? 403 : 502);
      const message = queued.message ?? (queued.code === "install_busy" ? INSTALL_BUSY : queued.code === "person_required" || queued.code === "desktop_required" ? PERSON_REQUIRED : INSTALL_FAILED);
      throw new ApiFailure(queued.code, message, status);
    }
    if (queued?.state === "failed") return { state: "failed", error: queued.error ?? INSTALL_FAILED };
    setAgentDevice("ready", { version: AGENT_DEVICE_VERSION });
    return { state: "done", version: AGENT_DEVICE_VERSION };
  };

  return {
    get reads() {
      return reads;
    },
    get installs() {
      return installs;
    },
    setRows(nextRows) {
      rows = nextRows.map((row) => ({ ...row }));
    },
    setAgentDevice,
    nextInstall(value) {
      next = value;
    },
    holdInstall() {
      gate = new Promise<void>((resolve) => { release = resolve; });
      return () => {
        const go = release;
        gate = null;
        release = null;
        go?.();
      };
    },
    list() {
      reads += 1;
      return { tools: rows.map((row) => ({ ...row })), checked_at: "2026-11-08T14:02:00Z" };
    },
    async install() {
      installs += 1;
      const held = gate;
      if (held) await held;
      return answer();
    },
    installResult() {
      installs += 1;
      return answer();
    },
    reset() {
      rows = defaultRows();
      next = null;
      gate = null;
      release = null;
      reads = 0;
      installs = 0;
    },
  };
}
