import { render, screen, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { engines as fixtureEngines } from "../../../../mock/fixtures";
import { ApiFailure } from "../../../api/client";
import type { EngineStatus } from "../../../api/types";
import type { AccountView } from "../../../generated/AccountView";
import { forgetKept } from "../../../lib/keptData";
import { useWorkspace } from "../../../product/state/workspace";
import { installMockFetch } from "../../../test-support";
import { accountApi } from "../../account/api";
import { setEngineHostApi, type EngineHostApi, type HostRow } from "../../enginehost";
import { setIssuesApi } from "../../issues/api";
import type { IssuesApi, TrackerRow } from "../../issues/contract";
import { PluginsPage } from "../PluginsPage";
import { resetPluginsStore } from "../state/pluginsStore";
import { ConnectorsStatusCard } from "./ConnectorsStatusCard";

const baseEngine = (over: Partial<EngineStatus>): EngineStatus => ({ ...fixtureEngines[0]!, ...over });
const accountView = (over: Partial<AccountView> = {}): AccountView => ({
  available: false, invite_required: false, platform: "macos", needs_second_factor: false,
  connect: "connected", ended_notice: false, deletion_scheduled: false,
  sync: { kind: "online", waiting: 0, not_synced: 0, conflicts: 0 }, ...over,
});
const stubTrackers = (fn: () => Promise<TrackerRow[] | null>) => setIssuesApi({ trackers: fn } as unknown as IssuesApi);
const stubHosts = (fn: () => Promise<HostRow[] | null>) => setEngineHostApi({ hosts: fn } as unknown as EngineHostApi);

describe("UX-150: ConnectorsStatusCard", () => {
  beforeEach(() => {
    forgetKept();
    resetPluginsStore();
    useWorkspace.setState(useWorkspace.getInitialState(), true);
    installMockFetch();
  });

  afterEach(() => {
    setIssuesApi(null);
    setEngineHostApi(null);
    forgetKept();
    resetPluginsStore();
    vi.restoreAllMocks();
  });

  it("renders trackers, masked provider auth, distinct host states, stale engine alert, Refresh reload, and hides unavailable Orbyn account", async () => {
    const user = userEvent.setup();
    const trackersSpy = vi.fn(async (): Promise<TrackerRow[] | null> => [
      { tracker: "github", connected: true, scope: "orbyn-dev/orbyn-engineering" },
      { tracker: "gitlab", connected: false, host: "gitlab.example.com", detail: "Token expired" },
    ]);
    const hostsSpy = vi.fn(async (): Promise<HostRow[] | null> => [
      { id: "claude", name: "Claude Code", state: "running", can_retry: false },
      { id: "codex", name: "Codex", state: "stopped", can_retry: false },
      { id: "gemini", name: "Gemini", state: "crashed", can_retry: true },
      { id: "cursor", name: "Cursor", state: "not_started", can_retry: false },
    ]);
    stubTrackers(trackersSpy);
    stubHosts(hostsSpy);
    const accountSpy = vi.spyOn(accountApi, "view").mockResolvedValue(
      accountView({ available: false, session: { email: "hidden@example.com", device_name: "Mac" } }),
    );
    const refreshEngines = vi.fn(async () => undefined);
    useWorkspace.setState({
      refreshEngines,
      engines: {
        data: [
          baseEngine({ id: "claude", name: "Claude Code", installed: true, auth: "logged_in", account: "alice@example.com" }),
          baseEngine({ id: "codex", name: "Codex", installed: true, auth: "logged_out", account: undefined }),
          baseEngine({ id: "gemini", name: "Gemini", installed: true, auth: "unknown", account: undefined }),
          baseEngine({ id: "cursor", name: "Cursor", installed: false, auth: "logged_out", account: undefined }),
        ],
        loading: false,
        error: new ApiFailure("stale", "Engine refresh failed", 503),
      },
    });

    render(<ConnectorsStatusCard />);
    const card = screen.getByRole("region", { name: "Host and account status" });
    expect(within(card).getByRole("link", { name: "Settings → Forges" })).toHaveAttribute("href", "#/settings/providers?tab=forges");
    expect(within(card).getByRole("link", { name: "Settings → Providers" })).toHaveAttribute("href", "#/settings/providers");
    expect(await within(card).findByText("GitHub")).toBeVisible();
    for (const text of [
      "orbyn-dev/orbyn-engineering", "Connected", "gitlab.example.com", "Token expired", "Disconnected",
      "a***@example.com", "Signed in", "Host running", "Signed out", "Host stopped", "Unknown", "Host error", "Not installed", "Host not started",
    ]) expect(within(card).getByText(text)).toBeVisible();
    expect(within(card).getByRole("alert")).toHaveTextContent("Engine refresh failed");
    expect(within(card).queryByText("alice@example.com")).toBeNull();
    expect(within(card).queryByText("Orbyn account")).toBeNull();

    await user.click(within(card).getByRole("button", { name: "Refresh" }));
    expect(trackersSpy.mock.calls.length).toBeGreaterThanOrEqual(2);
    expect(hostsSpy.mock.calls.length).toBeGreaterThanOrEqual(2);
    expect(refreshEngines).toHaveBeenCalled();
    expect(accountSpy.mock.calls.length).toBeGreaterThanOrEqual(2);
  });

  it("handles 404 trackers, error+retry, syncing/2FA/approval states, and stale account refresh errors", async () => {
    const user = userEvent.setup();
    let failOnce = true;
    stubTrackers(async () => {
      if (failOnce) { failOnce = false; throw new ApiFailure("unavailable", "Tracker service unreachable", 503); }
      return null;
    });
    stubHosts(async () => null);
    vi.spyOn(accountApi, "view")
      .mockResolvedValueOnce(accountView({ available: true, session: { email: "dev@orbyn.ai", device_name: "Studio Mac" }, sync: { kind: "online", waiting: 2, not_synced: 0, conflicts: 0 } }))
      .mockRejectedValueOnce(new ApiFailure("offline", "Account refresh failed", 503))
      .mockResolvedValueOnce(accountView({ available: true, needs_second_factor: true }))
      .mockResolvedValueOnce(accountView({ available: true, approval: { state: "waiting", expires_in_secs: 300 } }));
    useWorkspace.setState({ engines: { data: [], loading: false, error: null } });

    render(<ConnectorsStatusCard />);
    const card = screen.getByRole("region", { name: "Host and account status" });
    const alert = await within(card).findByRole("alert");
    expect(alert).toHaveTextContent("Tracker service unreachable");
    await user.click(within(alert).getByRole("button", { name: "Retry" }));
    expect(await within(card).findByText("Issue tracker status is not available on this service.")).toBeVisible();
    expect(within(card).getByText("No provider accounts reported yet.")).toBeVisible();
    expect((await within(card).findByText("Syncing…")).closest("[data-tone]")).toHaveAttribute("data-tone", "waiting");

    await user.click(within(card).getByRole("button", { name: "Refresh" }));
    const acctAlert = await within(card).findByRole("alert");
    expect(acctAlert).toHaveTextContent("Account refresh failed");
    await user.click(within(acctAlert).getByRole("button", { name: "Retry" }));
    expect(await within(card).findByText("2FA needed")).toBeVisible();
    await user.click(within(card).getByRole("button", { name: "Refresh" }));
    expect(await within(card).findByText("Approval needed")).toBeVisible();
  });

  it("never derives Connected from plugin.enabled=true on ConnectorsPluginsPage", async () => {
    stubTrackers(async () => [{ tracker: "linear", connected: false, detail: "Not signed in" }]);
    stubHosts(async () => null);
    vi.spyOn(accountApi, "view").mockResolvedValue(accountView({ available: true, session: undefined }));
    useWorkspace.setState({ engines: { data: [baseEngine({ id: "claude", name: "Claude Code", installed: true, auth: "logged_out" })], loading: false, error: null } });

    render(<PluginsPage plugin="connectors" />);
    const statusCard = await screen.findByRole("region", { name: "Host and account status" });
    expect(await within(statusCard).findByText("Disconnected")).toBeVisible();
    expect(within(statusCard).queryByText("Connected")).toBeNull();
    expect(within(statusCard).getByText("Host status unavailable")).toBeVisible();
    expect(within(screen.getByRole("region", { name: "Installed connectors" })).getByRole("switch", { name: "Enable Linear" })).toBeChecked();
  });
});
