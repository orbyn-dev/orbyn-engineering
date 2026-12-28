import { render, screen, waitFor, within } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { EngineStatus } from "../../../../../api/types";
import { installMockFetch } from "../../../../../test-support";
import { ConnectionsArea } from "../areas/providerConnectionsArea";
import type { ProviderInstanceRecord } from "../../providerInstanceData";
import type { InstanceStore } from "../../ProviderInstances";

const opencodeEngine = (over: Partial<EngineStatus> = {}): EngineStatus => ({
  id: "opencode", name: "OpenCode", tier: "acp", installed: true, path: "/opt/homebrew/bin/opencode",
  version: "2.2.5", latest: null, auth: "logged_in", account: "w•••@acme.example.com",
  installer: "self_managed", support: "tested", problem: null, update_command: null,
  sign_in_command: null, manual_hint: null, updating: false,
  capabilities: {
    streaming: true, approvals: true, resume: true, mcp: true, sandbox: false, managed: true,
    skill_delivery: [], goal_control: false, decline_feedback: false, permission_modes: [],
    background_tasks: false, stop_task: true, steer: false, fork: false, revert: false,
  },
  ...over,
});

const emptyStore: InstanceStore = {
  raw: [], instances: [], disabled: false, error: null, conflict: false, reload: () => undefined, save: async () => null,
};

const noop = () => undefined;

describe("UX-548: Settings -> Providers -> OpenCode Connections", () => {
  beforeEach(() => { installMockFetch(); });
  afterEach(() => { vi.restoreAllMocks(); });

  it("shows honest connection mode, origin-masked URL, formatted auth method, and non-inferred organization/harness interface", async () => {
    const base = opencodeEngine({ endpoint_origin: "not-a-url/secret?k=1" });
    const work = opencodeEngine({ id: "oc_work", name: "OpenCode · Work", instance_of: "opencode", account: "a•••@corp.example.com" });
    const local = opencodeEngine({ id: "oc_local", name: "OpenCode · Local", instance_of: "opencode", account: "p•••@personal.example.com" });
    const ent = opencodeEngine({ id: "oc_ent", name: "OpenCode · Ent", instance_of: "opencode", endpoint_origin: "https://wrong.fallback.example" });
    const custom = opencodeEngine({ id: "oc_sso", name: "OpenCode · SSO", instance_of: "opencode", account: undefined });
    const instances: ProviderInstanceRecord[] = [
      { id: "oc_work", driver: "opencode", name: "Work", enabled: true, server_url: "https://user:pass@oc.corp.internal:4096/v1/chat?token=secret#frag", auth_method: "api_key" },
      { id: "oc_local", driver: "opencode", name: "Local", enabled: true, auth_method: "oauth" },
      { id: "oc_ent", driver: "opencode", name: "Ent", enabled: true, server_url: "bad url?secret=leak", auth_method: "enterprise" },
      { id: "oc_sso", driver: "opencode", name: "SSO", enabled: true, auth_method: "oidc_custom" },
    ];

    render(
      <ConnectionsArea engine={base} engines={[base, work, local, ent, custom]} instances={instances} store={emptyStore}
        limited={false} offline={false} focusSignInToken={0} onRecheck={noop} onEditInstance={noop} onAddAccount={noop} onAddProvider={noop} />,
    );

    expect(screen.getByText("Local OpenCode · External OpenCode server")).toBeVisible();
    expect(screen.getByText("Custom endpoint")).toBeVisible();
    expect(document.body.textContent).not.toContain("not-a-url");

    const workCard = screen.getByRole("heading", { name: "Work · External OpenCode server" }).closest(".pw-account") as HTMLElement;
    expect(within(workCard).getByText("External OpenCode server · https://oc.corp.internal:4096")).toBeVisible();
    expect(workCard.textContent).not.toMatch(/user|pass|\/v1\/chat|secret/);
    expect(within(workCard).getByText("API key")).toBeVisible();
    expect(within(workCard).getByText("Not reported by OpenCode")).toBeVisible();
    expect(within(workCard).getByText("Harness interface")).toBeVisible();
    expect(within(workCard).getByText("ACP")).toBeVisible();

    const localCard = screen.getByRole("heading", { name: "Local · Local OpenCode" }).closest(".pw-account") as HTMLElement;
    expect(within(localCard).getByText("Local OpenCode")).toBeVisible();
    expect(localCard.textContent).not.toMatch(/OpenCode server|compatible endpoint/);
    expect(within(localCard).getByText("OAuth")).toBeVisible();
    expect(within(localCard).getByText("Not reported by OpenCode")).toBeVisible();

    const entCard = screen.getByRole("heading", { name: "Ent · External OpenCode server" }).closest(".pw-account") as HTMLElement;
    expect(within(entCard).getByText("External OpenCode server")).toBeVisible();
    expect(entCard.textContent).not.toMatch(/leak|wrong\.fallback/);
    expect(within(entCard).getByText("Enterprise")).toBeVisible();

    const ssoCard = screen.getByRole("heading", { name: "SSO · Local OpenCode" }).closest(".pw-account") as HTMLElement;
    expect(within(ssoCard).getByText("oidc_custom")).toBeVisible();
    await waitFor(() => expect(screen.queryByText("Checking keychain…")).toBeNull());
  });

  it("renders unnamed local OpenCode account honestly with Local OpenCode backend and Not reported auth method", () => {
    const base = opencodeEngine({ account: "u•••@example.com" });
    render(
      <ConnectionsArea engine={base} engines={[base]} instances={[]} store={emptyStore}
        limited={false} offline={false} focusSignInToken={0} onRecheck={noop} onEditInstance={noop} onAddAccount={noop} onAddProvider={noop} />,
    );

    expect(screen.getAllByText("Local OpenCode").length).toBeGreaterThanOrEqual(2);
    expect(screen.queryByText("OpenCode server")).toBeNull();
    expect(screen.getByText("Signed in as u•••@example.com")).toBeVisible();
    expect(screen.getByText("Not reported")).toBeVisible();
    expect(screen.getByText("Not reported by OpenCode")).toBeVisible();
    expect(screen.getByText("Harness interface")).toBeVisible();
  });
});
