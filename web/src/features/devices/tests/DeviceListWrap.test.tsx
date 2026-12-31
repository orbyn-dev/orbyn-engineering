import { readFileSync } from "node:fs";
import { join } from "node:path";
import { cleanup, render, screen, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, describe, expect, it, vi } from "vitest";
import { createDevicesMock, createDevicesPlannedMock, stateFixture } from "../../../../mock/devices";
import { useUi } from "../../../product/state/ui";
import { setViewportWidth } from "../../../test-support";
import { DevicesLivePreview } from "../DevicesLivePreview";
import { DevicesPanel } from "../DevicesPanel";
import { setDevicesApi } from "../api";
import type { Device, DeviceState } from "../contract";
import { setDevicesPlannedApi } from "../planned";

afterEach(() => {
  cleanup();
  setDevicesApi(null);
  setDevicesPlannedApi(null);
  useUi.setState({ devices: { open: [], active: null, names: {}, float: null } });
  vi.unstubAllGlobals();
});

const devicesCss = () => readFileSync(join(process.cwd(), "src/features/devices/devices.css"), "utf8");

function ruleBody(css: string, selector: string): string {
  return [...css.replace(/\/\*[\s\S]*?\*\//g, "").matchAll(/([^{}]+)\{([^{}]*)\}/g)]
    .filter(([, group = ""]) => group.split(",").some((part) => part.replace(/\s+/g, " ").trim() === selector))
    .map(([, , body = ""]) => body)
    .join(";");
}

function assertRowStructure(row: HTMLElement, options: { expectIcon: boolean; expectFoldable?: boolean }) {
  const icon = row.querySelector<SVGElement>(".dev-row-icon");
  if (options.expectIcon) expect(icon).not.toBeNull();
  else expect(icon).toBeNull();

  const main = row.querySelector<HTMLElement>(".dev-row-main");
  expect(main).not.toBeNull();
  const name = main!.querySelector<HTMLElement>(":scope > .dev-name");
  const metaGroup = main!.querySelector<HTMLElement>(":scope > .dev-row-meta");
  expect(name).not.toBeNull();
  expect(metaGroup).not.toBeNull();
  expect(metaGroup!.querySelector(".dev-meta")).not.toBeNull();
  expect(metaGroup!.querySelector(".dev-state")).not.toBeNull();
  if (options.expectFoldable !== undefined) {
    const pill = metaGroup!.querySelector(".native-status-pill");
    if (options.expectFoldable) expect(pill).toHaveTextContent("Foldable");
    else expect(pill).toBeNull();
  }
}

describe("UX-651 device list wrapping and metadata stacking", () => {
  it("defines flex-wrap, safe word breaking, container stacking, and focus outline inset for both lists in devices.css", () => {
    const css = devicesCss();
    const listRule = ruleBody(css, ".dev-list");
    const previewListRule = ruleBody(css, ".dvp-list");
    expect(listRule).toMatch(/\bwidth:\s*100%/);
    expect(listRule).toMatch(/\bcontainer-type:\s*inline-size\b/);
    expect(previewListRule).toMatch(/\bwidth:\s*100%/);
    expect(previewListRule).toMatch(/\bcontainer-type:\s*inline-size\b/);

    const rowRule = ruleBody(css, ".dev-row");
    expect(rowRule).toMatch(/\bdisplay:\s*flex\b/);
    expect(rowRule).not.toMatch(/grid-template-columns/);
    expect(rowRule).toMatch(/\bmin-width:\s*0\b/);
    expect(ruleBody(css, ".dev-row:focus-visible")).toMatch(/\boutline-offset:\s*-2px\b/);

    const mainRule = ruleBody(css, ".dev-row-main");
    expect(mainRule).toMatch(/\bdisplay:\s*flex\b/);
    expect(mainRule).toMatch(/\bflex-wrap:\s*wrap\b/);
    expect(mainRule).toMatch(/\bmin-width:\s*0\b/);

    const nameRule = ruleBody(css, ".dev-name");
    expect(nameRule).toMatch(/\bflex:\s*1 1 9rem\b/);
    expect(nameRule).toMatch(/\bmin-width:\s*0\b/);
    expect(nameRule).toMatch(/\boverflow-wrap:\s*break-word\b/);
    expect(nameRule).toMatch(/\bword-break:\s*normal\b/);
    expect(nameRule).not.toMatch(/overflow-wrap:\s*anywhere/);

    const metaGroupRule = ruleBody(css, ".dev-row-meta");
    expect(metaGroupRule).toMatch(/\bflex-wrap:\s*wrap\b/);
    expect(metaGroupRule).toMatch(/\bmax-width:\s*100%/);

    const rowMetaRule = ruleBody(css, ".dev-row .dev-meta");
    const rowStateRule = ruleBody(css, ".dev-row .dev-state");
    for (const rule of [rowMetaRule, rowStateRule]) {
      expect(rule).toMatch(/\bwhite-space:\s*normal\b/);
      expect(rule).toMatch(/\boverflow-wrap:\s*break-word\b/);
      expect(rule).toMatch(/\bword-break:\s*normal\b/);
    }

    expect(css).toMatch(
      /@container\s*\(max-width:\s*340px\)\s*\{[\s\S]*?\.dev-row-main\s*\{[^}]*flex-direction:\s*column;[^}]*align-items:\s*flex-start;[\s\S]*?\.dev-name\s*\{[^}]*flex:\s*0 0 auto;[^}]*width:\s*100%;/s,
    );
  });

  it.each([320, 390, 599])(
    "renders shared wrapping row structure for short names next to Not responding, foldable badges, and long names at %d px",
    async (width) => {
      setViewportWidth(width);
      const unbrokenLong = "x".repeat(64);
      const devices: Device[] = [
        { ...stateFixture("frozen", "android"), id: "android:ex0", name: "Example 0", foldable: true },
        { ...stateFixture("frozen", "android"), id: "android:ex3", name: "Example 3", foldable: false },
        { ...stateFixture("booted", "ios"), id: "ios:long", name: unbrokenLong, foldable: false },
      ];
      setDevicesApi(createDevicesMock({ devices }));
      setDevicesPlannedApi(createDevicesPlannedMock());

      const panel = render(<DevicesPanel />);
      const panelList = await screen.findByRole("list", { name: "Devices" });
      const panelRows = within(panelList).getAllByRole("button");
      expect(panelRows).toHaveLength(3);
      assertRowStructure(panelRows[0]!, { expectIcon: true, expectFoldable: true });
      assertRowStructure(panelRows[1]!, { expectIcon: true, expectFoldable: false });
      assertRowStructure(panelRows[2]!, { expectIcon: true, expectFoldable: false });

      expect(within(panelRows[0]!).getByText("Example 0")).toBeVisible();
      expect(within(panelRows[0]!).getByText("Not responding")).toHaveAttribute("data-state", "frozen");
      expect(within(panelRows[1]!).getByText("Example 3")).toBeVisible();
      expect(within(panelRows[1]!).getByText("Not responding")).toHaveAttribute("data-state", "frozen");
      expect(within(panelRows[2]!).getByText(`${"x".repeat(60)}…`)).toBeVisible();
      panel.unmount();

      render(<DevicesLivePreview frame="device-input-android" />);
      const previewList = await screen.findByRole("list", { name: "Devices" });
      const previewItems = within(previewList).getAllByRole("listitem");
      expect(previewItems.length).toBeGreaterThanOrEqual(2);
      for (const item of previewItems) {
        const row = item.querySelector<HTMLElement>(".dev-row");
        expect(row).not.toBeNull();
        assertRowStructure(row!, { expectIcon: false });
      }
    },
  );

  it("preserves device aliases, all status labels, and keyboard focus round-tripping in DevicesPanel", async () => {
    const user = userEvent.setup();
    const states: readonly { state: DeviceState; label: string }[] = [
      { state: "booted", label: "Running" },
      { state: "shutdown", label: "Shut down" },
      { state: "booting", label: "Starting" },
      { state: "frozen", label: "Not responding" },
      { state: "crashed", label: "Stopped" },
    ];
    const devices: Device[] = states.map(({ state }, index) => ({
      ...stateFixture(state, "android"),
      id: `android:ex${index}`,
      name: `Example ${index}`,
    }));
    const savedAlias = "Staging Emulator";
    useUi.setState({ devices: { open: [], active: null, names: { "android:ex3": savedAlias }, float: null } });
    setDevicesApi(createDevicesMock({ devices }));
    setDevicesPlannedApi(createDevicesPlannedMock());

    render(<DevicesPanel />);
    const list = await screen.findByRole("list", { name: "Devices" });
    const rows = within(list).getAllByRole("button");
    expect(rows).toHaveLength(states.length);

    states.forEach(({ state, label }, index) => {
      const stateEl = rows[index]!.querySelector<HTMLElement>(".dev-row-meta .dev-state");
      expect(stateEl).toHaveAttribute("data-state", state);
      expect(stateEl).toHaveTextContent(label);
    });

    rows[3]!.focus();
    expect(rows[3]).toHaveFocus();
    await user.keyboard("{Enter}");

    const tab = await screen.findByRole("tab", { name: savedAlias });
    expect(tab).toHaveAttribute("aria-selected", "true");

    await user.click(screen.getByRole("button", { name: `Close ${savedAlias} tab` }));
    const restoredList = await screen.findByRole("list", { name: "Devices" });
    expect(within(restoredList).getAllByRole("button")[0]).toHaveFocus();
  });
});
