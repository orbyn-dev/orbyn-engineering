import { render, screen, waitFor } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { useUi } from "../../product/state/ui";
import { useWorkspace } from "../../product/state/workspace";
import { installMockFetch } from "../../test-support";
import { api } from "./api";
import * as panelRegistry from "./pages/pluginPanelRegistry";
import { PluginsPage } from "./PluginsPage";
import { resetPluginsStore, usePluginsStore } from "./state/pluginsStore";

async function waitForOverviewSettled() {
  await waitFor(() => {
    expect(usePluginsStore.getState().loading).toBe(false);
    expect(usePluginsStore.getState().overview).not.toBeNull();
  });
}

describe("Plugin detail availability & boundary", () => {
  beforeEach(() => {
    resetPluginsStore();
    useUi.setState(useUi.getInitialState(), true);
    useWorkspace.setState(useWorkspace.getInitialState(), true);
    installMockFetch();
  });

  afterEach(() => {
    resetPluginsStore();
    vi.restoreAllMocks();
  });

  it("renders identical DOM for ready/eligible built-ins and shows role=status banner only for non-ready availability with reason", async () => {
    const norm = (html: string) => html.replaceAll(/_r_[a-z0-9]+_/g, "_r_id_");
    const baseline = render(<PluginsPage plugin="labs" />);
    expect(await screen.findByRole("heading", { name: "Labs" })).toBeVisible();
    await waitForOverviewSettled();
    const baselineHtml = norm(baseline.container.innerHTML);
    baseline.unmount();

    const baseOverview = usePluginsStore.getState().overview!;
    const setLabs = (patch: Partial<(typeof baseOverview.plugins)[number]>) => {
      const next = {
        ...baseOverview,
        plugins: baseOverview.plugins.map((p) => (p.id === "labs" ? { ...p, ...patch } : p)),
      };
      usePluginsStore.setState({ overview: next });
      vi.spyOn(api, "pluginsOverview").mockResolvedValue(next);
    };
    for (const availability of ["eligible", "ready"] as const) {
      setLabs({ client_view: "labs.overview", availability });
      const view = render(<PluginsPage plugin="labs" />);
      expect(await screen.findByRole("heading", { name: "Labs" })).toBeVisible();
      expect(norm(view.container.innerHTML)).toBe(baselineHtml);
      view.unmount();
    }

    setLabs({
      client_view: "labs.overview",
      availability: "unavailable",
      unavailable_reason: "Labs capability disabled by workspace policy.",
    });
    render(<PluginsPage plugin="labs" />);
    expect(await screen.findByRole("heading", { name: "Labs" })).toBeVisible();
    expect(screen.getByRole("status")).toHaveTextContent(
      "Labs capability disabled by workspace policy.",
    );
    expect(screen.getByRole("switch", { name: "Context window indicator" })).toBeVisible();
  });

  it("PluginPanelBoundary falls back to LEGACY_PANEL_BY_ID on client_view render error and guards missing fallbacks", async () => {
    const errorSpy = vi.spyOn(console, "error").mockImplementation(() => {});
    vi.spyOn(panelRegistry, "resolvePluginPanel").mockReturnValue({
      Component: () => {
        throw new Error("boom from view panel");
      },
      source: "client_view",
      availability: "ready",
      unavailableReason: null,
    });
    const fallbackView = render(<PluginsPage plugin="labs" />);
    expect(await screen.findByRole("heading", { name: "Labs" })).toBeVisible();
    fallbackView.unmount();

    render(<PluginsPage plugin="unknown_view_plugin" />);
    expect(await screen.findByRole("status")).toHaveTextContent(
      /Unable to render plugin panel for “unknown_view_plugin”/,
    );
    expect(screen.getByRole("link", { name: "Back to Plugins" })).toHaveAttribute(
      "href",
      "#/plugins",
    );
    errorSpy.mockRestore();
  });
});
