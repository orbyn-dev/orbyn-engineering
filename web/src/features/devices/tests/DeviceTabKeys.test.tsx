import { useState } from "react";
import { cleanup, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, describe, expect, it, vi } from "vitest";
import { createDevicesMock, createDevicesPlannedMock, deviceFixtures } from "../../../../mock/devices";
import { useUi } from "../../../product/state/ui";
import { DevicesPanel } from "../DevicesPanel";
import { DeviceTabs } from "../DeviceTabs";
import { setDevicesApi } from "../api";
import { setDevicesPlannedApi } from "../planned";

afterEach(() => {
  cleanup();
  setDevicesApi(null);
  setDevicesPlannedApi(null);
  useUi.setState({ devices: { open: [], active: null, names: {}, float: null } });
  vi.unstubAllGlobals();
});

function renderTabs(initialActiveIndex = 0, count = 3) {
  const user = userEvent.setup();
  const devices = deviceFixtures().slice(0, count);
  const onSelect = vi.fn();
  const onClose = vi.fn();
  const onRename = vi.fn();
  const unused = vi.fn();

  function Harness() {
    const [tabState, setTabState] = useState(() => ({
      openIds: devices.map((d) => d.id),
      activeId: devices[initialActiveIndex]?.id ?? null,
    }));
    const [names, setNames] = useState<Record<string, string>>({});
    return (
      <>
        <button type="button">Before tabs</button>
        <DeviceTabs
          devices={devices}
          open={tabState.openIds}
          active={tabState.activeId}
          names={names}
          busy={false}
          onSelect={(id) => {
            onSelect(id);
            setTabState((prev) => ({ ...prev, activeId: id }));
          }}
          onClose={(id) => {
            onClose(id);
            setTabState((prev) => {
              const openIds = prev.openIds.filter((item) => item !== id);
              return { openIds, activeId: prev.activeId === id ? openIds[0] ?? null : prev.activeId };
            });
          }}
          onRename={(id, value) => {
            onRename(id, value);
            setNames((prev) => ({ ...prev, [id]: value }));
          }}
          onFloat={unused}
          onSetup={unused}
          onAgentAccess={unused}
          onShutdown={unused}
        />
        <button type="button">After tabs</button>
      </>
    );
  }

  render(<Harness />);
  const tablist = screen.getByRole("tablist", { name: "Device tabs" });
  const tabs = () => within(tablist).getAllByRole("tab");
  return { user, devices, tablist, tabs, onSelect, onClose, onRename, unused };
}

