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

const ALL_SECTIONS: readonly SettingsSection[] = [
  "general",
  "account",
  "connections",
  "appearance",
  "chat",
  "diffs",
  "keybindings",
  "providers",
  "tools",
  "threads",
  "tasks",
  "projects",
  "source-control",
  "worktrees",
  "browser",
  "crew",
  "secrets",
  "maintenance",
  "labs",
  "about",
  "archive",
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

  it("keeps one compiled table for all 21 sections and stable clientView IDs for the 13 migrated panels", () => {
    expect(SETTINGS_PANELS).toHaveLength(ALL_SECTIONS.length);
    expect(SETTINGS_PANELS.map((entry) => entry.id).sort()).toEqual([...ALL_SECTIONS].sort());
    for (const section of ALL_SECTIONS) {
      const resolved = resolveSettingsSectionPanel(section);
      expect(resolved).toEqual({
        Component: SETTINGS_VIEWS[section],
        fallback: SETTINGS_VIEWS[section],
        isRegistryBacked: true,
      });
      expect(SETTINGS_PANEL_REGISTRY.resolveById(section)).toBe(SETTINGS_VIEWS[section]);
    }
    for (const section of MIGRATED_SECTIONS) {
      expect(SETTINGS_PANEL_REGISTRY.byClientView.get(`settings.${section}.v1`)).toBe(SETTINGS_VIEWS[section]);
    }
  });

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
        fallback: SETTINGS_VIEWS[section],
        isRegistryBacked: true,
      };
    });

    const view = render(<SettingsPage section="about" onClose={() => undefined} />);
    await settleAsyncRender();

    expect(screen.getByTestId("legacy-fallback-panel")).toBeVisible();

    const searchInput = screen.getByRole("searchbox", { name: "Search settings" });
    fireEvent.change(searchInput, { target: { value: "browser" } });
    expect(searchInput).toHaveValue("browser");

    view.rerender(<SettingsPage section="about" onClose={() => undefined} />);
    expect(screen.getByTestId("legacy-fallback-panel")).toBeVisible();
    expect(screen.getByRole("searchbox", { name: "Search settings" })).toHaveValue("browser");

    view.rerender(<SettingsPage section="general" onClose={() => undefined} />);
    await settleAsyncRender();
    expect(screen.getByTestId("healthy-next-panel")).toBeVisible();
    expect(screen.queryByTestId("legacy-fallback-panel")).toBeNull();
    expect(screen.getByRole("searchbox", { name: "Search settings" })).toHaveValue("browser");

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
