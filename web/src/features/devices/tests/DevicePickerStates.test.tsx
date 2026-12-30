import { cleanup, render, screen, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, describe, expect, it, vi } from "vitest";
import { createDevicesMock, createDevicesPlannedMock, stateFixture } from "../../../../mock/devices";
import { useUi } from "../../../product/state/ui";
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

const EXPECTED_STATE_LABELS: readonly { state: DeviceState; label: string; name: string; nickname: string }[] = [
  { state: "booted", label: "Running", name: "Pixel Booted", nickname: "Alpha Phone" },
  { state: "shutdown", label: "Shut down", name: "Pixel Shutdown", nickname: "Beta Phone" },
  { state: "booting", label: "Starting", name: "Pixel Booting", nickname: "Gamma Phone" },
  { state: "frozen", label: "Not responding", name: "Pixel Frozen", nickname: "Delta Phone" },
  { state: "crashed", label: "Stopped", name: "Pixel Crashed", nickname: "Epsilon Phone" },
];

function syntheticDevices(): { anchor: Device; records: Device[]; nicknames: Record<string, string> } {
  const anchor: Device = {
    ...stateFixture("booted", "ios"),
    id: "ios:anchor",
    name: "Anchor iPhone",
  };
  const records: Device[] = EXPECTED_STATE_LABELS.map(({ state, name }) => ({
    ...stateFixture(state, "android"),
    id: `android:${state}`,
    name,
  }));
  const nicknames = Object.fromEntries(EXPECTED_STATE_LABELS.map(({ state, nickname }) => [`android:${state}`, nickname]));
  return { anchor, records, nicknames };
}

describe("UX-604 device state labels across All devices, DeviceView, and Open another device picker", () => {
  it.each([
    { mode: "without saved nicknames", withNicknames: false },
    { mode: "with saved nicknames", withNicknames: true },
  ])("shows identical labels for all five states across list, DeviceView, and picker $mode", async ({ withNicknames }) => {
    const { anchor, records, nicknames } = syntheticDevices();
    const names = withNicknames ? nicknames : {};
    setDevicesApi(createDevicesMock({ devices: [anchor, ...records] }));
    setDevicesPlannedApi(createDevicesPlannedMock());
    const user = userEvent.setup();

    // 1. All devices list
    useUi.setState({ devices: { open: [], active: null, names, float: null } });
    const listRender = render(<DevicesPanel />);
    const list = await screen.findByRole("list", { name: "Devices" });
    const listLabels = new Map<DeviceState, string>();
    for (const entry of EXPECTED_STATE_LABELS) {
      const row = within(list).getByRole("button", { name: new RegExp(entry.name) });
      const stateEl = row.querySelector<HTMLElement>(".dev-state");
      expect(stateEl).not.toBeNull();
      expect(stateEl).toHaveAttribute("data-state", entry.state);
      expect(stateEl).toHaveTextContent(entry.label);
      listLabels.set(entry.state, stateEl!.textContent!);
    }
    listRender.unmount();

    // 2. Open another device picker
    useUi.setState({ devices: { open: [anchor.id], active: anchor.id, names, float: null } });
    const pickerRender = render(<DevicesPanel />);
    await user.click(await screen.findByRole("button", { name: "Open another device" }));
    const picker = await screen.findByRole("menu", { name: "Open another device" });
    const pickerLabels = new Map<DeviceState, string>();
    for (const entry of EXPECTED_STATE_LABELS) {
      const expectedOptionName = `${withNicknames ? entry.nickname : entry.name}, ${entry.label}`;
      const option = within(picker).getByRole("menuitem", { name: expectedOptionName });
      expect(option).toBeVisible();
      expect(option).toHaveAccessibleName(expectedOptionName);
      pickerLabels.set(entry.state, expectedOptionName.slice(expectedOptionName.lastIndexOf(", ") + 2));
    }
    pickerRender.unmount();

    // 3. DeviceView bar for each state
    for (const entry of EXPECTED_STATE_LABELS) {
      const id = `android:${entry.state}`;
      useUi.setState({ devices: { open: [id], active: id, names, float: null } });
      const viewRender = render(<DevicesPanel />);
      const barMeta = await screen.findByText(entry.label, { selector: ".dev-bar .dev-meta" });
      expect(barMeta).toHaveTextContent(entry.label);
      expect(barMeta.textContent).toBe(listLabels.get(entry.state));
      expect(barMeta.textContent).toBe(pickerLabels.get(entry.state));
      viewRender.unmount();
    }
  });

  it("falls back cleanly to Unknown for unrecognized runtime states in list, DeviceView, and picker", async () => {
    const anchor: Device = { ...stateFixture("booted", "ios"), id: "ios:anchor", name: "Anchor iPhone" };
    const unrecognized: Device[] = [
      { ...stateFixture("booted", "android"), id: "android:paused", name: "Paused Device", state: "paused" as DeviceState },
      { ...stateFixture("booted", "android"), id: "android:proto", name: "Proto Device", state: "__proto__" as DeviceState },
      { ...stateFixture("booted", "android"), id: "android:missing", name: "Missing State", state: undefined as unknown as DeviceState },
    ];
    const names = { "android:paused": "Renamed Paused" };
    setDevicesApi(createDevicesMock({ devices: [anchor, ...unrecognized] }));
    setDevicesPlannedApi(createDevicesPlannedMock());
    const user = userEvent.setup();

    // All devices list
    useUi.setState({ devices: { open: [], active: null, names, float: null } });
    const listRender = render(<DevicesPanel />);
    const list = await screen.findByRole("list", { name: "Devices" });
    for (const device of unrecognized) {
      const row = within(list).getByRole("button", { name: new RegExp(device.name) });
      expect(row.querySelector(".dev-state")).toHaveTextContent("Unknown");
    }
    listRender.unmount();

    // Open another device picker
    useUi.setState({ devices: { open: [anchor.id], active: anchor.id, names, float: null } });
    const pickerRender = render(<DevicesPanel />);
    await user.click(await screen.findByRole("button", { name: "Open another device" }));
    const picker = await screen.findByRole("menu", { name: "Open another device" });
    expect(within(picker).getByRole("menuitem", { name: "Renamed Paused, Unknown" })).toHaveAccessibleName("Renamed Paused, Unknown");
    expect(within(picker).getByRole("menuitem", { name: "Proto Device, Unknown" })).toHaveAccessibleName("Proto Device, Unknown");
    expect(within(picker).getByRole("menuitem", { name: "Missing State, Unknown" })).toHaveAccessibleName("Missing State, Unknown");
    pickerRender.unmount();

    // DeviceView
    for (const device of unrecognized) {
      useUi.setState({ devices: { open: [device.id], active: device.id, names, float: null } });
      const viewRender = render(<DevicesPanel />);
      expect(await screen.findByText("Unknown", { selector: ".dev-bar .dev-meta" })).toBeVisible();
      viewRender.unmount();
    }
  });
});
