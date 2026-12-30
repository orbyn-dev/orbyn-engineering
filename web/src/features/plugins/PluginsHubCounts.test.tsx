import { render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { PluginsOverview } from "../../api/types";
import { installMockFetch } from "../../test-support";
import { PluginsPage } from "./PluginsPage";
import { resetPluginsStore } from "./state/pluginsStore";

const EXPECTED_EMPTY_TABS = ["All", "Built-in", "Beta", "Installed"] as const;

function expectTabsWithoutCounts(container: HTMLElement) {
  expect(container.querySelectorAll(".plugins-tab-count")).toHaveLength(0);
  for (const label of EXPECTED_EMPTY_TABS) {
    const tab = screen.getByRole("tab", { name: label });
    expect(tab).toHaveTextContent(label);
    expect(tab.textContent?.trim()).toBe(label);
  }
}

function expectTabsWithCounts(expected: readonly [string, number][]) {
  for (const [label, count] of expected) {
    const full = `${label} ${count}`;
    const tab = screen.getByRole("tab", { name: full });
    expect(tab.textContent?.replace(/\s+/g, " ").trim()).toBe(full);
  }
}

function createGate() {
  let resolveGate!: () => void;
  const promise = new Promise<void>((resolve) => {
    resolveGate = resolve;
  });
  return { promise, release: () => resolveGate() };
}

describe("UX-700: Plugins hub unknown, empty, populated, and stale counts", () => {
  let mock: ReturnType<typeof installMockFetch>;

  beforeEach(() => {
    resetPluginsStore();
    mock = installMockFetch();
    window.location.hash = "#/plugins";
  });

  afterEach(() => {
    resetPluginsStore();
    vi.restoreAllMocks();
  });

  it("omits numeric zero totals during initial loading and initial failure, then shows populated counts on Retry", async () => {
    const user = userEvent.setup();
    const baseFetch = globalThis.fetch;
    const firstGate = createGate();
    let interceptedFirst = false;

    vi.stubGlobal(
      "fetch",
      vi.fn(async (input: RequestInfo | URL, init?: RequestInit) => {
        if (!interceptedFirst && String(input).includes("/api/plugins")) {
          interceptedFirst = true;
          await firstGate.promise;
        }
        return baseFetch(input, init);
      }),
    );

    mock.fail("/api/plugins", 1, 503, "plugins_unavailable", "Catalog unavailable.");
    const { container } = render(<PluginsPage />);

    await waitFor(() => expect(interceptedFirst).toBe(true));
    expect(screen.getByRole("status")).toHaveTextContent("Loading plugins…");
    expectTabsWithoutCounts(container);
    expect(screen.queryByText("No matching plugins")).toBeNull();
    expect(screen.queryByText(/0 installed/i)).toBeNull();

    firstGate.release();

    const alert = await screen.findByRole("alert");
    expect(alert).toHaveAttribute("data-plugins-error", "overview");
    expect(alert).not.toHaveAttribute("data-plugins-stale");
    expect(alert).toHaveTextContent("Catalog unavailable.");
    expectTabsWithoutCounts(container);
    expect(screen.queryByText("No matching plugins")).toBeNull();
    expect(screen.queryByText(/0 installed/i)).toBeNull();

    const retryBtn = within(alert).getByRole("button", { name: "Retry" });
    expect(retryBtn).toBeEnabled();
    await user.click(retryBtn);

    expect(await screen.findByRole("region", { name: "Built-in" })).toBeVisible();
    expect(screen.queryByRole("alert")).toBeNull();
    expectTabsWithCounts([
      ["All", 13],
      ["Built-in", 6],
      ["Beta", 1],
      ["Installed", 6],
    ]);
  });

  it("shows genuine zero counts for a confirmed empty catalog after retry while preserving tab selection and recovery focus", async () => {
    const user = userEvent.setup();
    const baseOverview = mock.handle("GET", "/api/plugins").body as PluginsOverview;
    const emptyOverview: PluginsOverview = { ...baseOverview, plugins: [] };

    mock.fail("/api/plugins", 1, 500, "internal", "Initial catalog read failed.");

    const baseFetch = globalThis.fetch;
    const retryGate = createGate();
    let pluginCalls = 0;
    let retryPaused = false;

    vi.stubGlobal(
      "fetch",
      vi.fn(async (input: RequestInfo | URL, init?: RequestInit) => {
        if (String(input).includes("/api/plugins")) {
          pluginCalls += 1;
          if (pluginCalls >= 2) {
            retryPaused = true;
            await retryGate.promise;
            return new Response(JSON.stringify(emptyOverview), { status: 200 });
          }
        }
        return baseFetch(input, init);
      }),
    );

    const { container } = render(<PluginsPage />);

    const alert = await screen.findByRole("alert");
    expect(alert).toHaveTextContent("Initial catalog read failed.");
    expectTabsWithoutCounts(container);

    const installedTab = screen.getByRole("tab", { name: "Installed" });
    await user.click(installedTab);
    expect(installedTab).toHaveAttribute("aria-selected", "true");
    expect(screen.queryByText(/0 installed/i)).toBeNull();

    within(alert).getByRole("button", { name: "Retry" }).focus();
    await user.keyboard("{Enter}");
    await waitFor(() => expect(retryPaused).toBe(true));

    // While retry is in flight, selection stays on Installed and counts remain omitted.
    expect(screen.getByRole("tab", { name: "Installed" })).toHaveAttribute("aria-selected", "true");
    expectTabsWithoutCounts(container);

    retryGate.release();

    await waitFor(() => expect(screen.queryByRole("alert")).toBeNull());
    expect(screen.getByRole("tab", { name: "Installed 0" })).toHaveAttribute("aria-selected", "true");
    expectTabsWithCounts([
      ["All", 0],
      ["Built-in", 0],
      ["Beta", 0],
      ["Installed", 0],
    ]);
    expect(screen.getByText(/0 installed · CLI tool servers/i)).toBeVisible();
    expect(screen.getByRole("heading", { level: 1, name: "Plugins" })).toHaveFocus();
    expect(screen.getByText("Plugins reloaded.")).toHaveAttribute("role", "status");

    await user.click(screen.getByRole("tab", { name: "All 0" }));
    expect(screen.getByText("No matching plugins")).toBeVisible();
  });

  it("preserves known totals and selection with a stale indication when refresh fails, and restores focus across repeat failure and recovery", async () => {
    const user = userEvent.setup();
    render(<PluginsPage />);

    await screen.findByRole("region", { name: "Built-in" });
    await user.click(screen.getByRole("tab", { name: "Beta 1" }));
    expect(screen.getByRole("tab", { name: "Beta 1" })).toHaveAttribute("aria-selected", "true");
    expect(screen.getByRole("heading", { name: "Computer Use" })).toBeVisible();

    const baseFetch = globalThis.fetch;
    const refreshGate = createGate();
    let gateHit = false;

    vi.stubGlobal(
      "fetch",
      vi.fn(async (input: RequestInfo | URL, init?: RequestInit) => {
        if (!gateHit && String(input).includes("/api/plugins")) {
          gateHit = true;
          await refreshGate.promise;
        }
        return baseFetch(input, init);
      }),
    );

    mock.fail("/api/plugins", 1, 503, "plugins_unavailable", "Refresh failed.");
    const refreshBtn = screen.getByRole("button", { name: "Refresh" });
    refreshBtn.focus();
    await user.keyboard("{Enter}");

    await waitFor(() => expect(gateHit).toBe(true));
    expect(refreshBtn).toHaveAttribute("aria-disabled", "true");
    expect(refreshBtn).toHaveAttribute("aria-busy", "true");
    expect(refreshBtn).toHaveFocus();
    expect(screen.getByRole("tab", { name: "Beta 1" })).toHaveAttribute("aria-selected", "true");
    expectTabsWithCounts([
      ["All", 13],
      ["Built-in", 6],
      ["Beta", 1],
      ["Installed", 6],
    ]);

    refreshGate.release();

    const alert = await screen.findByRole("alert");
    expect(alert).toHaveAttribute("data-plugins-error", "overview");
    expect(alert).toHaveAttribute("data-plugins-stale", "true");
    expect(alert).toHaveTextContent("Refresh failed.");
    expect(alert).toHaveTextContent(/last loaded catalog.*stale/i);
    expect(refreshBtn).not.toHaveAttribute("aria-disabled");
    expect(refreshBtn).toHaveFocus();

    expect(screen.getByRole("tab", { name: "Beta 1" })).toHaveAttribute("aria-selected", "true");
    expect(screen.getByRole("heading", { name: "Computer Use" })).toBeVisible();
    expectTabsWithCounts([
      ["All", 13],
      ["Built-in", 6],
      ["Beta", 1],
      ["Installed", 6],
    ]);

    // Retry from stale error: repeat failure returns focus to Retry; success focuses heading and preserves Beta tab.
    mock.fail("/api/plugins", 1, 503, "plugins_unavailable", "Still unreachable.");
    within(alert).getByRole("button", { name: "Retry" }).focus();
    await user.keyboard("{Enter}");

    const repeatAlert = await screen.findByRole("alert");
    expect(repeatAlert).toHaveTextContent("Still unreachable.");
    expect(repeatAlert).toHaveAttribute("data-plugins-stale", "true");
    await waitFor(() => expect(within(repeatAlert).getByRole("button", { name: "Retry" })).toHaveFocus());
    expect(screen.getByRole("tab", { name: "Beta 1" })).toHaveAttribute("aria-selected", "true");

    await user.keyboard("{Enter}");
    await waitFor(() => expect(screen.queryByRole("alert")).toBeNull());
    expect(screen.getByRole("tab", { name: "Beta 1" })).toHaveAttribute("aria-selected", "true");
    expect(screen.getByRole("heading", { name: "Computer Use" })).toBeVisible();
    expect(screen.getByRole("heading", { level: 1, name: "Plugins" })).toHaveFocus();
    expect(screen.getByText("Plugins reloaded.")).toHaveAttribute("role", "status");
  });

  it("preserves user focus and tab selection when switching tabs while retry is in flight", async () => {
    const user = userEvent.setup();
    mock.fail("/api/plugins", 1, 503, "plugins_unavailable", "Catalog unavailable.");
    render(<PluginsPage />);

    const alert = await screen.findByRole("alert");
    const baseFetch = globalThis.fetch;
    const retryGate = createGate();
    let gateHit = false;

    vi.stubGlobal(
      "fetch",
      vi.fn(async (input: RequestInfo | URL, init?: RequestInit) => {
        if (!gateHit && String(input).includes("/api/plugins")) {
          gateHit = true;
          await retryGate.promise;
        }
        return baseFetch(input, init);
      }),
    );

    within(alert).getByRole("button", { name: "Retry" }).focus();
    await user.keyboard("{Enter}");
    await waitFor(() => expect(gateHit).toBe(true));

    const installedTab = screen.getByRole("tab", { name: "Installed" });
    await user.click(installedTab);
    expect(installedTab).toHaveFocus();
    expect(installedTab).toHaveAttribute("aria-selected", "true");

    retryGate.release();

    const recoveredTab = await screen.findByRole("tab", { name: "Installed 6" });
    expect(recoveredTab).toHaveAttribute("aria-selected", "true");
    expect(recoveredTab).toHaveFocus();
    expect(screen.getByRole("region", { name: "Installed & External" })).toBeVisible();
  });

  it("shows toggle errors on a loaded catalog without marking counts as stale", async () => {
    const user = userEvent.setup();
    const { container } = render(<PluginsPage />);

    const voiceSwitch = await screen.findByRole("switch", { name: "Enable Streaming Voice" });
    expect(voiceSwitch).not.toBeChecked();

    mock.fail("/api/plugins/streaming_voice", 1, 500, "toggle_failed", "Could not toggle Streaming Voice.", "PUT");
    await user.click(voiceSwitch);

    const alert = await screen.findByRole("alert");
    expect(alert).toHaveTextContent("Could not toggle Streaming Voice.");
    expect(alert).not.toHaveAttribute("data-plugins-stale");
    expect(container.querySelector(".plugins-banner-note")).toBeNull();
    expect(screen.queryByText(/last loaded catalog.*stale/i)).toBeNull();
    expect(voiceSwitch).not.toBeChecked();
  });
});
