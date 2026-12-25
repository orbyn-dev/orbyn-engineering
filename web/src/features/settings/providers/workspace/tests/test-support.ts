import { screen, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, vi } from "vitest";
import type { EngineStatus } from "../../../../../api/types";
import type { EngineCapabilities } from "../../../../../generated/EngineCapabilities";
import { useConnection } from "../../../../../product/state/connection";
import { useWorkspace } from "../../../../../product/state/workspace";
import { installMockFetch } from "../../../../../test-support";
import { wireWrites } from "../../../../../wire.test-support";
import type { InstanceStore } from "../../ProviderInstances";

const BASE_CAPABILITIES: EngineCapabilities = {
  managed: true,
  streaming: true,
  approvals: true,
  resume: true,
  mcp: true,
  sandbox: true,
  skill_delivery: [],
  goal_control: true,
  decline_feedback: false,
  permission_modes: ["supervised", "auto_edits", "auto", "full_access"],
  background_tasks: false,
  stop_task: false,
  steer: true,
  fork: false,
  revert: false,
};

export function makeEngine(patch: Partial<EngineStatus> = {}): EngineStatus {
  const { capabilities, ...rest } = patch;
  return {
    id: "claude",
    name: "Claude Code",
    tier: "native",
    installed: true,
    path: "/opt/homebrew/bin/claude",
    version: "2.1.318",
    auth: "logged_in",
    installer: "npm",
    latest: null,
    support: "tested",
    update_command: null,
    manual_hint: null,
    sign_in_command: null,
    updating: false,
    problem: null,
    capabilities: capabilities ? { ...BASE_CAPABILITIES, ...capabilities } : BASE_CAPABILITIES,
    ...rest,
  };
}

export function makeCodexEngine(overrides: Partial<EngineStatus> = {}): EngineStatus {
  return makeEngine({
    id: "codex",
    name: "Codex",
    path: "/engine",
    version: "0.166.0",
    ...overrides,
  });
}

export function makeInstanceStore(patch: Partial<InstanceStore> = {}): InstanceStore {
  return {
    raw: [],
    instances: [],
    disabled: false,
    error: null,
    conflict: false,
    save: vi.fn(async () => null),
    reload: vi.fn(),
    ...patch,
  };
}

export async function reportEngines(mock: { setEngines(list: EngineStatus[]): void }, engines: EngineStatus[]) {
  mock.setEngines(engines);
  await useWorkspace.getState().refreshEngines();
}

export async function openProviderTab(name: string, tab: "Account & Connection" | "Advanced" = "Advanced") {
  const table = await screen.findByRole("table", { name: "Providers" });
  await userEvent.click(within(table).getByRole("button", { name: `Open ${name}` }));
  if (tab !== "Account & Connection") {
    await userEvent.click(await screen.findByRole("tab", { name: tab }));
  }
}

export const engineWrites = () => wireWrites().filter((call) => call.path.startsWith("/api/engines"));

/** Installs the providers mock fetch lifecycle (`beforeEach`/`afterEach`) and returns a live handle to the active mock API. */
export function installProvidersMockLifecycle(options?: { onBeforeRefresh?: () => void }): ReturnType<typeof installMockFetch> {
  type ActiveMock = ReturnType<typeof installMockFetch>;
  let current: ActiveMock | null = null;
  beforeEach(async () => {
    current = installMockFetch();
    current.reset("providers");
    useConnection.setState({ offline: false });
    options?.onBeforeRefresh?.();
    await useWorkspace.getState().refreshEngines();
  });
  afterEach(() => {
    useConnection.setState({ offline: false });
  });
  return new Proxy({} as ActiveMock, {
    get(_target, prop) {
      if (!current) throw new Error("installProvidersMockLifecycle accessed outside a test");
      const value = Reflect.get(current, prop, current);
      return typeof value === "function" ? value.bind(current) : value;
    },
  });
}

export const openProvider = async (user: ReturnType<typeof userEvent.setup>, name: string) => {
  const table = await screen.findByRole("table", { name: "Providers" });
  await user.click(within(table).getByRole("button", { name: `Open ${name}` }));
  return screen.findByRole("heading", { level: 2, name });
};

export const openWorkspaceTab = async (user: ReturnType<typeof userEvent.setup>, name: string) => {
  const target = name === "Config" || name === "Behavior" ? "Advanced" : name;
  await user.click(await screen.findByRole("tab", { name: target }));
  return screen.findByRole("tabpanel");
};

/** Writes only: preference queries are POST reads and are not mutations. */
export const mutationWrites = () => wireWrites().filter((call) => !call.path.endsWith("/preferences/query"));
