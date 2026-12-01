import { readFileSync } from "node:fs";
import { join } from "node:path";
import { render, screen, within } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it } from "vitest";
import { createAgentDeviceApiMock, createDevicesMock, createDevicesPlannedMock, deviceFixtures } from "../../../mock/devices";
import { useUi } from "../../product/state/ui";
import { setViewportWidth } from "../../test-support";
import { setAgentApi } from "./agentApi";
import { DevicesPanel } from "./DevicesPanel";
import { setDevicesApi } from "./api";
import { setDevicesPlannedApi } from "./planned";

/**
 * The Devices frames that change at a narrow width: device-narrow-panel (the 320 px panel) and device-narrow-window (the
 * same panel in a narrow app window). jsdom has no layout, so each width renders the real panel with an open device tab and
 * the rules that keep it inside the panel are read from the stylesheet source, scoped to their own block.
 */
const WIDTHS = [320, 520, 640] as const;

const css = readFileSync(join(process.cwd(), "src/features/devices/devices.css"), "utf8").replace(/\/\*[\s\S]*?\*\//g, "");
const block = (selector: string): string => {
  const at = css.indexOf(`${selector} {`);
  expect(at, `${selector} is declared`).toBeGreaterThanOrEqual(0);
  return css.slice(at, css.indexOf("}", at));
};

beforeEach(() => {
  setDevicesApi(createDevicesMock());
  setDevicesPlannedApi(createDevicesPlannedMock());
  setAgentApi(createAgentDeviceApiMock());
  const device = deviceFixtures()[3]!;
  useUi.setState({ devices: { open: [device.id], active: device.id, names: {}, float: null } });
});
afterEach(() => {
  setDevicesApi(null);
  setDevicesPlannedApi(null);
  setAgentApi(null);
  useUi.setState({ devices: { open: [], active: null, names: {}, float: null } });
});

describe.each(WIDTHS)("device-narrow-panel and device-narrow-window at %i px", (width) => {
  it("keeps the header actions, the tab row and the device controls reachable", async () => {
    setViewportWidth(width);
    const { container } = render(<DevicesPanel />);
    const tabs = await screen.findByRole("tablist", { name: "Device tabs" });
    expect(within(tabs).getAllByRole("tab").length).toBeGreaterThan(0);
    expect(screen.getByRole("button", { name: "Devices menu" })).toBeVisible();
    expect(screen.getByRole("button", { name: "Refresh devices" })).toBeVisible();
    expect(await screen.findByRole("toolbar", { name: "Device controls" })).toBeVisible();
    // Nothing in the panel asks for more room than the window has.
    for (const el of Array.from(container.querySelectorAll<HTMLElement>("[style]"))) {
      for (const prop of ["width", "minWidth"] as const) {
        const value = el.style[prop];
        if (value.endsWith("px")) expect(parseFloat(value), `${prop} on ${el.className}`).toBeLessThanOrEqual(width);
      }
    }
  });
});

describe("the stylesheet rules behind the narrow frames", () => {
  it("lets the tab row scroll sideways instead of widening the panel", () => {
    expect(block(".dev-tabs")).toMatch(/min-width:\s*0/);
    expect(block(".dev-tab-row")).toMatch(/overflow-x:\s*auto/);
    expect(block(".dev-tab-row")).toMatch(/min-width:\s*0/);
  });

  it("keeps the header title shrinkable and its actions fixed", () => {
    expect(block(".dev-head")).toMatch(/min-width:\s*0/);
    expect(block(".dev-head-title")).toMatch(/min-width:\s*0/);
    expect(block(".dev-head-actions")).toMatch(/flex:\s*none/);
  });

  it("clips the stage to the panel and draws the narrow panel at 320 px", () => {
    expect(block(".dev-stage")).toMatch(/overflow:\s*hidden/);
    expect(block(".dvp-narrow .dvp-panel")).toMatch(/width:\s*320px/);
    expect(block(".dvp-panel")).toMatch(/max-width:\s*100%/);
  });
});
