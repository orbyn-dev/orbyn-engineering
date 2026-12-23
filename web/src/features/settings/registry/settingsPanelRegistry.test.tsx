import { act, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { SettingsSection } from "../../../product/state/route";
import { installMockFetch } from "../../../test-support";
import { SettingsPage } from "../SettingsPage";
import * as panelRegistry from "./settingsPanelRegistry";
import {
  resolveSettingsSectionPanel,
  SETTINGS_PANELS,
  SETTINGS_PANEL_REGISTRY,
  SETTINGS_VIEWS,
} from "./settingsPanelRegistry";

const ALL_SECTIONS: readonly SettingsSection[] = [
  "general",
  "account",
  "appearance",
  "chat",
  "keybindings",
  "providers",
  "projects",
  "source-control",
  "crew",
  "secrets",
  "maintenance",
];

async function settleAsyncRender() {
  await act(async () => {
    for (let i = 0; i < 6; i += 1) {
      await Promise.resolve();
    }
  });
}

describe("settingsPanelRegistry", () => {
  beforeEach(() => {
    installMockFetch();
    window.location.hash = "";
    Element.prototype.scrollIntoView = vi.fn();
  });

  afterEach(() => {
    vi.restoreAllMocks();
  });

  it("keeps one compiled table for all 11 sections", () => {
    expect(SETTINGS_PANELS).toHaveLength(ALL_SECTIONS.length);
    expect(SETTINGS_PANELS.map((entry) => entry.id).sort()).toEqual([...ALL_SECTIONS].sort());
    for (const section of ALL_SECTIONS) {
      const resolved = resolveSettingsSectionPanel(section);
      expect(resolved).toEqual({
        Component: SETTINGS_VIEWS[section],
        isRegistryBacked: true,
      });
      expect(SETTINGS_PANEL_REGISTRY.resolveById(section)).toBe(SETTINGS_VIEWS[section]);
    }
  });

  it("catches a panel render throw once without double-rendering, preserves search state, and resets on section change", async () => {
    const errorSpy = vi.spyOn(console, "error").mockImplementation(() => {});
    const renderCount = vi.fn();
    const BrokenPanel = () => {
      renderCount();
      throw new Error("simulated settings panel crash");
    };
    const HealthyPanel = () => <div data-testid="healthy-next-panel">Next section rendered</div>;

    let failMaintenance = true;
    vi.spyOn(panelRegistry, "resolveSettingsSectionPanel").mockImplementation((section) => ({
      Component: section === "maintenance" && failMaintenance ? BrokenPanel : HealthyPanel,
      isRegistryBacked: true,
    }));

    const view = render(<SettingsPage section="maintenance" onClose={() => undefined} />);
    await settleAsyncRender();

    expect(screen.getByRole("region", { name: "Settings" })).toBeVisible();
    expect(screen.getByRole("status")).toHaveTextContent(/Unable to render “System & About” settings right now\./);
    expect(screen.getByRole("status")).toHaveAttribute("data-settings-panel-fallback", "unavailable");
    const callsAfterCrash = renderCount.mock.calls.length;

    const searchInput = screen.getByRole("searchbox", { name: "Search settings" });
    fireEvent.change(searchInput, { target: { value: "browser" } });
    expect(searchInput).toHaveValue("browser");

    view.rerender(<SettingsPage section="maintenance" onClose={() => undefined} />);
    expect(screen.getByRole("status")).toHaveAttribute("data-settings-panel-fallback", "unavailable");
    expect(screen.getByRole("searchbox", { name: "Search settings" })).toHaveValue("browser");
    expect(renderCount).toHaveBeenCalledTimes(callsAfterCrash);

    view.rerender(<SettingsPage section="general" onClose={() => undefined} />);
    await settleAsyncRender();
    expect(screen.getByTestId("healthy-next-panel")).toBeVisible();
    expect(screen.queryByRole("status")).toBeNull();
    expect(screen.getByRole("searchbox", { name: "Search settings" })).toHaveValue("browser");

    failMaintenance = false;
    view.rerender(<SettingsPage section="maintenance" onClose={() => undefined} />);
    await settleAsyncRender();
    expect(screen.getByTestId("healthy-next-panel")).toBeVisible();

    view.unmount();
    errorSpy.mockRestore();
  });
});
