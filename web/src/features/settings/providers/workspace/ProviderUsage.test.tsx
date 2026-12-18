import { render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { beforeEach, describe, expect, it } from "vitest";
import type { MockApi } from "../../../../../mock/api";
import { useWorkspace } from "../../../../product/state/workspace";
import { installMockFetch } from "../../../../test-support";
import { wire } from "../../../../wire.test-support";
import { ProvidersSection } from "../Providers";

/** provider-usage: four separate readings from the existing usage and limits endpoints, no fabricated numbers. */
let mock: MockApi;
beforeEach(async () => {
  mock = installMockFetch();
  mock.reset("limits");
  await useWorkspace.getState().refreshEngines();
});

describe("provider usage", () => {
  it("provider-usage: four readings keep their own window, evidence and coverage; unknown billing is named", async () => {
    const user = userEvent.setup();
    render(<ProvidersSection />);
    await screen.findByRole("table", { name: "Providers" });
    await user.click(await screen.findByRole("button", { name: "Codex" }));
    await user.click(await screen.findByRole("tab", { name: "Usage" }));
    await user.click(await screen.findByText("Details", { selector: "summary" }));

    const table = await screen.findByRole("table", { name: "Usage readings" });
    const row = (label: string) => within(table).getByText(label, { selector: "b" }).closest("tr") as HTMLElement;
    await waitFor(() => expect(within(row("Session totals")).getByText(/1,800,000 tokens · 79% cache hit/)).toBeVisible());
    expect(within(row("Session totals")).getByText("Measured")).toBeVisible();
    expect(within(row("Session totals")).getByText(/This device/)).toBeVisible();
    // Limits come from the provider's own report, with its window and reset time.
    expect(within(row("Limits")).getByText("7 days 62% used")).toBeVisible();
    expect(within(row("Limits")).getByText("Reported")).toBeVisible();
    // Cost is an estimate from a rate card here; no reported charge exists, so nothing claims one.
    expect(within(row("Account cost")).getByText("$2.1000")).toBeVisible();
    expect(within(row("Account cost")).getByText("Estimated")).toBeVisible();
    expect(within(row("Account cost")).queryByText("Reported")).toBeNull();
    // Billing mode is unknown in the matrix: the reading says Unknown and the UI calls no figure a provider statement.
    expect(within(row("Billing source")).getByText("Unknown · rate-card estimate")).toBeVisible();
    expect(within(row("Billing source")).getAllByText("Unknown").length).toBeGreaterThan(0);

    expect(screen.getByText("2 of 2 readings")).toBeVisible();
    expect(screen.getByText("Billing mode")).toBeVisible();
    expect(screen.getByRole("link", { name: "Open full Usage" })).toHaveAttribute("href", "#/usage");

    // Refresh usage asks the service for a real refresh (POST /api/usage/refresh), not just the cached read.
    const writesBefore = wire().filter((call) => call.method === "POST" && call.path.startsWith("/api/usage/refresh")).length;
    await user.click(screen.getAllByRole("button", { name: "Refresh usage" })[0]!);
    await waitFor(() => expect(wire().filter((call) => call.method === "POST" && call.path.startsWith("/api/usage/refresh")).length).toBeGreaterThan(writesBefore));
  });

  it("provider-usage: a provider with no usage route or limit report shows Unavailable, never zero", async () => {
    mock.reset("providers");
    await useWorkspace.getState().refreshEngines();
    const user = userEvent.setup();
    render(<ProvidersSection />);
    await screen.findByRole("table", { name: "Providers" });
    await user.click(await screen.findByRole("button", { name: "Custom adapter" }));
    await user.click(await screen.findByRole("tab", { name: "Usage" }));
    await user.click(await screen.findByText("Details", { selector: "summary" }));
    const table = await screen.findByRole("table", { name: "Usage readings" });
    const row = (label: string) => within(table).getByText(label, { selector: "b" }).closest("tr") as HTMLElement;
    await waitFor(() => expect(within(row("Session totals")).getAllByText("Unavailable").length).toBeGreaterThan(0));
    expect(within(row("Limits")).getByText(/Unavailable — /)).toBeVisible();
    expect(within(row("Account cost")).getAllByText("Unavailable").length).toBeGreaterThan(0);
    // A provider with no usage route or billing evidence shows a single calm muted line instead of a spec callout.
    expect(screen.getByText("Usage reporting isn’t available for this provider.")).toBeVisible();
    expect(screen.queryByText("No cost or usage claims")).toBeNull();
  });

  it("provider-usage: a provider-reported charge replaces the rate-card estimate; billing source stays separate and unknown when the matrix does not declare it", async () => {
    mock.reset("providers-usage-reported");
    await useWorkspace.getState().refreshEngines();
    const user = userEvent.setup();
    render(<ProvidersSection />);
    await screen.findByRole("table", { name: "Providers" });
    await user.click(await screen.findByRole("button", { name: "Codex" }));
    await user.click(await screen.findByRole("tab", { name: "Usage" }));
    await user.click(await screen.findByText("Details", { selector: "summary" }));
    const table = await screen.findByRole("table", { name: "Usage readings" });
    const row = (label: string) => within(table).getByText(label, { selector: "b" }).closest("tr") as HTMLElement;
    // The service reported a charge: it replaces the estimate in the figure and keeps both evidences named.
    await waitFor(() => expect(within(row("Account cost")).getAllByText("Reported").length).toBeGreaterThan(0));
    expect(within(row("Account cost")).getAllByText("$2.1000 reported · $2.1000 estimated").length).toBeGreaterThan(0);
    expect(within(row("Account cost")).getAllByText("Estimated").length).toBeGreaterThan(0);
    expect(screen.getByText(/Reported charge · replaces the \$2\.1000 estimate/)).toBeVisible();
    // Billing mode is still whatever the matrix declares: Codex is Unknown, so no API-key claim is made.
    expect(within(row("Billing source")).getByText("Unknown · provider-reported charges")).toBeVisible();
    expect(within(row("Billing source")).getAllByText("Unknown").length).toBeGreaterThan(0);
  });
});
