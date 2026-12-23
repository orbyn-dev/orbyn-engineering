import { act, render, screen, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { createEngineHostMock } from "../../../../mock/engineHost";
import { App } from "../../../app/App";
import type { EngineStatus } from "../../../api/types";
import type { EngineCapabilities } from "../../../generated/EngineCapabilities";
import { parseRoute, SETTINGS_SECTIONS } from "../../../product/state/route";
import { useConnection, watchConnection } from "../../../product/state/connection";
import { useWorkspace } from "../../../product/state/workspace";
import { installMockFetch } from "../../../test-support";
import { auditA11y } from "../../crew/shared/a11yAudit.test-support";
import { setEngineHostApi } from "../../enginehost";
import { SettingsPage } from "../SettingsPage";
import { ConnectionStatusBlock } from "../maintenance/ConnectionStatusBlock";
import ConnectionsPreview from "./ConnectionsPreview";
import { connectionsPreviewRoute } from "./previews";

const TEST_CAPABILITIES: EngineCapabilities = {
  streaming: true,
  approvals: true,
  resume: true,
  mcp: true,
  sandbox: true,
  managed: true,
  skill_delivery: [],
  goal_control: false,
  decline_feedback: false,
  permission_modes: ["supervised"],
  background_tasks: false,
  stop_task: false,
  steer: false,
  fork: false,
  revert: false,
};

const makeEngine = (patch: Partial<EngineStatus>): EngineStatus => ({
  id: "claude",
  name: "Claude Code",
  tier: "native",
  capabilities: TEST_CAPABILITIES,
  installed: true,
  path: "/opt/homebrew/bin/claude",
  version: "2.1.318",
  auth: "logged_in",
  installer: "homebrew",
  latest: null,
  support: "tested",
  update_command: null,
  manual_hint: null,
  sign_in_command: null,
  updating: false,
  problem: null,
  ...patch,
});

beforeEach(() => {
  installMockFetch();
  window.location.hash = "";
  useConnection.setState({ offline: false, serviceDown: false, restarting: false, remote: false });
  useWorkspace.setState({ engines: { data: null, error: null, loading: false } });
  setEngineHostApi(null);
});

afterEach(() => {
  setEngineHostApi(null);
  vi.unstubAllGlobals();
  vi.restoreAllMocks();
  vi.stubGlobal("__ORBYN_PREVIEWS__", true);
  useConnection.setState({ offline: false, serviceDown: false, restarting: false, remote: false });
});

describe("Settings › Connections retirement and redirect to Maintenance", () => {
  it("retires connections from SETTINGS_SECTIONS and redirects #/settings/connections to maintenance", () => {
    expect(SETTINGS_SECTIONS).not.toContain("connections");
    expect(parseRoute("#/settings/connections")).toEqual({ name: "settings", section: "maintenance" });
  });

  it("renders ConnectionStatusBlock inside System & Shortcuts › Service & diagnostics with a single h1 and passes structural a11y", async () => {
    const user = userEvent.setup();
    window.location.hash = "#/settings/connections";
    const { container } = render(<SettingsPage section="maintenance" onClose={() => undefined} />);
    expect(await screen.findByRole("link", { name: "System & Shortcuts" })).toHaveAttribute("aria-current", "page");
    expect(screen.getByRole("heading", { level: 1, name: "System & Shortcuts" })).toBeInTheDocument();
    expect(window.location.hash).toBe("#/settings/maintenance");
    await user.click(screen.getByRole("button", { name: "Service & diagnostics" }));
    expect(await screen.findByText("Device network")).toBeVisible();
    expect(screen.getByText("Orbyn service", { selector: ".setting-line-title" })).toBeVisible();
    await act(async () => {
      await Promise.resolve();
      await Promise.resolve();
      await Promise.resolve();
    });
    expect(auditA11y(container)).toEqual([]);
  });
});

describe("ConnectionStatusBlock live status mapping", () => {
  it("maps Device network and Orbyn service across Connected, service-down Unavailable, and offline Disconnected", async () => {
    const user = userEvent.setup();
    const probe = vi.fn().mockResolvedValue({});
    const stopWatch = watchConnection(probe);

    try {
      const { rerender } = render(<ConnectionStatusBlock />);
      const deviceRow = screen.getByText("Device network").closest(".setting-line") as HTMLElement;
      const serviceRow = screen.getByText("Orbyn service").closest(".setting-line") as HTMLElement;

      expect(within(deviceRow).getByText("Connected")).toBeVisible();
      expect(within(serviceRow).getByText("Connected")).toBeVisible();
      expect(within(serviceRow).getByText("Reachable on this computer.")).toBeVisible();

      act(() => {
        useConnection.setState({ offline: false, serviceDown: true, restarting: false });
      });
      rerender(<ConnectionStatusBlock />);
      expect(within(deviceRow).getByText("Connected")).toBeVisible();
      expect(within(serviceRow).getByText("Unavailable")).toBeVisible();
      expect(within(serviceRow).getByText("Can’t reach the Orbyn service.")).toBeVisible();

      await user.click(within(serviceRow).getByRole("button", { name: "Check again" }));
      expect(probe).toHaveBeenCalledTimes(1);

      act(() => {
        useConnection.setState({ offline: true, serviceDown: false });
      });
      rerender(<ConnectionStatusBlock />);
      expect(within(deviceRow).getByText("Disconnected")).toBeVisible();
      expect(within(deviceRow).getByText("Offline — messages queue and send when you’re back")).toBeVisible();
      expect(within(serviceRow).getByText("Disconnected")).toBeVisible();
    } finally {
      stopWatch();
    }
  });

  it("maps navigator.onLine === false to Disconnected even before store event fires", () => {
    vi.spyOn(navigator, "onLine", "get").mockReturnValue(false);
    render(<ConnectionStatusBlock />);
    const deviceRow = screen.getByText("Device network").closest(".setting-line") as HTMLElement;
    expect(within(deviceRow).getByText("Disconnected")).toBeVisible();
    expect(within(deviceRow).getByText("Offline — messages queue and send when you’re back")).toBeVisible();
  });

  it("lists engine hosts and installed providers with Connected/Disconnected/Unavailable pills and zero credentials", async () => {
    setEngineHostApi(createEngineHostMock());
    useWorkspace.setState({
      engines: {
        data: [
          makeEngine({
            id: "claude",
            name: "Claude Code",
            tier: "native",
            version: "2.1.318",
            auth: "logged_in",
            inherited_credentials: ["ANTHROPIC_API_KEY", "SECRET_TOKEN_XYZ"],
            endpoint_origin: "https://internal.proxy.example",
          }),
          makeEngine({
            id: "goose",
            name: "Goose",
            tier: "acp",
            version: "1.4.0",
            auth: "logged_out",
          }),
          makeEngine({
            id: "codex",
            name: "Codex",
            tier: "native",
            installed: false,
            version: null,
            auth: "unknown",
            problem: "Program not found on this computer",
          }),
        ],
        error: null,
        loading: false,
      },
    });

    const user = userEvent.setup();
    const { container } = render(<ConnectionStatusBlock />);
    await user.click(screen.getByText("Provider & host details"));

    const hostsTable = await screen.findByRole("table", { name: "Engine hosts" });
    const hostRow = (name: string) => within(hostsTable).getByText(name, { selector: ".conn-row-title" }).closest("[role=row]") as HTMLElement;
    expect(within(hostRow("Cursor")).getByText("Connected")).toBeVisible();
    expect(within(hostRow("Muse")).getByText("Disconnected")).toBeVisible();
    expect(within(hostRow("Codex")).getByText("Unavailable")).toBeVisible();
    expect(within(hostRow("ACP agents")).getByText("Unavailable")).toBeVisible();
    expect(within(hostRow("Pi")).getByText("Unavailable")).toBeVisible();

    const providersTable = screen.getByRole("table", { name: "Installed providers" });
    const providerRow = (name: string) => within(providersTable).getByText(name, { selector: ".conn-row-title" }).closest("[role=row]") as HTMLElement;
    expect(within(providerRow("Claude Code")).getByText("Connected")).toBeVisible();
    expect(within(providerRow("Goose")).getByText("Disconnected")).toBeVisible();
    expect(within(providerRow("Codex")).getByText("Unavailable")).toBeVisible();

    expect(container.textContent).not.toContain("ANTHROPIC_API_KEY");
    expect(container.textContent).not.toContain("SECRET_TOKEN_XYZ");
    expect(container.textContent).not.toContain("internal.proxy.example");
    expect(container.textContent).not.toContain("Starts with the first thread that uses it.");
  });
});

describe("ConnectionStatusBlock hides Compare toggle on live Settings", () => {
  it("does not expose the dev Compare toggle or MacBook Pro sample rows on live Settings, while preview renders conn-compare cleanly", async () => {
    const { container, unmount } = render(<ConnectionStatusBlock />);

    const lead = await screen.findByText(/Read-only local connection status. Credentials stay hidden./);
    expect(lead).toHaveTextContent("Read-only local connection status. Credentials stay hidden. Manage MCP & Connectors in Plugins.");
    expect(within(lead).getByRole("link", { name: "MCP & Connectors in Plugins" })).toHaveAttribute("href", "#/plugins/mcp");
    expect(screen.queryByRole("radio", { name: "Definitions" })).toBeNull();
    expect(screen.queryByRole("radio", { name: "Compare" })).toBeNull();
    expect(screen.queryByText("MacBook Pro is offline")).toBeNull();
    expect(auditA11y(container)).toEqual([]);
    unmount();

    const preview = render(<ConnectionsPreview frame="conn-compare" />);
    expect(screen.getByRole("heading", { level: 2, name: "Connection states" })).toBeVisible();

    const card = (heading: string) => screen.getByRole("heading", { level: 3, name: heading }).closest("article") as HTMLElement;

    const offlineCard = card("Offline");
    expect(offlineCard).toHaveAttribute("data-tone", "neutral");
    expect(offlineCard).toHaveTextContent("You’re offline. Messages queue and send when you’re back.");
    expect(within(offlineCard).queryByRole("button")).toBeNull();

    const serviceCard = card("Orbyn service unreachable");
    expect(serviceCard).toHaveAttribute("data-tone", "danger");
    expect(serviceCard).toHaveTextContent("Can’t reach the Orbyn service.");
    expect(within(serviceCard).getByRole("button", { name: "Check again" })).toBeVisible();

    const oneServiceCard = card("One service unreachable");
    expect(oneServiceCard).toHaveAttribute("data-tone", "danger");
    expect(oneServiceCard).toHaveTextContent("Can’t reach GitHub.");
    expect(within(oneServiceCard).getByRole("button", { name: "Retry" })).toBeVisible();

    const pairedCard = card("Paired machine");
    expect(pairedCard).toHaveAttribute("data-tone", "neutral");
    expect(pairedCard).toHaveTextContent("MacBook Pro is offline");
    expect(within(pairedCard).queryByRole("button")).toBeNull();

    const matrix = screen.getByRole("table", { name: "Local vs hosted engines" });
    expect(within(matrix).getByRole("columnheader", { name: "Local engine" })).toBeVisible();
    expect(within(matrix).getByRole("columnheader", { name: "Hosted engine" })).toBeVisible();

    expect(auditA11y(preview.container)).toEqual([]);
  });
});

describe("Connections dev-only preview frames (conn-defs, conn-compare)", () => {
  it("recognizes #/preview/connections/* and #/preview/settings/* only when __ORBYN_PREVIEWS__ is true", () => {
    expect(connectionsPreviewRoute("#/preview/connections/conn-defs")).toBe("conn-defs");
    expect(connectionsPreviewRoute("#/preview/connections/conn-compare")).toBe("conn-compare");
    expect(connectionsPreviewRoute("#/preview/settings/conn-defs")).toBe("conn-defs");
    expect(connectionsPreviewRoute("#/preview/settings/conn-compare")).toBe("conn-compare");
    expect(connectionsPreviewRoute("#/preview/connections/other")).toBeNull();

    vi.stubGlobal("__ORBYN_PREVIEWS__", false);
    expect(connectionsPreviewRoute("#/preview/connections/conn-defs")).toBeNull();
    expect(connectionsPreviewRoute("#/preview/connections/conn-compare")).toBeNull();
  });

  it.each(["conn-defs", "conn-compare"] as const)(
    "renders %s preview frame on sample data without network fetches and passes a11y",
    async (frame) => {
      const fetchSpy = vi.fn();
      vi.stubGlobal("fetch", fetchSpy);
      const { container } = render(<ConnectionsPreview frame={frame} />);
      expect(screen.getByRole("heading", { level: 1, name: "Connections" })).toBeVisible();
      expect(screen.getByText("Sample data")).toBeVisible();
      if (frame === "conn-defs") {
        expect(screen.getAllByText("Connected").length).toBeGreaterThan(0);
        expect(screen.getAllByText("Disconnected").length).toBeGreaterThan(0);
        expect(screen.getAllByText("Unavailable").length).toBeGreaterThan(0);
      } else {
        expect(screen.getByText("You’re offline. Messages queue and send when you’re back.")).toBeVisible();
        expect(screen.getByText("Can’t reach the Orbyn service.")).toBeVisible();
        expect(screen.getByText("Can’t reach GitHub.")).toBeVisible();
        expect(screen.getByText("MacBook Pro is offline")).toBeVisible();
      }
      expect(fetchSpy).not.toHaveBeenCalled();
      expect(auditA11y(container)).toEqual([]);
    },
  );

  it("mounts ConnectionsPreview through App at #/preview/connections/conn-defs without fetching", async () => {
    const fetchSpy = vi.fn();
    vi.stubGlobal("fetch", fetchSpy);
    window.location.hash = "#/preview/connections/conn-defs";
    const { container } = render(<App />);
    expect(await screen.findByRole("heading", { level: 1, name: "Connections" })).toBeVisible();
    expect(fetchSpy).not.toHaveBeenCalled();
    expect(auditA11y(container)).toEqual([]);
  });

  it("opens the provider & host details disclosure when reveal-setting bubbles from a child heading", () => {
    const { container } = render(<ConnectionStatusBlock />);
    const details = container.querySelector<HTMLDetailsElement>("details.conn-disclosure");
    expect(details).not.toBeNull();
    expect(details?.open).toBe(false);
    const heading = container.querySelector("#maintenance-engine-hosts");
    expect(heading).not.toBeNull();
    act(() => {
      heading?.dispatchEvent(new Event("reveal-setting", { bubbles: true }));
    });
    expect(details?.open).toBe(true);
  });
});
