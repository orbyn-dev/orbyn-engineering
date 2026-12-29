import { render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { createEngineHostMock } from "../../../../../../mock/engineHost";
import type { EngineStatus } from "../../../../../api/types";
import { setEngineHostApi } from "../../../../enginehost";
import { installMockFetch } from "../../../../../test-support";
import { ConnectionsArea } from "../areas/providerConnectionsArea";
import type { ProviderInstanceRecord } from "../../providerInstanceData";
import type { InstanceStore } from "../../ProviderInstances";

const baseDeepSeek = (over: Partial<EngineStatus> = {}): EngineStatus => ({
  id: "deepseek",
  name: "DeepSeek Harness",
  tier: "acp",
  installed: true,
  path: "/Applications/Orbyn Engineering.app/Contents/Resources/dsh",
  version: "0.3.0-rc.4",
  latest: null,
  auth: "logged_out",
  installer: "self_managed",
  endpoint_origin: "https://api.deepseek.com",
  support: "tested",
  problem: null,
  update_command: null,
  sign_in_command: null,
  manual_hint: null,
  updating: false,
  capabilities: {
    streaming: true,
    approvals: true,
    resume: true,
    mcp: true,
    sandbox: false,
    managed: true,
    skill_delivery: [],
    goal_control: false,
    decline_feedback: false,
    permission_modes: [],
    background_tasks: false,
    stop_task: true,
    steer: false,
    fork: false,
    revert: false,
  },
  ...over,
});

const emptyStore: InstanceStore = {
  raw: [],
  instances: [],
  disabled: false,
  error: null,
  conflict: false,
  reload: () => undefined,
  save: async () => null,
};

describe("Settings -> Providers -> DeepSeek Connections", () => {
  beforeEach(() => {
    installMockFetch();
  });

  afterEach(() => {
    setEngineHostApi(null);
    vi.restoreAllMocks();
  });

  it("shows honest Not connected / API key required status and KeyStorageRow for DEEPSEEK_API_KEY, triggering readiness refresh on save and remove", async () => {
    const mock = createEngineHostMock({
      storage: [{ engine_id: "deepseek", name: "DeepSeek", choice: "not_asked" }],
    });
    const storageSpy = vi.spyOn(mock, "storage");
    setEngineHostApi(mock);
    const onRecheck = vi.fn();
    const user = userEvent.setup();
    const engine = baseDeepSeek({ auth: "logged_out" });

    render(
      <ConnectionsArea
        engine={engine}
        engines={[engine]}
        instances={[]}
        store={emptyStore}
        limited={false}
        offline={false}
        focusSignInToken={0}
        onRecheck={onRecheck}
        onEditInstance={() => undefined}
        onAddAccount={() => undefined}
        onAddProvider={() => undefined}
      />,
    );

    expect(screen.queryByText(/Sign-in not required/i)).toBeNull();
    expect(screen.queryByText(/zero keys stored in Orbyn/i)).toBeNull();
    expect(screen.getAllByText("Not connected").length).toBeGreaterThan(0);
    expect(screen.getByText(/API key required/)).toBeVisible();
    expect(await screen.findByText("API key", { selector: ".setting-line-title" })).toBeVisible();
    expect(storageSpy).toHaveBeenCalledTimes(1);
    expect(screen.getAllByText("DEEPSEEK_API_KEY").length).toBeGreaterThan(0);

    // Opt in and save DEEPSEEK_API_KEY -> triggers readiness refresh.
    await user.click(screen.getByRole("button", { name: "Choose… key storage for DeepSeek" }));
    const askDialog = await screen.findByRole("dialog", { name: /Let Orbyn keep DeepSeek’s API key in your keychain/ });
    await user.click(within(askDialog).getByRole("button", { name: "Continue" }));
    const keyDialog = await screen.findByRole("dialog", { name: "DeepSeek API key" });
    await user.type(within(keyDialog).getByLabelText("API key"), "sk-deepseek-test-key");
    await user.click(within(keyDialog).getByRole("button", { name: "Save key" }));

    await waitFor(() => expect(screen.getByText("Saved")).toBeVisible());
    expect(onRecheck).toHaveBeenCalledTimes(1);

    // Remove the saved key -> triggers readiness refresh again.
    await user.click(screen.getByRole("button", { name: "Remove… DeepSeek API key" }));
    const removeDialog = await screen.findByRole("dialog", { name: /Remove DeepSeek’s API key from the keychain/ });
    expect(within(removeDialog).getByText("Deletes the saved key and stops running DeepSeek threads, including named accounts.")).toBeVisible();
    await user.click(within(removeDialog).getByRole("button", { name: "Remove key" }));

    await waitFor(() => expect(onRecheck).toHaveBeenCalledTimes(2));
  });

  it("keeps named deepseek:<slug> accounts alongside built-in DEEPSEEK_API_KEY storage", async () => {
    setEngineHostApi(createEngineHostMock({
      storage: [{ engine_id: "deepseek", name: "DeepSeek", choice: "saved" }],
    }));
    const onAddAccount = vi.fn();
    const user = userEvent.setup();
    const base = baseDeepSeek({ auth: "logged_in" });
    const namedEngine = baseDeepSeek({
      id: "deepseek:work",
      name: "DeepSeek Work",
      instance_of: "deepseek",
      auth: "logged_in",
      account: "work-key",
      endpoint_origin: "https://work.deepseek.example",
    });
    const namedInstance: ProviderInstanceRecord = {
      id: "deepseek:work",
      driver: "deepseek",
      name: "DeepSeek Work",
      base_url: "https://work.deepseek.example",
      enabled: true,
    };

    render(
      <ConnectionsArea
        engine={base}
        engines={[base, namedEngine]}
        instances={[namedInstance]}
        store={{ ...emptyStore, instances: [namedInstance] }}
        limited={false}
        offline={false}
        focusSignInToken={0}
        onRecheck={() => undefined}
        onEditInstance={() => undefined}
        onAddAccount={onAddAccount}
        onAddProvider={() => undefined}
      />,
    );

    expect(await screen.findByText("Saved")).toBeVisible();
    const builtInRow = screen.getByRole("heading", { name: "DeepSeek Harness" }).closest(".pw-account") as HTMLElement;
    expect(builtInRow).not.toBeNull();
    expect(within(builtInRow).getByText("Connected")).toBeVisible();
    expect(screen.getByText("DeepSeek Work · router endpoint")).toBeVisible();
    const editNamed = screen.getByRole("button", { name: "Edit account: DeepSeek Work" });
    expect(editNamed).toHaveTextContent("Edit account");
    expect(editNamed.getAttribute("aria-label")?.startsWith("Edit account")).toBe(true);
    await user.click(screen.getByRole("button", { name: "Named account" }));
    expect(onAddAccount).toHaveBeenCalledExactlyOnceWith("deepseek");
  });

  it.each([
    { auth: "logged_out" },
    { auth: "unknown", start_issue: { kind: "signed_out", message: "Signed out.", at: "2026-12-18T00:00:00Z" } },
  ] as const)("offers DeepSeek recovery without storage when auth is $auth", async (status) => {
    setEngineHostApi(createEngineHostMock({ storage: [] }));
    const onAddAccount = vi.fn();
    const user = userEvent.setup();
    const engine = baseDeepSeek(status);

    render(
      <ConnectionsArea
        engine={engine}
        engines={[engine]}
        instances={[]}
        store={emptyStore}
        limited={false}
        offline={false}
        focusSignInToken={0}
        onRecheck={() => undefined}
        onEditInstance={() => undefined}
        onAddAccount={onAddAccount}
        onAddProvider={() => undefined}
      />,
    );

    expect(await screen.findByText(/API key required/)).toBeVisible();
    expect(screen.getAllByText("Not connected").length).toBeGreaterThan(0);
    expect(screen.getByText(/in your environment/i)).toBeVisible();
    expect(screen.queryByText(/system keychain below/i)).toBeNull();
    expect(screen.queryByText("API key", { selector: ".setting-line-title" })).toBeNull();
    expect(screen.queryByRole("button", { name: "API key" })).toBeNull();
    await user.click(screen.getByRole("button", { name: "Named account" }));
    expect(onAddAccount).toHaveBeenCalledExactlyOnceWith("deepseek");
  });
});
