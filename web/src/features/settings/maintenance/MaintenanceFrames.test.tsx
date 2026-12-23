import { render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import type { MockApi } from "../../../../mock/api";
import { useRoute } from "../../../product/state/route";
import { useUi } from "../../../product/state/ui";
import { useWorkspace } from "../../../product/state/workspace";
import { installMockFetch } from "../../../test-support";
import { wireWrites } from "../../../wire.test-support";
import { api, ApiFailure } from "../api";
import { SettingsScopeProvider } from "../rows/SettingsScopeContext";
import { SettingsPage } from "../SettingsPage";
import { MaintenanceSection } from "./Maintenance";
import { TelemetryGroup } from "./Telemetry";

function RoutedSettings() {
  const route = useRoute();
  const section = route.name === "settings" ? route.section ?? "general" : "general";
  return <SettingsPage section={section} onClose={() => undefined} />;
}

/** Settings > Maintenance as the Engineer designs draw it (frames s-x-maint-otel, s-x-maint-diag-copied). */
let mock: MockApi;
beforeEach(() => {
  mock = installMockFetch();
  mock.reset("empty");
  window.location.hash = "#/settings/maintenance";
  useUi.setState({ toasts: [] });
});
afterEach(() => vi.restoreAllMocks());

it("s-x-maint-diag-copied: Copy report copies the facts and says Report copied", async () => {
  const user = userEvent.setup();
  // user-event installs its own clipboard on setup, so the stand-in goes in after it.
  const write = vi.fn(async () => undefined);
  Object.defineProperty(navigator, "clipboard", { value: { writeText: write }, configurable: true });
  render(<MaintenanceSection />);
  await user.click(screen.getByRole("button", { name: "Service & diagnostics" }));
  const card = await screen.findByRole("group", { name: "Service" });
  expect(within(card).getByText("Service")).toBeVisible();
  await user.click(screen.getByRole("button", { name: "Copy report" }));
  await waitFor(() => expect(write).toHaveBeenCalledTimes(1));
  expect(String((write.mock.calls[0] as unknown[])[0])).toContain("Service: Running · ");
  await waitFor(() => expect(useUi.getState().toasts.map((toast) => toast.text)).toContain("Report copied"));
});

it("s-x-maint-otel: OpenTelemetry export names its three endpoints with Test, tests one, and keeps Discard and Save until something changes", async () => {
  const user = userEvent.setup();
  render(<SettingsScopeProvider section="maintenance"><TelemetryGroup /></SettingsScopeProvider>);
  expect(await screen.findByRole("form", { name: "OpenTelemetry export" })).toBeVisible();
  expect(screen.getByText(/^OTLP endpoints affect all projects in this environment\./)).toBeVisible();
  expect(screen.getByText(/Restart the server to apply changes\. Environment variables take precedence\.$/)).toBeVisible();
  for (const [name, signal] of [["Traces", "traces"], ["Metrics", "metrics"], ["Logs", "logs"]] as const) {
    expect(screen.getByRole("textbox", { name: `${name} endpoint` })).toHaveAttribute("placeholder", `http://localhost:4318/v1/${signal}`);
  }
  expect(screen.getAllByRole("button", { name: "Test" })).toHaveLength(3);
  const discard = screen.getByRole("button", { name: "Discard" });
  const save = screen.getByRole("button", { name: "Save" });
  expect(discard).toBeDisabled();
  expect(save).toBeDisabled();

  await user.type(screen.getByRole("textbox", { name: "Traces endpoint" }), "http://localhost:4318/v1/traces");
  expect(discard).toBeEnabled();
  expect(save).toBeEnabled();
  const traces = screen.getByRole("textbox", { name: "Traces endpoint" }).closest(".setting-line") as HTMLElement;
  await user.click(within(traces).getByRole("button", { name: "Test" }));
  expect(await within(traces).findByText("Reached, 200")).toBeVisible();
});

it("s-maintenance: System & About keeps App updates, Storage & retention, Support & legal, and Danger zone top-level and collapses advanced sections", async () => {
  // Retention and OpenTelemetry belong to the all-projects scope, so the page is drawn inside its scope provider as Settings does.
  const user = userEvent.setup();
  render(<SettingsScopeProvider section="maintenance"><MaintenanceSection /></SettingsScopeProvider>);
  const order = [
    await screen.findByRole("heading", { name: "App updates" }),
    await screen.findByRole("heading", { name: "Storage & retention" }),
    screen.getByRole("button", { name: "Service & diagnostics" }),
    screen.getByRole("button", { name: "OpenTelemetry export" }),
    screen.getByRole("button", { name: "This device" }),
    screen.getByRole("heading", { name: "Support & legal" }),
    screen.getByRole("heading", { name: "Danger zone" }),
  ];
  expect(screen.queryByRole("button", { name: "Semantic Code (sem)" })).toBeNull();
  expect(screen.queryByRole("button", { name: "Skills library" })).toBeNull();
  expect(screen.queryByRole("spinbutton", { name: "Free disk space Crew needs" })).toBeNull();
  expect(await screen.findByText("Delete old browser artifacts")).toBeVisible();
  expect(screen.getByText("Delete old rotated logs")).toBeVisible();
  expect(screen.getByRole("button", { name: "Check for updates" })).toBeVisible();
  expect(screen.getByRole("radiogroup", { name: "Update mode" })).toBeVisible();
  expect(screen.getByRole("radiogroup", { name: "Update track" })).toBeVisible();
  expect(screen.getByRole("switch", { name: "Continue threads after an update" })).toBeVisible();
  for (let at = 1; at < order.length; at += 1) {
    expect(order[at - 1]!.compareDocumentPosition(order[at]!) & Node.DOCUMENT_POSITION_FOLLOWING).toBeTruthy();
  }
  const diagToggle = screen.getByRole("button", { name: "Service & diagnostics" });
  expect(diagToggle).toHaveAttribute("aria-expanded", "false");
  expect(screen.queryByRole("group", { name: "Service" })).toBeNull();
  await user.click(diagToggle);
  expect(diagToggle).toHaveAttribute("aria-expanded", "true");
  const card = await screen.findByRole("group", { name: "Service" });
  expect(within(card).getByText("Running · 0.42.1")).toBeVisible();
  expect(screen.getByRole("button", { name: "Repair database" })).toBeVisible();
  expect(screen.getByText("Device network")).toBeVisible();
});

it("keeps Storage & retention and TelemetryForm visible and enabled when navigating from a selected project", async () => {
  const user = userEvent.setup();
  window.location.hash = "#/settings/maintenance?project=mock%3Ap-app&checkout=p-app";
  render(<SettingsScopeProvider section="maintenance"><MaintenanceSection /></SettingsScopeProvider>);
  expect(await screen.findByRole("heading", { name: "Storage & retention" })).toBeVisible();
  expect(screen.getByRole("spinbutton", { name: "Delete old browser artifacts in days" })).toBeEnabled();
  expect(screen.getByRole("spinbutton", { name: "Delete old rotated logs in days" })).toBeEnabled();
  expect(screen.queryByRole("spinbutton", { name: "Free disk space Crew needs" })).toBeNull();

  await user.click(screen.getByRole("button", { name: "OpenTelemetry export" }));
  expect(await screen.findByRole("form", { name: "OpenTelemetry export" })).toBeVisible();
  expect(screen.getByRole("textbox", { name: "Traces endpoint" })).toBeEnabled();
  expect(screen.getByText(/OTLP endpoints affect all projects in this environment\./)).toBeVisible();
  expect(screen.queryByText(/Choose one environment to configure its telemetry exports/)).toBeNull();
});

it("ignores the project selection after navigating from Providers & Models to System & Shortcuts", async () => {
  const user = userEvent.setup();
  mock.reset("default");
  window.location.hash = "#/settings/providers?project=mock%3Ap-app&checkout=p-app";
  render(<RoutedSettings />);
  expect(await screen.findByRole("button", { name: "Project scope: orbyn-engineering-app" })).toBeEnabled();
  await user.click(within(screen.getByRole("navigation", { name: "Settings sections" })).getByRole("link", { name: "System & Shortcuts" }));
  expect(await screen.findByRole("heading", { name: "Storage & retention" })).toBeVisible();
  expect(screen.queryByRole("button", { name: /^Project scope:/ })).toBeNull();
  expect(screen.getByRole("spinbutton", { name: "Delete old browser artifacts in days" })).toBeEnabled();
  await user.click(screen.getByRole("button", { name: "OpenTelemetry export" }));
  expect(await screen.findByRole("form", { name: "OpenTelemetry export" })).toBeVisible();
  expect(screen.getByRole("textbox", { name: "Traces endpoint" })).toBeEnabled();
});

it("redirects retired #/settings/about and #/settings/about/triage routes to System & Shortcuts", async () => {
  window.location.hash = "#/settings/about/triage";
  render(<RoutedSettings />);
  expect(await screen.findByRole("heading", { level: 1, name: "System & Shortcuts" })).toBeInTheDocument();
  await waitFor(() => expect(window.location.hash).toBe("#/settings/maintenance/triage"));
  expect(await screen.findByRole("button", { name: "Start triage" })).toBeVisible();
});

it("rolls back app_update_mode if background_update_checks write fails, and surfaces sync mismatch + Continue threads errors on no-channel builds", async () => {
  const user = userEvent.setup();
  const failSettings = vi.spyOn(api, "updateSettings").mockRejectedValueOnce(new ApiFailure("internal", "Settings disk full.", 500));
  const first = render(<MaintenanceSection />);
  const manual = await screen.findByRole("radio", { name: "Manual" });
  await waitFor(() => expect(manual).toBeEnabled());
  await user.click(manual);
  expect(await screen.findByRole("alert")).toHaveTextContent("Settings disk full.");
  const prefEdits = wireWrites()
    .filter((call) => call.path === "/api/settings/preferences")
    .map((call) => (call.body as { edits?: { app_update_mode?: { value?: string } } })?.edits?.app_update_mode?.value);
  expect(prefEdits).toEqual(["off", "notify"]);
  failSettings.mockRestore();
  first.unmount();

  // Out-of-sync state (background_update_checks=false while app_update_mode=notify) shows note and re-clicking Manual syncs both.
  await api.updateSettings((current) => ({ ...current, background_update_checks: false }));
  const second = render(<MaintenanceSection />);
  expect(await screen.findByText("Update settings are out of sync; pick a mode to save both.")).toBeVisible();
  const manualSynced = screen.getByRole("radio", { name: "Manual" });
  await waitFor(() => expect(manualSynced).toBeEnabled());
  await user.click(manualSynced);
  await waitFor(() => expect(screen.queryByText("Update settings are out of sync; pick a mode to save both.")).toBeNull());
  second.unmount();

  // Continue threads after an update save failure stays visible even when the build has no update channel.
  mock.patchUpdates({ app: { ...mock.updates.app, unconfigured: true, blocked_reason: "This build has no update channel." } });
  await useWorkspace.getState().refreshUpdates();
  mock.fail("/api/settings/preferences", 1, 500, "internal", "Couldn't save preference.", "PUT");
  render(<MaintenanceSection />);
  const toggle = await screen.findByRole("switch", { name: "Continue threads after an update" });
  await waitFor(() => expect(toggle).toBeEnabled());
  await user.click(toggle);
  expect(await screen.findByRole("alert")).toHaveTextContent("Couldn't save preference.");
});
