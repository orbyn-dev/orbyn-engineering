import { act, render, screen, waitFor, within } from "@testing-library/react";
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
    await user.click(within(alert).getByRole("button", { name: "Retry issue trackers" }));
    expect(await within(card).findByText("Issue tracker status is not available on this service.")).toBeVisible();
    expect(within(card).getByText("No provider accounts reported yet.")).toBeVisible();
    expect((await within(card).findByText("Syncing…")).closest("[data-tone]")).toHaveAttribute("data-tone", "waiting");

    await user.click(within(card).getByRole("button", { name: "Refresh" }));
    const acctAlert = await within(card).findByRole("alert");
    expect(acctAlert).toHaveTextContent("Account refresh failed");
    await user.click(within(acctAlert).getByRole("button", { name: "Retry Orbyn account" }));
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

describe("UX-570: ConnectorsStatusCard retry accessible names and focus restoration", () => {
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

  it("gives each alert Retry button a distinct contextual accessible name matching its section", async () => {
    stubTrackers(async () => { throw new ApiFailure("unavailable", "Tracker status down", 503); });
    stubHosts(async () => null);
    vi.spyOn(accountApi, "view")
      .mockResolvedValueOnce(accountView({ available: true, session: undefined }))
      .mockRejectedValueOnce(new ApiFailure("offline", "Account down", 503));
    useWorkspace.setState({
      refreshEngines: vi.fn(async () => undefined),
      engines: { data: [], loading: false, error: new ApiFailure("stale", "Engine status down", 503) },
    });

    const user = userEvent.setup();
    render(<ConnectorsStatusCard />);
    const card = screen.getByRole("region", { name: "Host and account status" });

    const trackersRetry = await within(card).findByRole("button", { name: "Retry issue trackers" });
    const enginesRetry = within(card).getByRole("button", { name: "Retry provider accounts & engine hosts" });
    expect(trackersRetry).toHaveTextContent("Retry");
    expect(enginesRetry).toHaveTextContent("Retry");

    await user.click(within(card).getByRole("button", { name: "Refresh" }));
    const accountRetry = await within(card).findByRole("button", { name: "Retry Orbyn account" });
    expect(accountRetry).toHaveTextContent("Retry");
    expect(within(card).getAllByRole("button", { name: /^Retry / })).toHaveLength(3);
  });

  it("restores focus cleanly on keyboard retry for simultaneous and individual recoveries without dropping to body", async () => {
    const user = userEvent.setup();
    let failTrackers = true;
    stubTrackers(async () => {
      if (failTrackers) { failTrackers = false; throw new ApiFailure("unavailable", "Tracker error", 503); }
      return [{ tracker: "github", connected: true }];
    });
    stubHosts(async () => null);
    vi.spyOn(accountApi, "view").mockResolvedValue(accountView({ available: false }));
    const refreshEngines = vi.fn(async () => {
      useWorkspace.setState({
        engines: {
          data: [baseEngine({ id: "claude", name: "Claude Code", installed: true, auth: "logged_in" })],
          loading: false,
          error: null,
        },
      });
    });
    useWorkspace.setState({
      refreshEngines,
      engines: { data: null, loading: false, error: new ApiFailure("stale", "Engine error", 503) },
    });

    render(<ConnectorsStatusCard />);
    const card = screen.getByRole("region", { name: "Host and account status" });
    const trackersRetry = await within(card).findByRole("button", { name: "Retry issue trackers" });
    const enginesRetry = within(card).getByRole("button", { name: "Retry provider accounts & engine hosts" });

    // Activate tracker retry via keyboard while engine alert remains visible.
    trackersRetry.focus();
    await user.keyboard("{Enter}");
    await waitFor(() => expect(within(card).queryByRole("button", { name: "Retry issue trackers" })).toBeNull());
    expect(within(card).getByRole("heading", { name: "Issue trackers" })).toHaveFocus();
    expect(document.activeElement).not.toBe(document.body);

    // Next Tab from the recovered section heading reaches the remaining engine retry button.
    await user.tab();
    expect(enginesRetry).toHaveFocus();

    // Activate engine retry via keyboard and recover.
    await user.keyboard("{Enter}");
    await waitFor(() => expect(within(card).queryByRole("button", { name: "Retry provider accounts & engine hosts" })).toBeNull());
    expect(within(card).getByRole("heading", { name: "Provider accounts & engine hosts" })).toHaveFocus();
    expect(document.activeElement).not.toBe(document.body);
  });

  it("keeps focus on Retry across repeated failures (delayed & loading-toggle) and restores on eventual recovery", async () => {
    const user = userEvent.setup();
    const trackerCalls: Array<{ resolve: (rows: TrackerRow[]) => void; reject: (err: unknown) => void }> = [];
    stubTrackers(() => new Promise<TrackerRow[] | null>((resolve, reject) => {
      trackerCalls.push({ resolve, reject });
    }));
    stubHosts(async () => null);
    vi.spyOn(accountApi, "view").mockResolvedValue(accountView({ available: false }));

    const engineCalls: Array<() => void> = [];
    const refreshEngines = vi.fn(() => new Promise<void>((resolve) => {
      useWorkspace.setState((state) => ({ engines: { ...state.engines, loading: true, error: null } }));
      engineCalls.push(() => resolve());
    }));
    useWorkspace.setState({
      refreshEngines,
      engines: { data: null, loading: false, error: new ApiFailure("stale", "Engine failed 1", 503) },
    });

    render(<ConnectorsStatusCard />);
    const card = screen.getByRole("region", { name: "Host and account status" });
    await act(async () => {
      trackerCalls.shift()!.reject(new ApiFailure("unavailable", "Tracker failed 1", 503));
    });

    const trackersRetry = await within(card).findByRole("button", { name: "Retry issue trackers" });
    trackersRetry.focus();
    await user.keyboard("{Enter}");
    expect(trackersRetry).toHaveFocus();

    // Delayed second failure keeps focus on the tracker Retry button.
    await act(async () => {
      trackerCalls.shift()!.reject(new ApiFailure("unavailable", "Tracker failed 2", 503));
    });
    expect(await within(card).findByText("Tracker failed 2")).toBeVisible();
    expect(within(card).getByRole("button", { name: "Retry issue trackers" })).toHaveFocus();

    // Next attempt succeeds -> moves focus to Issue trackers heading.
    await user.keyboard("{Enter}");
    await act(async () => {
      trackerCalls.shift()!.resolve([{ tracker: "linear", connected: true }]);
    });
    await waitFor(() => expect(within(card).queryByRole("button", { name: "Retry issue trackers" })).toBeNull());
    expect(within(card).getByRole("heading", { name: "Issue trackers" })).toHaveFocus();

    // Engine retry where loading temporarily hides the alert and fails again restores focus back to Retry.
    const enginesRetry = within(card).getByRole("button", { name: "Retry provider accounts & engine hosts" });
    enginesRetry.focus();
    await user.keyboard("{Enter}");
    await act(async () => {
      useWorkspace.setState({
        engines: { data: null, loading: false, error: new ApiFailure("stale", "Engine failed 2", 503) },
      });
      engineCalls.shift()?.();
    });
    const enginesRetryAfterFail = await within(card).findByRole("button", { name: "Retry provider accounts & engine hosts" });
    expect(enginesRetryAfterFail).toHaveFocus();

    // Next engine retry succeeds -> moves focus to Provider accounts & engine hosts heading.
    await user.keyboard("{Enter}");
    await act(async () => {
      useWorkspace.setState({
        engines: { data: [], loading: false, error: null },
      });
      engineCalls.shift()?.();
    });
    await waitFor(() => expect(within(card).queryByRole("button", { name: "Retry provider accounts & engine hosts" })).toBeNull());
    expect(within(card).getByRole("heading", { name: "Provider accounts & engine hosts" })).toHaveFocus();
  });

  it("does not steal focus when the user moves focus elsewhere while a retry request is in flight", async () => {
    const user = userEvent.setup();
    const trackerQueue: Array<{ resolve: (rows: TrackerRow[]) => void; reject: (err: unknown) => void }> = [];
    stubTrackers(() => new Promise<TrackerRow[] | null>((resolve, reject) => {
      trackerQueue.push({ resolve, reject });
    }));
    stubHosts(async () => null);
    vi.spyOn(accountApi, "view").mockResolvedValue(accountView({ available: false }));

    const engineResolvers: Array<() => void> = [];
    const refreshEngines = vi.fn(() => new Promise<void>((resolve) => {
      useWorkspace.setState((state) => ({ engines: { ...state.engines, loading: true } }));
      engineResolvers.push(() => {
        useWorkspace.setState({ engines: { data: [], loading: false, error: null } });
        resolve();
      });
    }));
    useWorkspace.setState({
      refreshEngines,
      engines: { data: null, loading: false, error: new ApiFailure("stale", "Engine error", 503) },
    });

    render(<ConnectorsStatusCard />);
    const card = screen.getByRole("region", { name: "Host and account status" });
    await act(async () => {
      trackerQueue.shift()!.reject(new ApiFailure("unavailable", "Tracker error", 503));
    });

    // Activate tracker retry, then intentionally move focus to the engine retry button and activate it too.
    const trackersRetry = await within(card).findByRole("button", { name: "Retry issue trackers" });
    const enginesRetry = within(card).getByRole("button", { name: "Retry provider accounts & engine hosts" });
    trackersRetry.focus();
    await user.keyboard("{Enter}");
    enginesRetry.focus();
    expect(enginesRetry).toHaveFocus();

    // Delayed tracker recovery completes while focus is on enginesRetry -> must NOT steal focus.
    await act(async () => {
      trackerQueue.shift()!.resolve([{ tracker: "github", connected: true }]);
    });
    await waitFor(() => expect(within(card).queryByRole("button", { name: "Retry issue trackers" })).toBeNull());
    expect(enginesRetry).toHaveFocus();

    // Now activate engine retry, then intentionally move focus to Refresh during loading.
    await user.keyboard("{Enter}");
    const refreshBtn = within(card).getByRole("button", { name: "Refresh" });
    refreshBtn.focus();
    await act(async () => {
      engineResolvers.shift()?.();
    });
    await waitFor(() => expect(within(card).queryByRole("button", { name: "Retry provider accounts & engine hosts" })).toBeNull());
    expect(refreshBtn).toHaveFocus();
  });

  it("hands focus to the last-activated section across overlapping retries and clears pending retry focus on Refresh", async () => {
    const user = userEvent.setup();
    const trackerQueue: Array<{ resolve: (rows: TrackerRow[]) => void; reject: (err: unknown) => void }> = [];
    stubTrackers(() => new Promise<TrackerRow[] | null>((resolve, reject) => {
      trackerQueue.push({ resolve, reject });
    }));
    stubHosts(async () => null);
    vi.spyOn(accountApi, "view").mockResolvedValue(accountView({ available: false }));

    const engineResolvers: Array<() => void> = [];
    const refreshEngines = vi.fn(() => new Promise<void>((resolve) => {
      useWorkspace.setState((state) => ({ engines: { ...state.engines, loading: true } }));
      engineResolvers.push(() => {
        useWorkspace.setState({ engines: { data: [], loading: false, error: null } });
        resolve();
      });
    }));
    useWorkspace.setState({
      refreshEngines,
      engines: { data: null, loading: false, error: new ApiFailure("stale", "Engine error", 503) },
    });

    render(<ConnectorsStatusCard />);
    const card = screen.getByRole("region", { name: "Host and account status" });
    await act(async () => {
      trackerQueue.shift()!.reject(new ApiFailure("unavailable", "Tracker error", 503));
    });

    // Activate both retries overlapping in-flight, then settle both in the same flush -> last-activated wins.
    const trackersRetry = await within(card).findByRole("button", { name: "Retry issue trackers" });
    const enginesRetry = within(card).getByRole("button", { name: "Retry provider accounts & engine hosts" });
    trackersRetry.focus();
    await user.keyboard("{Enter}");
    enginesRetry.focus();
    await user.keyboard("{Enter}");

    await act(async () => {
      trackerQueue.shift()!.resolve([{ tracker: "github", connected: true }]);
      engineResolvers.shift()?.();
    });
    await waitFor(() => {
      expect(within(card).queryByRole("button", { name: "Retry issue trackers" })).toBeNull();
      expect(within(card).queryByRole("button", { name: "Retry provider accounts & engine hosts" })).toBeNull();
    });
    expect(within(card).getByRole("heading", { name: "Provider accounts & engine hosts" })).toHaveFocus();

    // Refresh clears any prior pending retry focus even if focus is blurred to body before recovery.
    useWorkspace.setState({
      refreshEngines: vi.fn(async () => undefined),
      engines: { data: null, loading: false, error: null },
    });
    await act(async () => {
      await user.click(within(card).getByRole("button", { name: "Refresh" }));
    });
    await act(async () => {
      trackerQueue.shift()!.reject(new ApiFailure("unavailable", "Tracker error 2", 503));
    });
    const trackersRetry2 = await within(card).findByRole("button", { name: "Retry issue trackers" });
    trackersRetry2.focus();
    await user.keyboard("{Enter}");
    await user.click(within(card).getByRole("button", { name: "Refresh" }));
    // Simulate focus leaving Refresh (to body) while the Refresh-triggered tracker request recovers.
    (document.activeElement as HTMLElement | null)?.blur();
    await act(async () => {
      trackerQueue.pop()!.resolve([{ tracker: "linear", connected: true }]);
    });
    await waitFor(() => expect(within(card).queryByRole("button", { name: "Retry issue trackers" })).toBeNull());
    expect(within(card).getByRole("heading", { name: "Issue trackers" })).not.toHaveFocus();
  });

  it("restores focus to Orbyn account heading when available stays true, and falls back to Refresh when unavailable", async () => {
    const user = userEvent.setup();
    stubTrackers(async () => []);
    stubHosts(async () => null);
    vi.spyOn(accountApi, "view")
      .mockResolvedValueOnce(accountView({ available: true, session: { email: "dev@orbyn.ai", device_name: "Mac" } }))
      .mockRejectedValueOnce(new ApiFailure("offline", "Account refresh failed", 503))
      .mockResolvedValueOnce(accountView({ available: true, needs_second_factor: true }))
      .mockRejectedValueOnce(new ApiFailure("offline", "Account refresh failed again", 503))
      .mockResolvedValueOnce(accountView({ available: false }));
    useWorkspace.setState({ engines: { data: [], loading: false, error: null } });

    render(<ConnectorsStatusCard />);
    const card = screen.getByRole("region", { name: "Host and account status" });
    expect(await within(card).findByText("Orbyn account")).toBeVisible();

    await user.click(within(card).getByRole("button", { name: "Refresh" }));
    const accountRetry = await within(card).findByRole("button", { name: "Retry Orbyn account" });
    accountRetry.focus();
    await user.keyboard("{Enter}");
    expect(await within(card).findByText("2FA needed")).toBeVisible();
    expect(within(card).getByRole("heading", { name: "Orbyn account" })).toHaveFocus();

    await user.click(within(card).getByRole("button", { name: "Refresh" }));
    const accountRetry2 = await within(card).findByRole("button", { name: "Retry Orbyn account" });
    accountRetry2.focus();
    await user.keyboard("{Enter}");
    await waitFor(() => expect(within(card).queryByText("Orbyn account")).toBeNull());
    expect(within(card).getByRole("button", { name: "Refresh" })).toHaveFocus();
  });
});
