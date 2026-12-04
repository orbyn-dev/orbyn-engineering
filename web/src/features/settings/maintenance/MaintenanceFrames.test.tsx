import { render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import type { MockApi } from "../../../../mock/api";
import { useUi } from "../../../product/state/ui";
import { installMockFetch } from "../../../test-support";
import { SettingsScopeProvider } from "../rows/SettingsScopeContext";
import { MaintenanceSection } from "./Maintenance";
import { TelemetryGroup } from "./Telemetry";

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
  expect(screen.getByText(/^Send traces, metrics, and logs to an OTLP HTTP receiver\./)).toBeVisible();
  expect(screen.getByText(/Restart the server to apply\. Environment variables override these settings\.$/)).toBeVisible();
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

it("s-maintenance: Maintenance draws Diagnostics, Retention, OpenTelemetry export and App updates as groups, in the design's order", async () => {
  // Retention and OpenTelemetry belong to the all-projects scope, so the page is drawn inside its scope provider as Settings does.
  render(<SettingsScopeProvider section="maintenance"><MaintenanceSection /></SettingsScopeProvider>);
  const card = await screen.findByRole("group", { name: "Service" });
  expect(within(card).getByText("Running · 0.42.1")).toBeVisible();
  expect(screen.getByRole("button", { name: "Repair database" })).toBeVisible();
  const order = [
    await screen.findByRole("heading", { name: "Diagnostics" }),
    await screen.findByRole("heading", { name: "Retention" }),
    await screen.findByRole("heading", { name: "OpenTelemetry export" }),
    await screen.findByRole("heading", { name: "App updates" }),
  ];
  expect(await screen.findByText("Delete old browser artifacts")).toBeVisible();
  expect(screen.getByText("Delete old rotated logs")).toBeVisible();
  expect(screen.getByRole("button", { name: "Check for updates" })).toBeVisible();
  expect(screen.getByRole("radiogroup", { name: "Update track" })).toBeVisible();
  expect(screen.getByText("Look for updates while the app runs")).toBeVisible();
  for (let at = 1; at < order.length; at += 1) {
    expect(order[at - 1]!.compareDocumentPosition(order[at]!) & Node.DOCUMENT_POSITION_FOLLOWING).toBeTruthy();
  }
});
