import { act, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { SettingsSection } from "../../../product/state/route";
import { installMockFetch } from "../../../test-support";
import { SettingsPage } from "../SettingsPage";
import * as panelRegistry from "./settingsPanelRegistry";
import {
  isKernelSettingsPanelsEnabled,
  LEGACY_SETTINGS_VIEWS,
  MIGRATED_SETTINGS_PANELS,
  resolveSettingsSectionPanel,
  setKernelSettingsPanelsEnabledForTest,
  SETTINGS_PANEL_REGISTRY,
} from "./settingsPanelRegistry";

const MIGRATED_SECTIONS = [
  "general",
  "chat",
  "diffs",
  "worktrees",
  "source-control",
  "tasks",
  "threads",
  "about",
  "archive",
  "keybindings",
  "browser",
  "labs",
  "tools",
] as const satisfies readonly SettingsSection[];

const DIRECT_SECTIONS = [
  "account",
  "crew",
  "appearance",
  "providers",
  "connections",
  "secrets",
  "projects",
  "maintenance",
] as const satisfies readonly SettingsSection[];

const DOM_PARITY_SECTIONS: readonly SettingsSection[] = [
  "about",
  "general",
  "chat",
  "threads",
  "tools",
  "browser",
  "labs",
];

const normalizeReactIds = (html: string) => html.replaceAll(/_r_[a-z0-9]+_/g, "_r_id_");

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
    setKernelSettingsPanelsEnabledForTest(null);
  });

  afterEach(() => {
    setKernelSettingsPanelsEnabledForTest(null);
    vi.restoreAllMocks();
  });

  it("registers all 13 low-risk sections with stable settings.<section>.v1 clientView IDs", () => {
    expect(MIGRATED_SETTINGS_PANELS).toHaveLength(13);
    for (const section of MIGRATED_SECTIONS) {
      const clientView = `settings.${section}.v1`;
      expect(SETTINGS_PANEL_REGISTRY.byClientView.get(clientView)).toBe(LEGACY_SETTINGS_VIEWS[section]);

      const viaRegistry = resolveSettingsSectionPanel(section, { useRegistry: true });
      const viaClientView = resolveSettingsSectionPanel(section, { useRegistry: true, clientView });
      const viaLegacy = resolveSettingsSectionPanel(section, { useRegistry: false });

      expect(viaRegistry).toEqual({
        Component: LEGACY_SETTINGS_VIEWS[section],
        fallback: LEGACY_SETTINGS_VIEWS[section],
        isRegistryBacked: true,
      });
      expect(viaClientView).toEqual(viaRegistry);
      expect(viaLegacy).toEqual({
        Component: LEGACY_SETTINGS_VIEWS[section],
        fallback: LEGACY_SETTINGS_VIEWS[section],
        isRegistryBacked: false,
      });
    }
  });

  it("keeps the 8 higher-risk sections direct on LEGACY_SETTINGS_VIEWS even with a migrated clientView", () => {
    for (const section of DIRECT_SECTIONS) {
      const resolved = resolveSettingsSectionPanel(section);
      const withClientView = resolveSettingsSectionPanel(section, {
        useRegistry: true,
        clientView: "settings.general.v1",
      });
      expect(resolved.isRegistryBacked).toBe(false);
      expect(resolved.Component).toBe(LEGACY_SETTINGS_VIEWS[section]);
      expect(resolved.fallback).toBe(LEGACY_SETTINGS_VIEWS[section]);
      expect(withClientView).toEqual(resolved);
      expect(SETTINGS_PANEL_REGISTRY.resolveById(section)).toBeNull();
    }
  });

  it("reverts all 13 migrated panels to LEGACY_SETTINGS_VIEWS when disabled via rollback toggle", () => {
    expect(isKernelSettingsPanelsEnabled()).toBe(true);
    setKernelSettingsPanelsEnabledForTest(false);
    expect(isKernelSettingsPanelsEnabled()).toBe(false);

    for (const section of MIGRATED_SECTIONS) {
      const resolved = resolveSettingsSectionPanel(section);
      expect(resolved.isRegistryBacked).toBe(false);
      expect(resolved.Component).toBe(LEGACY_SETTINGS_VIEWS[section]);
      expect(resolved.fallback).toBe(LEGACY_SETTINGS_VIEWS[section]);
    }

    setKernelSettingsPanelsEnabledForTest(null);
    expect(isKernelSettingsPanelsEnabled()).toBe(true);
    expect(resolveSettingsSectionPanel("general").isRegistryBacked).toBe(true);
  });

  it.each(DOM_PARITY_SECTIONS)(
    "renders byte-identical DOM for %s with registry enabled vs disabled",
    async (section) => {
      setKernelSettingsPanelsEnabledForTest(false);
      const legacy = render(<SettingsPage section={section} onClose={() => undefined} />);
      await settleAsyncRender();
      const legacyHtml = normalizeReactIds(legacy.container.innerHTML);
      legacy.unmount();

      installMockFetch();
      setKernelSettingsPanelsEnabledForTest(true);
      const registry = render(<SettingsPage section={section} onClose={() => undefined} />);
      await settleAsyncRender();
      const registryHtml = normalizeReactIds(registry.container.innerHTML);
      registry.unmount();

      expect(registryHtml).toBe(legacyHtml);
    },
  );

  it("catches a registry panel render throw, renders fallback without losing search state, and resets on section change", async () => {
    const errorSpy = vi.spyOn(console, "error").mockImplementation(() => {});
    const BrokenPanel = () => {
      throw new Error("simulated kernel settings panel crash");
    };
    const FallbackPanel = () => <div data-testid="legacy-fallback-panel">Legacy fallback rendered</div>;
    const HealthyPanel = () => <div data-testid="healthy-next-panel">Next section rendered</div>;

    let failAbout = true;
    vi.spyOn(panelRegistry, "resolveSettingsSectionPanel").mockImplementation((section) => {
      if (section === "about") {
        return {
          Component: failAbout ? BrokenPanel : HealthyPanel,
          fallback: FallbackPanel,
          isRegistryBacked: true,
        };
      }
      return {
        Component: HealthyPanel,
        fallback: LEGACY_SETTINGS_VIEWS[section],
        isRegistryBacked: true,
      };
    });

    const view = render(<SettingsPage section="about" onClose={() => undefined} />);
    await settleAsyncRender();

    expect(screen.getByTestId("legacy-fallback-panel")).toBeVisible();

    const searchInput = screen.getByRole("searchbox", { name: "Search settings" });
    fireEvent.change(searchInput, { target: { value: "browser" } });
    expect(searchInput).toHaveValue("browser");

    // Re-render on the same failing section: fallback stays active and search state survives.
    view.rerender(<SettingsPage section="about" onClose={() => undefined} />);
    expect(screen.getByTestId("legacy-fallback-panel")).toBeVisible();
    expect(screen.getByRole("searchbox", { name: "Search settings" })).toHaveValue("browser");

    // Switching section resets the per-section boundary key cleanly.
    view.rerender(<SettingsPage section="general" onClose={() => undefined} />);
    await settleAsyncRender();
    expect(screen.getByTestId("healthy-next-panel")).toBeVisible();
    expect(screen.queryByTestId("legacy-fallback-panel")).toBeNull();
    expect(screen.getByRole("searchbox", { name: "Search settings" })).toHaveValue("browser");

    // Returning to the previously failed section after recovery renders the healthy panel.
    failAbout = false;
    view.rerender(<SettingsPage section="about" onClose={() => undefined} />);
    await settleAsyncRender();
    expect(screen.getByTestId("healthy-next-panel")).toBeVisible();

    view.unmount();
    errorSpy.mockRestore();
  });

  it("keeps SettingsPage mounted and preserves search state when both primary and fallback throw", async () => {
    const errorSpy = vi.spyOn(console, "error").mockImplementation(() => {});
    const AlwaysBroken = () => {
      throw new Error("simulated double crash");
    };
    vi.spyOn(panelRegistry, "resolveSettingsSectionPanel").mockReturnValue({
      Component: AlwaysBroken,
      fallback: AlwaysBroken,
      isRegistryBacked: true,
    });

    const view = render(<SettingsPage section="about" onClose={() => undefined} />);
    await settleAsyncRender();

    expect(screen.getByRole("region", { name: "Settings" })).toBeVisible();
    expect(screen.getByRole("status")).toHaveTextContent(/Unable to render “About” settings right now\./);

    const searchInput = screen.getByRole("searchbox", { name: "Search settings" });
    fireEvent.change(searchInput, { target: { value: "theme" } });
    view.rerender(<SettingsPage section="about" onClose={() => undefined} />);
    expect(screen.getByRole("searchbox", { name: "Search settings" })).toHaveValue("theme");
    expect(screen.getByRole("status")).toHaveAttribute("data-settings-panel-fallback", "unavailable");

    view.unmount();
    errorSpy.mockRestore();
  });
});