describe("DeviceTabs roving tabIndex and keyboard navigation (UX-646)", () => {
  it("keeps a single sequential tab stop on the active tab and skips inactive tabs in Tab and Shift+Tab", async () => {
    for (const activeIndex of [0, 1, 2]) {
      const { user, devices, tabs } = renderTabs(activeIndex, 3);
      expect(tabs().map((tab) => tab.tabIndex)).toEqual(devices.map((_, i) => (i === activeIndex ? 0 : -1)));

      const activeTab = tabs()[activeIndex]!;
      const activeName = devices[activeIndex]!.name;
      const before = screen.getByRole("button", { name: "Before tabs" });
      const after = screen.getByRole("button", { name: "After tabs" });

      const forwardVisitedTabs: number[] = [];
      before.focus();
      for (let step = 0; step < 12; step += 1) {
        await user.tab();
        const focused = document.activeElement as HTMLElement | null;
        if (!focused || focused === document.body) break;
        const tabIdx = tabs().indexOf(focused);
        if (tabIdx >= 0) forwardVisitedTabs.push(tabIdx);
        if (focused === after) break;
      }
      expect(forwardVisitedTabs).toEqual([activeIndex]);

      const reverseVisitedTabs: number[] = [];
      after.focus();
      for (let step = 0; step < 12; step += 1) {
        await user.tab({ shift: true });
        const focused = document.activeElement as HTMLElement | null;
        if (!focused || focused === document.body) break;
        const tabIdx = tabs().indexOf(focused);
        if (tabIdx >= 0) reverseVisitedTabs.push(tabIdx);
        if (focused === before) break;
      }
      expect(reverseVisitedTabs).toEqual([activeIndex]);
      expect(activeTab).toHaveAttribute("aria-selected", "true");
      expect(screen.getByRole("button", { name: "Device tab menu" })).toBeVisible();
      expect(screen.getByRole("button", { name: `Close ${activeName} tab` })).toBeVisible();
      cleanup();
    }
  });

  it("falls back to tabIndex 0 on the first remaining tab when active is null or externally removed", () => {
    const devices = deviceFixtures().slice(0, 3);
    const noop = vi.fn();
    const { rerender } = render(
      <DeviceTabs
        devices={devices}
        open={devices.map((d) => d.id)}
        active={null}
        names={{}}
        busy={false}
        onSelect={noop}
        onClose={noop}
        onRename={noop}
        onFloat={noop}
        onSetup={noop}
        onAgentAccess={noop}
        onShutdown={noop}
      />,
    );
    const tabs = () => within(screen.getByRole("tablist", { name: "Device tabs" })).getAllByRole("tab");
    expect(tabs().map((tab) => tab.tabIndex)).toEqual([0, -1, -1]);

    // Simulate external removal of the active tab without updating active yet.
    rerender(
      <DeviceTabs
        devices={devices}
        open={[devices[1]!.id, devices[2]!.id]}
        active={devices[0]!.id}
        names={{}}
        busy={false}
        onSelect={noop}
        onClose={noop}
        onRename={noop}
        onFloat={noop}
        onSetup={noop}
        onAgentAccess={noop}
        onShutdown={noop}
      />,
    );
    expect(tabs().map((tab) => tab.tabIndex)).toEqual([0, -1]);
  });

  it("moves focus and selection with ArrowRight, ArrowLeft, Home, and End with wrapping from every open device", async () => {
    for (const startIndex of [0, 1, 2]) {
      const { user, devices, tabs, onSelect, unused } = renderTabs(startIndex, 3);
      tabs()[startIndex]!.focus();

      // Step right through every device and wrap back to startIndex.
      for (let offset = 1; offset <= 3; offset += 1) {
        const expected = (startIndex + offset) % 3;
        await user.keyboard("{ArrowRight}");
        const current = tabs();
        expect(current[expected]).toHaveFocus();
        expect(current[expected]).toHaveAttribute("aria-selected", "true");
        expect(current.map((t) => t.tabIndex)).toEqual([0, 1, 2].map((i) => (i === expected ? 0 : -1)));
        expect(onSelect).toHaveBeenLastCalledWith(devices[expected]!.id);
      }

      // Step left through every device and wrap back to startIndex.
      for (let offset = 1; offset <= 3; offset += 1) {
        const expected = (startIndex - offset + 3) % 3;
        await user.keyboard("{ArrowLeft}");
        const current = tabs();
        expect(current[expected]).toHaveFocus();
        expect(current[expected]).toHaveAttribute("aria-selected", "true");
        expect(current.map((t) => t.tabIndex)).toEqual([0, 1, 2].map((i) => (i === expected ? 0 : -1)));
        expect(onSelect).toHaveBeenLastCalledWith(devices[expected]!.id);
      }

      // End and Home jump to the last and first tabs respectively.
      await user.keyboard("{End}");
      expect(tabs()[2]).toHaveFocus();
      expect(tabs()[2]).toHaveAttribute("aria-selected", "true");
      await user.keyboard("{Home}");
      expect(tabs()[0]).toHaveFocus();
      expect(tabs()[0]).toHaveAttribute("aria-selected", "true");

      // Modified arrow shortcuts do not hijack navigation, and no-op Home on first tab skips onSelect.
      onSelect.mockClear();
      await user.keyboard("{Home}");
      await user.keyboard("{Shift>}{ArrowRight}{/Shift}");
      await user.keyboard("{Alt>}{ArrowRight}{/Alt}");
      await user.keyboard("{Control>}{ArrowLeft}{/Control}");
      await user.keyboard("{Meta>}{ArrowRight}{/Meta}");
      expect(tabs()[0]).toHaveFocus();
      expect(onSelect).not.toHaveBeenCalled();
      expect(unused).not.toHaveBeenCalled();
      cleanup();
    }
  });

  it("supports two-tab wrapping and single-tab stability without stealing focus", async () => {
    const two = renderTabs(0, 2);
    two.tabs()[0]!.focus();
    await two.user.keyboard("{ArrowRight}");
    expect(two.tabs()[1]).toHaveFocus();
    await two.user.keyboard("{ArrowRight}");
    expect(two.tabs()[0]).toHaveFocus();
    await two.user.keyboard("{ArrowLeft}");
    expect(two.tabs()[1]).toHaveFocus();
    cleanup();

    const one = renderTabs(0, 1);
    one.tabs()[0]!.focus();
    expect(one.tabs()[0]!.tabIndex).toBe(0);
    await one.user.keyboard("{ArrowRight}");
    expect(one.tabs()[0]).toHaveFocus();
    await one.user.keyboard("{ArrowLeft}");
    expect(one.tabs()[0]).toHaveFocus();
    expect(one.onSelect).not.toHaveBeenCalled();
  });

  it("activates tabs with Enter, Space, and pointer clicks", async () => {
    const { user, devices, tabs, onSelect } = renderTabs(0, 3);

    // Pointer click selects the clicked tab and moves the single tab stop to it.
    await user.click(tabs()[1]!);
    expect(onSelect).toHaveBeenLastCalledWith(devices[1]!.id);
    expect(tabs()[1]).toHaveAttribute("aria-selected", "true");
    expect(tabs().map((t) => t.tabIndex)).toEqual([-1, 0, -1]);

    // Move with ArrowRight then activate with Enter.
    await user.keyboard("{ArrowRight}");
    expect(tabs()[2]).toHaveFocus();
    onSelect.mockClear();
    await user.keyboard("{Enter}");
    expect(onSelect).toHaveBeenCalledWith(devices[2]!.id);
    expect(tabs()[2]).toHaveAttribute("aria-selected", "true");

    // Move with ArrowRight (wrapping to 0) then activate with Space.
    await user.keyboard("{ArrowRight}");
    expect(tabs()[0]).toHaveFocus();
    onSelect.mockClear();
    await user.keyboard(" ");
    expect(onSelect).toHaveBeenCalledWith(devices[0]!.id);
    expect(tabs()[0]).toHaveAttribute("aria-selected", "true");
  });

  it("activates an inactive focused tab via Enter or Space after closing an adjacent inactive tab", async () => {
    const { user, devices, tabs, onSelect } = renderTabs(0, 3);

    // Closing the inactive middle tab focuses the third tab without changing active selection.
    await user.click(screen.getByRole("button", { name: `Close ${devices[1]!.name} tab` }));
    const remaining = tabs();
    expect(remaining).toHaveLength(2);
    expect(remaining[1]).toHaveFocus();
    expect(remaining[0]).toHaveAttribute("aria-selected", "true");
    expect(remaining.map((t) => t.tabIndex)).toEqual([0, -1]);

    await user.keyboard("{Enter}");
    expect(onSelect).toHaveBeenLastCalledWith(devices[2]!.id);
    expect(tabs()[1]).toHaveAttribute("aria-selected", "true");
    expect(tabs().map((t) => t.tabIndex)).toEqual([-1, 0]);
  });

  it("preserves arrow keys inside inline rename and restores focus and roving tabIndex on Enter and Escape", async () => {
    const { user, devices, tabs, onSelect, onRename } = renderTabs(0, 3);

    await user.dblClick(tabs()[0]!);
    const renameInput = screen.getByRole("textbox", { name: `Rename ${devices[0]!.name}` });
    expect(renameInput).toHaveFocus();

    onSelect.mockClear();
    await user.keyboard("{ArrowLeft}{ArrowRight}{Home}{End}");
    expect(renameInput).toHaveFocus();
    expect(onSelect).not.toHaveBeenCalled();

    await user.clear(renameInput);
    await user.type(renameInput, "Renamed Fold{Enter}");
    expect(onRename).toHaveBeenCalledWith(devices[0]!.id, "Renamed Fold");
    const renamedTab = screen.getByRole("tab", { name: "Renamed Fold" });
    expect(renamedTab).toHaveFocus();
    expect(tabs().map((t) => t.tabIndex)).toEqual([0, -1, -1]);

    await user.keyboard("{ArrowRight}");
    expect(tabs()[1]).toHaveFocus();
    expect(tabs().map((t) => t.tabIndex)).toEqual([-1, 0, -1]);

    await user.dblClick(tabs()[1]!);
    expect(screen.getByRole("textbox", { name: `Rename ${devices[1]!.name}` })).toHaveFocus();
    await user.keyboard("{Escape}");
    expect(tabs()[1]).toHaveFocus();
    expect(tabs().map((t) => t.tabIndex)).toEqual([-1, 0, -1]);

    await user.keyboard("{ArrowLeft}");
    expect(screen.getByRole("tab", { name: "Renamed Fold" })).toHaveFocus();
  });

  it("maintains focus and a single tab stop when removing the active device", async () => {
    // Active middle tab close with 3 tabs focuses the newly active tab (tabIndex 0).
    const middle = renderTabs(1, 3);
    await middle.user.click(screen.getByRole("button", { name: `Close ${middle.devices[1]!.name} tab` }));
    expect(middle.tabs().map((t) => t.textContent)).toEqual([middle.devices[0]!.name, middle.devices[2]!.name]);
    expect(middle.tabs()[0]).toHaveFocus();
    expect(middle.tabs()[0]).toHaveAttribute("aria-selected", "true");
    expect(middle.tabs().map((t) => t.tabIndex)).toEqual([0, -1]);
    cleanup();

    // Active last tab close with 3 tabs focuses the newly active tab (tabIndex 0).
    const last = renderTabs(2, 3);
    await last.user.click(screen.getByRole("button", { name: `Close ${last.devices[2]!.name} tab` }));
    expect(last.tabs().map((t) => t.textContent)).toEqual([last.devices[0]!.name, last.devices[1]!.name]);
    expect(last.tabs()[0]).toHaveFocus();
    expect(last.tabs()[0]).toHaveAttribute("aria-selected", "true");
    expect(last.tabs().map((t) => t.tabIndex)).toEqual([0, -1]);
    cleanup();

    const { user, devices, tabs } = renderTabs(0, 3);

    // Close first (active) tab -> second tab becomes active, gets tabIndex 0, and receives focus.
    await user.click(screen.getByRole("button", { name: `Close ${devices[0]!.name} tab` }));
    expect(tabs().map((t) => t.textContent)).toEqual([devices[1]!.name, devices[2]!.name]);
    expect(tabs()[0]).toHaveFocus();
    expect(tabs()[0]).toHaveAttribute("aria-selected", "true");
    expect(tabs().map((t) => t.tabIndex)).toEqual([0, -1]);

    await user.keyboard("{ArrowRight}");
    expect(tabs()[1]).toHaveFocus();
    expect(tabs().map((t) => t.tabIndex)).toEqual([-1, 0]);

    // Close last (now active) tab -> remaining tab keeps tabIndex 0 and receives focus.
    await user.click(screen.getByRole("button", { name: `Close ${devices[2]!.name} tab` }));
    expect(tabs().map((t) => t.textContent)).toEqual([devices[1]!.name]);
    expect(tabs()[0]).toHaveFocus();
    expect(tabs()[0]!.tabIndex).toBe(0);

    // Close the final remaining tab -> focus moves to Open another device.
    await user.click(screen.getByRole("button", { name: `Close ${devices[1]!.name} tab` }));
    expect(screen.queryAllByRole("tab")).toHaveLength(0);
    expect(screen.getByRole("button", { name: "Open another device" })).toHaveFocus();
  });

  it("preserves standalone Close and menu controls in Tab order without intercepting their arrow keys", async () => {
    const { user, devices, tabs } = renderTabs(0, 2);
    const activeMenu = screen.getByRole("button", { name: "Device tab menu" });
    const firstClose = screen.getByRole("button", { name: `Close ${devices[0]!.name} tab` });
    const secondClose = screen.getByRole("button", { name: `Close ${devices[1]!.name} tab` });
    const addButton = screen.getByRole("button", { name: "Open another device" });

    // Sequential Tab order reaches active tab, its menu, both Close buttons, and Add device — skipping inactive tab.
    tabs()[0]!.focus();
    await user.tab();
    expect(activeMenu).toHaveFocus();
    await user.keyboard("{ArrowRight}{ArrowLeft}");
    expect(activeMenu).toHaveFocus();
    expect(tabs()[0]).toHaveAttribute("aria-selected", "true");

    await user.keyboard("{Enter}");
    expect(await screen.findByRole("menu", { name: "Device tab menu" })).toBeVisible();
    await user.keyboard("{Escape}");
    await waitFor(() => expect(screen.queryByRole("menu", { name: "Device tab menu" })).toBeNull());

    firstClose.focus();
    await user.keyboard("{ArrowRight}{ArrowLeft}");
    expect(firstClose).toHaveFocus();
    expect(tabs()[0]).toHaveAttribute("aria-selected", "true");

    await user.tab();
    expect(secondClose).toHaveFocus();
    await user.tab();
    expect(addButton).toHaveFocus();
    await user.keyboard("{Enter}");
    expect(await screen.findByRole("menu", { name: "Open another device" })).toBeVisible();
    await user.keyboard("{Escape}");
    await waitFor(() => expect(screen.queryByRole("menu", { name: "Open another device" })).toBeNull());
    expect(addButton).toHaveFocus();
  });

  it("supports roving tabIndex, arrow navigation, pointer parity, and active-tab removal inside full DevicesPanel", async () => {
    const devices = deviceFixtures().slice(0, 3);
    setDevicesApi(createDevicesMock({ devices }));
    setDevicesPlannedApi(createDevicesPlannedMock());
    useUi.setState({ devices: { open: devices.map((d) => d.id), active: devices[0]!.id, names: {}, float: null } });

    const user = userEvent.setup();
    render(<DevicesPanel />);
    const tablist = await screen.findByRole("tablist", { name: "Device tabs" });
    const getTabs = () => within(tablist).getAllByRole("tab");

    expect(getTabs().map((t) => t.tabIndex)).toEqual([0, -1, -1]);
    expect(screen.getByText(devices[0]!.name, { selector: ".dev-bar b" })).toBeVisible();

    getTabs()[0]!.focus();
    await user.keyboard("{ArrowRight}");
    expect(getTabs()[1]).toHaveFocus();
    expect(getTabs().map((t) => t.tabIndex)).toEqual([-1, 0, -1]);
    expect(useUi.getState().devices.active).toBe(devices[1]!.id);
    expect(screen.getByText(devices[1]!.name, { selector: ".dev-bar b" })).toBeVisible();

    await user.keyboard("{End}");
    expect(getTabs()[2]).toHaveFocus();
    expect(useUi.getState().devices.active).toBe(devices[2]!.id);
    expect(screen.getByText(devices[2]!.name, { selector: ".dev-bar b" })).toBeVisible();

    await user.keyboard("{ArrowRight}");
    expect(getTabs()[0]).toHaveFocus();
    expect(useUi.getState().devices.active).toBe(devices[0]!.id);
    expect(screen.getByText(devices[0]!.name, { selector: ".dev-bar b" })).toBeVisible();

    // Reverse Tab from Open another device skips inactive tabs and lands on the active tab.
    const addButton = screen.getByRole("button", { name: "Open another device" });
    addButton.focus();
    const expectedReverse = [
      screen.getByRole("button", { name: `Close ${devices[2]!.name} tab` }),
      screen.getByRole("button", { name: `Close ${devices[1]!.name} tab` }),
      screen.getByRole("button", { name: `Close ${devices[0]!.name} tab` }),
      screen.getByRole("button", { name: "Device tab menu" }),
      getTabs()[0]!,
      screen.getByRole("button", { name: "Devices menu" }),
    ];
    for (const expected of expectedReverse) {
      await user.tab({ shift: true });
      expect(expected).toHaveFocus();
    }

    // Pointer selection updates active device and roving tabIndex.
    await user.click(getTabs()[1]!);
    expect(getTabs().map((t) => t.tabIndex)).toEqual([-1, 0, -1]);
    expect(useUi.getState().devices.active).toBe(devices[1]!.id);

    // Removing the active device keeps one tabIndex 0 stop and updates DeviceView.
    await user.click(screen.getByRole("button", { name: `Close ${devices[1]!.name} tab` }));
    const remaining = getTabs();
    expect(remaining).toHaveLength(2);
    expect(remaining.map((t) => t.tabIndex)).toEqual([0, -1]);
    expect(remaining[0]).toHaveFocus();
    expect(useUi.getState().devices.active).toBe(devices[0]!.id);
    expect(screen.getByText(devices[0]!.name, { selector: ".dev-bar b" })).toBeVisible();
  });
});
