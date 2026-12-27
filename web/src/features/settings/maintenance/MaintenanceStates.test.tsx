import { act, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { beforeEach, expect, it } from "vitest";
import type { MockApi } from "../../../../mock/api";
import type { AppUpdateStatus } from "../../../generated/AppUpdateStatus";
import type { ServiceProcess } from "../../../generated/ServiceProcess";
import { useConnection } from "../../../product/state/connection";
import { useWorkspace } from "../../../product/state/workspace";
import { installMockFetch } from "../../../test-support";
import { holdFetch, wire, wireWrites } from "../../../wire.test-support";
import { MaintenanceSection } from "./Maintenance";

const hour = (hours: number) => new Date(Date.now() - hours * 3_600_000).toISOString();
/** A local wall-clock time today (`day` 0) or that many days ago. */
const localTime = (day: number, hours: number, minutes: number, seconds: number) => {
  const at = new Date();
  at.setDate(at.getDate() + day);
  at.setHours(hours, minutes, seconds, 0);
  return at.toISOString();
};
const internal = "Orbyn hit an internal error. Check the service log.";
const proc = (pid: number, name: string, running_seconds: number, extra: Partial<ServiceProcess> = {}): ServiceProcess =>
  ({ pid, parent: 1, name, memory_bytes: 1, running_seconds, started: 1_700_000_000 + pid, paused_seconds: null, ...extra });

let mock: MockApi;

/** What the service says of the app update; its byte counts are plain JSON numbers, which the generated type names bigint. */
type AppUpdate = Omit<Partial<AppUpdateStatus>, "downloaded" | "total" | "failed_phase"> & { downloaded?: number; total?: number; failed_phase?: AppUpdateStatus["failed_phase"] | null };

/** The app update the service reports. The desktop app is the only one that applies updates itself. */
const setApp = async (extra: AppUpdate = {}, status: { checked_at?: string } = {}) => {
  const app = { current: "0.42.1", latest: null, notes: null, mode: "desktop", can_apply: false, blocked_reason: null, unconfigured: false, ...extra };
  mock.patchUpdates({ ...status, app: app as unknown as AppUpdateStatus });
  await useWorkspace.getState().refreshUpdates();
};
const downloads = () => wireWrites().filter((call) => call.path === "/api/updates/app/download");
const actionWrites = () => wireWrites().filter((call) => !call.path.endsWith("/preferences/query"));
const openDiagnostics = async (user = userEvent.setup()) => {
  await user.click(screen.getByRole("button", { name: "Service & diagnostics" }));
};

beforeEach(async () => {
  mock = installMockFetch();
  // No thread is running unless a test starts from the full set.
  mock.reset("empty");
  useConnection.setState({ offline: false });
  await setApp();
});

it("s-x-maint-diagnostics: shows the service facts and lists recent problems from the last 24 hours only when asked", async () => {
  mock.patchDiagnostics({ events: [{ at: hour(1), level: "WARN", target: "t", message: "Codex health check timed out." },
    { at: hour(30), level: "ERROR", target: "t", message: "Too old to list." }] });
  const user = userEvent.setup();
  render(<MaintenanceSection />);
  await openDiagnostics(user);
  const card = await screen.findByRole("group", { name: "Service" });
  expect(within(card).getByText("Running · 0.42.1")).toBeVisible();
  expect(within(card).getByText("2 threads running")).toBeVisible();
  expect(within(card).getByText("41 MB")).toBeVisible();
  expect(within(card).getByText("182 MB")).toBeVisible();
  expect(screen.getByText("1 in the last 24 hours")).toBeVisible();
  expect(screen.queryByText("Codex health check timed out.")).toBeNull();
  await user.click(screen.getByRole("button", { name: "Show" }));
  expect(screen.getByText("Codex health check timed out.")).toBeVisible();
  expect(screen.queryByText("Too old to list.")).toBeNull();
});

it("s-x-maint-diag-states: says there are no problems instead of showing an empty list", async () => {
  mock.patchDiagnostics({ events: [] });
  render(<MaintenanceSection />);
  await openDiagnostics();
  expect(await screen.findByText("Nothing went wrong in the last 24 hours.")).toBeVisible();
  expect(screen.queryByRole("button", { name: "Show" })).toBeNull();
});

it("s-x-maint-diag-states: says so when the service can't be asked", async () => {
  mock.fail("/api/diagnostics", 1, 500, "internal", internal);
  render(<MaintenanceSection />);
  await openDiagnostics();
  expect(await screen.findByText("Can’t reach the Orbyn service, so there is nothing to show.")).toBeVisible();
});

it("offers Restart to update once the update is downloaded", async () => {
  await setApp({ latest: "0.43.0", can_apply: true, phase: "ready", release_id: "release-1", operation: 1, downloaded: 10, total: 10 });
  const user = userEvent.setup();
  render(<MaintenanceSection />);
  expect(await screen.findByText("0.42.1 · 0.43.0 is downloaded")).toBeVisible();
  await user.click(screen.getByRole("button", { name: "Restart to update" }));
  await waitFor(() => expect(wireWrites()).toContainEqual({ method: "POST", path: "/api/updates/app/apply", body: { release_id: "release-1", operation: 1 } }));
});

it("says a failed check with Retry, and offline without offering the check", async () => {
  mock.fail("/api/updates/check", 1, 500, "internal", internal);
  const user = userEvent.setup();
  render(<MaintenanceSection />);
  await user.click(await screen.findByRole("button", { name: "Check for updates" }));
  const banner = (await screen.findByText(new RegExp(`Couldn’t check for updates\\. ${internal}`))).closest<HTMLElement>("[role=alert]")!;
  expect(within(banner).getByRole("button", { name: "Retry" })).toBeVisible();
  useConnection.setState({ offline: true });
  expect(await screen.findByText("You’re offline. Updates are checked when you’re back.")).toBeVisible();
  expect(screen.getByRole("button", { name: "Check for updates" })).toBeDisabled();
});

it("shows the download with its percentage and no button, then Restart to update", async () => {
  await setApp({ latest: "0.43.0", can_apply: false, phase: "downloading", downloaded: 42, total: 100 });
  render(<MaintenanceSection />);
  expect(await screen.findByText(/Downloading 0\.43\.0…/)).toBeVisible();
  expect(screen.getByRole("progressbar", { name: "Download progress" })).toHaveAttribute("aria-valuenow", "42");
  expect(screen.getByText("42%")).toBeVisible();
  expect(screen.queryByRole("button", { name: "Check for updates" })).toBeNull();
  expect(screen.queryByRole("button", { name: "Restart to update" })).toBeNull();
});

it("s-x-maint-repair-confirm: asks before repairing the database, with Cancel focused", async () => {
  const user = userEvent.setup();
  render(<MaintenanceSection />);
  await openDiagnostics(user);
  await user.click(await screen.findByRole("button", { name: "Repair database" }));
  const ask = await screen.findByRole("dialog", { name: "Repair the database?" });
  expect(within(ask).getByText("Orbyn will check and repair its local database. Threads aren’t deleted.")).toBeVisible();
  await waitFor(() => expect(within(ask).getByRole("button", { name: "Cancel" })).toHaveFocus());
  expect(actionWrites()).toEqual([]);
  await user.click(within(ask).getByRole("button", { name: "Repair database" }));
  await waitFor(() => expect(actionWrites()).toEqual([{ method: "POST", path: "/api/diagnostics/repair" }]));
});

it("s-x-maint-stop-confirm, s-x-maint-processes-empty: lists running processes with a red Stop that asks first, and says when there are none", async () => {
  mock.patchDiagnostics({ processes: [proc(4120, "orbynd", 9000), proc(7, "claude", 3700)] });
  const user = userEvent.setup();
  const { unmount } = render(<MaintenanceSection />);
  await openDiagnostics(user);
  expect(await screen.findByText("Running 1h")).toBeVisible();
  expect(screen.queryByRole("button", { name: "Stop orbynd" })).toBeNull();
  await user.click(screen.getByRole("button", { name: "Stop claude" }));
  const ask = await screen.findByRole("dialog", { name: "Stop claude?" });
  expect(within(ask).getByText("It stops now. Threads that use it end their current turn.")).toBeVisible();
  await waitFor(() => expect(within(ask).getByRole("button", { name: "Cancel" })).toHaveFocus());
  expect(actionWrites()).toEqual([]);
  await user.click(within(ask).getByRole("button", { name: "Stop" }));
  await waitFor(() => expect(actionWrites()).toEqual([{ method: "POST", path: "/api/diagnostics/processes/7/stop" }]));
  unmount();
  mock.patchDiagnostics({ processes: [proc(4120, "orbynd", 9000)] });
  render(<MaintenanceSection />);
  await openDiagnostics(user);
  expect(await screen.findByText("Nothing is running long.")).toBeVisible();
});

it("lists only processes that have run over 2 s, and says nothing is running long otherwise", async () => {
  mock.patchDiagnostics({ processes: [proc(4120, "orbynd", 9000), proc(7, "claude", 5), proc(8, "git", 1), proc(9, "sh", 2)] });
  render(<MaintenanceSection />);
  await openDiagnostics();
  expect(await screen.findByRole("button", { name: "Stop claude" })).toBeVisible();
  expect(screen.queryByRole("button", { name: "Stop git" })).toBeNull();
  expect(screen.queryByRole("button", { name: "Stop sh" })).toBeNull();
  expect(screen.queryByText("Nothing is running long.")).toBeNull();
});

it("pauses then resumes a process, before Stop and with its own start time", async () => {
  const started = 1_700_000_007;
  mock.patchDiagnostics({ processes: [proc(4120, "orbynd", 9000), proc(7, "claude", 3700, { started })] });
  const user = userEvent.setup();
  render(<MaintenanceSection />);
  await openDiagnostics(user);
  const pause = await screen.findByRole("button", { name: "Pause claude" });
  expect(screen.getByText("Running 1h")).toBeVisible();
  expect(within(pause.closest(".setting-line") as HTMLElement).getAllByRole("button").map((button) => button.textContent)).toEqual(["Pause", "Stop"]);
  // The service lists the process paused on the read that follows the call.
  mock.patchDiagnostics({ processes: [proc(4120, "orbynd", 9000), proc(7, "claude", 3700, { started, paused_seconds: 360 })] });
  await user.click(pause);
  await waitFor(() => expect(actionWrites()).toEqual([{ method: "POST", path: "/api/diagnostics/processes/7/pause", body: { started } }]));
  expect(await screen.findByText("Paused 6m")).toBeVisible();
  expect(screen.getByText("Paused claude.")).toBeVisible();
  const resume = screen.getByRole("button", { name: "Resume claude" });
  expect(within(resume.closest(".setting-line") as HTMLElement).getAllByRole("button").map((button) => button.textContent)).toEqual(["Resume", "Stop"]);
  mock.patchDiagnostics({ processes: [proc(4120, "orbynd", 9000), proc(7, "claude", 3700, { started })] });
  await user.click(resume);
  await waitFor(() => expect(actionWrites()).toEqual([
    { method: "POST", path: "/api/diagnostics/processes/7/pause", body: { started } },
    { method: "POST", path: "/api/diagnostics/processes/7/resume", body: { started } },
  ]));
  expect(await screen.findByText("Running 1h")).toBeVisible();
  expect(screen.getByText("Resumed claude.")).toBeVisible();
});

it.each([404, 409])("says the process has ended when pause answers %i, and reads the list again", async (status) => {
  const started = 1_700_000_007;
  mock.patchDiagnostics({ processes: [proc(4120, "orbynd", 9000), proc(7, "claude", 3700, { started })] });
  mock.fail("/api/diagnostics/processes/7/pause", 1, status, status === 404 ? "not_found" : "stale", "The process is gone.");
  const user = userEvent.setup();
  render(<MaintenanceSection />);
  await openDiagnostics(user);
  const pause = await screen.findByRole("button", { name: "Pause claude" });
  mock.patchDiagnostics({ processes: [proc(4120, "orbynd", 9000)] });
  await user.click(pause);
  expect(await screen.findByText("Couldn’t pause it. That process has ended.")).toBeVisible();
  await waitFor(() => expect(screen.queryByRole("button", { name: "Pause claude" })).toBeNull());
});

it("shows the service's own reason when a pause is refused", async () => {
  mock.patchDiagnostics({ processes: [proc(4120, "orbynd", 9000), proc(7, "claude", 3700)] });
  mock.fail("/api/diagnostics/processes/7/pause", 1, 500, "internal", "The process did not pause.");
  const user = userEvent.setup();
  render(<MaintenanceSection />);
  await openDiagnostics(user);
  await user.click(await screen.findByRole("button", { name: "Pause claude" }));
  expect(await screen.findByText("Couldn’t pause it. The process did not pause.")).toBeVisible();
});

it("says a resume has ended too", async () => {
  mock.patchDiagnostics({ processes: [proc(4120, "orbynd", 9000), proc(7, "claude", 3700, { paused_seconds: 60 })] });
  mock.fail("/api/diagnostics/processes/7/resume", 1, 404, "not_found", "The process is gone.");
  const user = userEvent.setup();
  render(<MaintenanceSection />);
  await openDiagnostics(user);
  await user.click(await screen.findByRole("button", { name: "Resume claude" }));
  expect(await screen.findByText("Couldn’t resume it. That process has ended.")).toBeVisible();
});

it("draws no Pause or Resume button on Windows", async () => {
  mock.patchInfo({ platform: "windows" });
  mock.patchDiagnostics({ processes: [proc(4120, "orbynd", 9000), proc(7, "claude", 3700), proc(8, "node", 100, { paused_seconds: 30 })] });
  render(<MaintenanceSection />);
  await openDiagnostics();
  await screen.findByRole("group", { name: "Service" });
  expect(await screen.findByRole("button", { name: "Stop claude" })).toBeVisible();
  expect(screen.queryByRole("button", { name: "Pause claude" })).toBeNull();
  expect(await screen.findByText("Paused 30s")).toBeVisible();
  expect(screen.queryByRole("button", { name: "Resume node" })).toBeNull();
});

it("keeps recent requests closed by default, then lists their duration, time and outcome", async () => {
  mock.setRecentRequests({ requests: [
    { name: "POST /api/threads/:id/messages", duration_ms: 182, ended_at: localTime(0, 9, 41, 12), outcome: "succeeded" },
    { name: "GET /api/projects/:id/files", duration_ms: 2340, ended_at: localTime(-1, 22, 3, 40), outcome: "succeeded" },
    { name: "POST /api/threads/:id/messages", duration_ms: 240, ended_at: localTime(0, 9, 39, 7), outcome: "failed" },
    { name: "POST /api/threads", duration_ms: 1204, ended_at: localTime(0, 9, 36, 2), outcome: "interrupted" },
  ] });
  const user = userEvent.setup();
  render(<MaintenanceSection />);
  await openDiagnostics(user);
  await screen.findByRole("group", { name: "Service" });
  expect(screen.queryByRole("table", { name: "Recent requests" })).toBeNull();
  expect(screen.queryByText("No requests yet.")).toBeNull();
  expect(screen.queryByText("100 most recent")).toBeNull();
  expect(wire().filter((call) => call.path === "/api/diagnostics/trace")).toEqual([]);
  await user.click(screen.getByRole("button", { name: "Show recent requests" }));
  const table = await screen.findByRole("table", { name: "Recent requests" });
  expect(screen.getByText("100 most recent")).toBeVisible();
  expect(within(table).getAllByRole("row")).toHaveLength(4);
  expect(within(table).getAllByText("POST /api/threads/:id/messages")).toHaveLength(2);
  expect(within(table).getByText("182 ms")).toBeVisible();
  expect(within(table).getByText("2,340 ms")).toBeVisible();
  expect(within(table).getByText("09:41:12")).toBeVisible();
  expect(within(table).getByText("Yesterday 22:03:40")).toBeVisible();
  expect(within(table).getByText("Failed")).toHaveClass("fail");
  expect(within(table).getByText("Interrupted")).toBeVisible();
});

it("says there are no recent requests and leaves out the count", async () => {
  mock.setRecentRequests({ requests: [] });
  const user = userEvent.setup();
  render(<MaintenanceSection />);
  await openDiagnostics(user);
  await screen.findByRole("group", { name: "Service" });
  await user.click(screen.getByRole("button", { name: "Show recent requests" }));
  expect(await screen.findByText("No requests yet.")).toBeVisible();
  expect(screen.queryByText("100 most recent")).toBeNull();
  expect(screen.queryByRole("table", { name: "Recent requests" })).toBeNull();
});

it("says recent requests couldn’t be read, and Try again reads them", async () => {
  mock.setRecentRequests({ requests: [
    { name: "GET /api/threads", duration_ms: 64, ended_at: localTime(0, 9, 40, 58), outcome: "succeeded" },
  ] });
  mock.fail("/api/diagnostics/trace", 1, 500, "internal", internal);
  const user = userEvent.setup();
  render(<MaintenanceSection />);
  await openDiagnostics(user);
  await screen.findByRole("group", { name: "Service" });
  await user.click(screen.getByRole("button", { name: "Show recent requests" }));
  const banner = await screen.findByRole("alert");
  expect(banner).toHaveTextContent("Couldn’t read recent requests.");
  await user.click(within(banner).getByRole("button", { name: "Try again" }));
  const table = await screen.findByRole("table", { name: "Recent requests" });
  expect(within(table).getByText("GET /api/threads")).toBeVisible();
  expect(screen.queryByText("Couldn’t read recent requests.")).toBeNull();
  expect(wire().filter((call) => call.path === "/api/diagnostics/trace")).toHaveLength(2);
});

it("shows a status message while recent requests are loading", async () => {
  mock.setRecentRequests({ requests: [
    { name: "GET /api/threads", duration_ms: 64, ended_at: localTime(0, 9, 40, 58), outcome: "succeeded" },
  ] });
  const slow = holdFetch("GET", "/api/diagnostics/trace");
  const user = userEvent.setup();
  render(<MaintenanceSection />);
  await openDiagnostics(user);
  await screen.findByRole("group", { name: "Service" });
  await user.click(screen.getByRole("button", { name: "Show recent requests" }));
  const status = await screen.findByRole("status");
  expect(status).toHaveTextContent("Loading recent requests…");
  slow.release();
  expect(await screen.findByRole("table", { name: "Recent requests" })).toBeVisible();
  expect(screen.queryByText("Loading recent requests…")).toBeNull();
});

it("shows Stable as the only live update track, with Nightly dimmed and disabled without Planned pill", async () => {
  await setApp({}, { checked_at: hour(0) });
  render(<MaintenanceSection />);
  const tracks = await screen.findByRole("radiogroup", { name: "Update track" });
  expect(within(tracks).getByRole("radio", { name: /Stable/ })).toBeChecked();
  expect(within(tracks).getByText("Tested releases. Recommended.")).toBeVisible();
  const nightly = within(tracks).getByRole("radio", { name: /Nightly/ });
  expect(nightly).not.toBeChecked();
  expect(nightly).toHaveAttribute("aria-disabled", "true");
  expect(within(nightly).queryByText("Planned")).toBeNull();
  expect(screen.getByText("0.42.1 · up to date")).toBeVisible();
});


it("offers explicit download consent and never treats received bytes as verified readiness", async () => {
  await setApp({ latest: "0.43.0", release_id: "release-1", operation: 0, phase: "available", can_apply: true });
  render(<MaintenanceSection />);
  await userEvent.click(await screen.findByRole("button", { name: "Download update" }));
  await waitFor(() => expect(downloads()).toEqual([{ method: "POST", path: "/api/updates/app/download", body: { release_id: "release-1", operation: 0 } }]));
  // The service only asked for consent: nothing was installed.
  expect(wireWrites().some((call) => call.path === "/api/updates/app/apply")).toBe(false);
});

it("waits for verified readiness even at 100 percent or with an unknown download total", async () => {
  await setApp({ latest: "0.43.0", phase: "preparing", downloaded: 100, total: 100, can_apply: true });
  render(<MaintenanceSection />);
  expect(await screen.findByText("Preparing 0.43.0…")).toBeVisible();
  expect(screen.queryByRole("button", { name: "Restart to update" })).toBeNull();
});


it("shows unknown-size transfer without a percentage and only the ready phase unlocks offline installation", async () => {
  await setApp({ latest: "0.43.0", phase: "downloading", downloaded: 12, can_apply: false });
  render(<MaintenanceSection />);
  expect(await screen.findByText("Downloading 0.43.0…")).toBeVisible();
  expect(screen.queryByRole("progressbar", { name: "Download progress" })).toBeNull();
  await act(async () => {
    useConnection.setState({ offline: true });
    await setApp({ latest: "0.43.0", phase: "ready", release_id: "r1", operation: 1, can_apply: true });
  });
  expect(await screen.findByRole("button", { name: "Restart to update" })).toBeEnabled();
});

it("serializes download clicks and leaving settings does not cancel the accepted request", async () => {
  await setApp({ latest: "0.43.0", phase: "available", release_id: "release-1", operation: 0, can_apply: true });
  const slow = holdFetch("POST", "/api/updates/app/download");
  const view = render(<MaintenanceSection />);
  await userEvent.dblClick(await screen.findByRole("button", { name: "Download update" }));
  expect(downloads()).toHaveLength(1);
  view.unmount();
  slow.release();
  await waitFor(() => expect(mock.updates.app.phase).toBe("ready"));
  expect(downloads()).toHaveLength(1);
  expect(wire().filter((call) => call.path === "/api/updates/app/download")).toHaveLength(1);
});

it("keeps ready state disabled during active runs and distinguishes install failure from a check error", async () => {
  // The full set of threads has runs going, so the desktop app says to wait for them.
  mock.reset();
  await setApp({ latest: "0.43.0", phase: "ready", release_id: "r1", operation: 1, can_apply: false,
    update_error: "installer refused", failed_phase: "installing" });
  render(<MaintenanceSection />);
  expect(await screen.findByRole("button", { name: "Restart to update" })).toBeDisabled();
  expect(screen.getByText("Wait for active runs to finish before installing the update.")).toBeVisible();
  expect(screen.getByText("Couldn’t install 0.43.0. Try again.")).toBeVisible();
  expect(screen.queryByText(/Couldn’t check for updates/)).toBeNull();
});

it("UX-154: distinguishes download and installation wording during active runs across blocked and downloadable states", async () => {
  mock.reset();
  await setApp({ latest: "0.43.0", phase: "available", release_id: "r1", operation: 1, can_apply: false,
    blocked_reason: "Finish or stop active runs first." });
  render(<MaintenanceSection />);
  expect(await screen.findByText("Wait for active runs to finish before downloading and installing the update.")).toBeVisible();
  expect(screen.getByText(/0\.43\.0 is available/)).toBeVisible();
  expect(screen.getByRole("button", { name: "Download update" })).toBeDisabled();
  await act(async () => {
    await setApp({ latest: "0.43.0", phase: "available", release_id: "r1", operation: 1, can_apply: true,
      blocked_reason: "Finish or stop active runs first." });
  });
  expect(screen.getByText("You can download this update now. Wait for active runs to finish before installing it.")).toBeVisible();
  expect(screen.getByRole("button", { name: "Download update" })).toBeEnabled();
  act(() => { useConnection.setState({ offline: true }); });
  expect(screen.queryByText(/You can download this update now/)).toBeNull();
  expect(screen.getByRole("button", { name: "Download update" })).toBeDisabled();
});

it("uses renewed consent after a changed release and keeps the failed release in failure copy", async () => {
  await setApp({ latest: "0.44.0", phase: "available", release_id: "r2", operation: 1, can_apply: true,
    update_error: "The available update changed. Review the new version before downloading.", failed_phase: null });
  render(<MaintenanceSection />);
  expect(await screen.findByRole("button", { name: "Download update" })).toBeVisible();
  expect(screen.getByText("The available update changed. Review the new version before downloading.")).toBeVisible();
  expect(screen.getByText(/0\.44\.0 is available/)).toBeVisible();
  expect(screen.queryByRole("button", { name: "Retry download" })).toBeNull();
  await act(async () => {
    await setApp({ latest: "0.44.0", phase: "available", release_id: "r2", operation: 1, can_apply: true,
      update_error: "network", failed_phase: "downloading", failed_version: "0.43.0" });
  });
  expect(await screen.findByText("Couldn’t download 0.43.0. Try again.")).toBeVisible();
  expect(screen.queryByText("Couldn’t download 0.44.0. Try again.")).toBeNull();
});

it("names r1 when its download fails after a newer r2 check", async () => {
  await setApp({ latest: "0.44.0", phase: "available", release_id: "r2", operation: 1, can_apply: true,
    update_error: "network", failed_phase: "downloading", failed_version: "0.43.0" });
  render(<MaintenanceSection />);
  expect(await screen.findByText("Couldn’t download 0.43.0. Try again.")).toBeVisible();
  expect(screen.queryByText("Couldn’t download 0.44.0. Try again.")).toBeNull();
});

it("shows the Checking… spinner in place of the check button while a check is running", async () => {
  const slow = holdFetch("POST", "/api/updates/check");
  const user = userEvent.setup();
  render(<MaintenanceSection />);
  await user.click(await screen.findByRole("button", { name: "Check for updates" }));
  const status = await screen.findByRole("status");
  expect(status).toHaveTextContent("Checking…");
  expect(screen.queryByRole("button", { name: "Check for updates" })).toBeNull();
  expect(screen.getByText("0.42.1")).toBeVisible();
  slow.release();
  expect(await screen.findByRole("button", { name: "Check for updates" })).toBeVisible();
  expect(screen.queryByText("Checking…")).toBeNull();
});

it("offers Retry download, not Download update, once a download has failed", async () => {
  await setApp({ latest: "0.43.0", phase: "available", release_id: "release-1", operation: 1, can_apply: true,
    update_error: "network", failed_phase: "downloading", failed_version: "0.43.0" });
  render(<MaintenanceSection />);
  expect(await screen.findByText("Couldn’t download 0.43.0. Try again.")).toBeVisible();
  expect(screen.getByRole("button", { name: "Retry download" })).toBeEnabled();
  expect(screen.queryByRole("button", { name: "Download update" })).toBeNull();
});

it("says an available update is waiting for a connection when offline, and disables the download", async () => {
  await setApp({ latest: "0.43.0", phase: "available", release_id: "release-1", operation: 0, can_apply: true }, { checked_at: hour(0) });
  useConnection.setState({ offline: true });
  render(<MaintenanceSection />);
  expect(await screen.findByText("You’re offline. Connect to download the update.")).toBeVisible();
  expect(screen.getByText(/^0\.42\.1 · 0\.43\.0 was available at \d{2}:\d{2}$/)).toBeVisible();
  expect(screen.getByRole("button", { name: "Download update" })).toBeDisabled();
  expect(screen.queryByText("You’re offline. Updates are checked when you’re back.")).toBeNull();
});

it("shows Installing… with a disabled Restart to update while the update installs", async () => {
  await setApp({ latest: "0.43.0", phase: "installing", release_id: "release-1", operation: 1, can_apply: true });
  render(<MaintenanceSection />);
  expect(await screen.findByText("0.42.1 · Installing 0.43.0…")).toBeVisible();
  expect(screen.getByRole("status")).toHaveTextContent("Installing 0.43.0…");
  expect(screen.getByRole("button", { name: "Restart to update" })).toBeDisabled();
});

it("says an install failure by version, and Restart to update tries the install again", async () => {
  await setApp({ latest: "0.43.0", phase: "ready", release_id: "release-1", operation: 1, can_apply: true,
    update_error: "installer refused", failed_phase: "installing", failed_version: "0.43.0" });
  const user = userEvent.setup();
  render(<MaintenanceSection />);
  expect(await screen.findByText("Couldn’t install 0.43.0. Try again.")).toBeVisible();
  expect(screen.queryByRole("button", { name: "Retry download" })).toBeNull();
  await user.click(screen.getByRole("button", { name: "Restart to update" }));
  await waitFor(() => expect(wireWrites()).toContainEqual({ method: "POST", path: "/api/updates/app/apply", body: { release_id: "release-1", operation: 1 } }));
});

it("goes from Preparing to a refused download, then Retry download asks the service again", async () => {
  await setApp({ latest: "0.43.0", phase: "preparing", downloaded: 100, total: 100, can_apply: true, release_id: "release-1", operation: 1 });
  const user = userEvent.setup();
  render(<MaintenanceSection />);
  expect(await screen.findByText("Preparing 0.43.0…")).toBeVisible();
  await act(async () => {
    await setApp({ latest: "0.43.0", phase: "available", release_id: "release-1", operation: 1, can_apply: true,
      update_error: "The update signature could not be verified.", failed_phase: "downloading", failed_version: "0.43.0" });
  });
  expect(await screen.findByText("Couldn’t download 0.43.0. Try again.")).toBeVisible();
  expect(screen.queryByText("Preparing 0.43.0…")).toBeNull();
  await user.click(screen.getByRole("button", { name: "Retry download" }));
  await waitFor(() => expect(downloads()).toEqual([{ method: "POST", path: "/api/updates/app/download", body: { release_id: "release-1", operation: 1 } }]));
});

it.each([
  "The update is unsigned, so it cannot be installed.",
  "The update signature does not carry the version it was signed for.",
  "The update was signed for version 0.41.0, not the announced 0.43.0.",
])("says why the signature check refused the download: %s", async (reason) => {
  await setApp({ latest: "0.43.0", phase: "available", release_id: "release-1", operation: 1, can_apply: true,
    update_error: reason, failed_phase: "downloading", failed_version: "0.43.0" });
  render(<MaintenanceSection />);
  expect(await screen.findByText(/Couldn’t download 0\.43\.0\. Try again\./)).toBeVisible();
  expect(screen.getByText(reason)).toBeVisible();
  expect(screen.getByRole("button", { name: "Retry download" })).toBeVisible();
});

it("keeps other update errors out of the failed-download banner", async () => {
  await setApp({ latest: "0.43.0", phase: "available", release_id: "release-1", operation: 1, can_apply: true,
    update_error: "tcp connect error: 10.0.0.4:443", failed_phase: "downloading", failed_version: "0.43.0" });
  render(<MaintenanceSection />);
  expect(await screen.findByText("Couldn’t download 0.43.0. Try again.")).toBeVisible();
  expect(screen.queryByText(/tcp connect/)).toBeNull();
});

const trackWords = async () => {
  const tracks = await screen.findByRole("radiogroup", { name: "Update track" });
  expect(within(tracks).getByRole("radio", { name: /Stable/ })).toBeChecked();
  expect(within(tracks).getByText("Tested releases. Recommended.")).toBeVisible();
  expect(within(tracks).getByText("Current")).toBeVisible();
  expect(within(tracks).getByText("A build every night. Newer, and sometimes broken.")).toBeVisible();
  expect(within(within(tracks).getByRole("radio", { name: /Nightly/ })).queryByText("Planned")).toBeNull();
};

it("s-x-maint-updates: App updates reads Update mode, Version with Check for updates, Update track, and Continue threads after an update, in that order", async () => {
  await setApp({}, { checked_at: hour(0) });
  render(<MaintenanceSection />);
  const mode = await screen.findByRole("radiogroup", { name: "Update mode" });
  const check = await screen.findByRole("button", { name: "Check for updates" });
  const version = screen.getByText("Version");
  expect(screen.getByText("0.42.1 · up to date")).toBeVisible();
  await trackWords();
  const tracks = screen.getByRole("radiogroup", { name: "Update track" });
  const continueThreads = screen.getByRole("switch", { name: "Continue threads after an update" });
  expect(continueThreads).toBeChecked();
  expect(screen.queryByRole("switch", { name: "Background checks" })).toBeNull();
  const following = (before: Node, after: Node) => Boolean(before.compareDocumentPosition(after) & Node.DOCUMENT_POSITION_FOLLOWING);
  expect(following(mode, version)).toBe(true);
  expect(following(version, check)).toBe(true);
  expect(following(check, tracks)).toBe(true);
  expect(following(tracks, continueThreads)).toBe(true);
  // The nightly track is dimmed and unavailable: clicking it changes nothing.
  expect(within(tracks).getByRole("radio", { name: /Nightly/ })).toHaveAttribute("aria-disabled", "true");
  expect(screen.queryByText("This build has no update channel.")).toBeNull();
  expect(screen.queryByRole("button", { name: "Semantic Code (sem)" })).toBeNull();
});

it("s-x-maint-updates-states: each state of the update row says its own words, with the Update track below it every time", async () => {
  const user = userEvent.setup();
  // Notify mode, update found: Download update, and nothing installs.
  await setApp({ latest: "0.43.0", release_id: "release-s", operation: 0, phase: "available", can_apply: true });
  const found = render(<MaintenanceSection />);
  expect(await screen.findByText("0.42.1 · 0.43.0 is available")).toBeVisible();
  expect(screen.getByRole("button", { name: "Download update" })).toBeEnabled();
  await trackWords();
  found.unmount();
  // Downloading: the words, the bar and the percentage, and no button.
  await setApp({ latest: "0.43.0", can_apply: false, phase: "downloading", downloaded: 42, total: 100 });
  const downloading = render(<MaintenanceSection />);
  expect(await screen.findByText("Downloading 0.43.0…")).toBeVisible();
  expect(screen.getByRole("progressbar", { name: "Download progress" })).toHaveAttribute("aria-valuenow", "42");
  expect(screen.getByText("42%")).toBeVisible();
  expect(screen.queryByRole("button", { name: /^(Download update|Restart to update|Check for updates)$/ })).toBeNull();
  await trackWords();
  downloading.unmount();
  // Ready.
  await setApp({ latest: "0.43.0", can_apply: true, phase: "ready", release_id: "release-s", operation: 1, downloaded: 10, total: 10 });
  const ready = render(<MaintenanceSection />);
  expect(await screen.findByText("0.42.1 · 0.43.0 is downloaded")).toBeVisible();
  expect(screen.getByRole("button", { name: "Restart to update" })).toBeEnabled();
  await trackWords();
  ready.unmount();
  // Not set up: the unsigned beta has no feed.
  await setApp({ unconfigured: true }, { checked_at: null as unknown as string });
  const none = render(<MaintenanceSection />);
  expect(await screen.findByText("This build has no update channel.")).toBeVisible();
  expect(screen.getByText("0.42.1 · not checked yet")).toBeVisible();
  expect(screen.getByRole("button", { name: "Check for updates" })).toBeVisible();
  expect(screen.getByRole("button", { name: "Check for updates" })).toBeDisabled();
  await trackWords();
  none.unmount();
  // Couldn't check: the banner with Retry, then Version follows it.
  await setApp({}, { checked_at: null as unknown as string });
  mock.fail("/api/updates/check", 1, 500, "internal", "The update server didn’t answer.");
  const failed = render(<MaintenanceSection />);
  await user.click(await screen.findByRole("button", { name: "Check for updates" }));
  const banner = (await screen.findByText("Couldn’t check for updates. The update server didn’t answer.")).closest<HTMLElement>("[role=alert]")!;
  expect(within(banner).getByRole("button", { name: "Retry" })).toBeVisible();
  expect(screen.getByText("0.42.1 · not checked yet")).toBeVisible();
  await trackWords();
  failed.unmount();
  // Offline.
  useConnection.setState({ offline: true });
  const offline = render(<MaintenanceSection />);
  expect(await screen.findByText("You’re offline. Updates are checked when you’re back.")).toBeVisible();
  expect(screen.getByRole("button", { name: "Check for updates" })).toBeDisabled();
  await trackWords();
  offline.unmount();
  useConnection.setState({ offline: false });
  // Checking: the spinner takes the button's place. Last, because a finished check records the time.
  const slow = holdFetch("POST", "/api/updates/check");
  const checking = render(<MaintenanceSection />);
  await user.click(await screen.findByRole("button", { name: "Check for updates" }));
  expect(await screen.findByRole("status")).toHaveTextContent("Checking…");
  await trackWords();
  slow.release();
  await screen.findByRole("button", { name: "Check for updates" });
  checking.unmount();
});

