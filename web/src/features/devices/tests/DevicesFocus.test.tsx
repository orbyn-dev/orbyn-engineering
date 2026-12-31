import { readFileSync } from "node:fs";
import { join } from "node:path";
import { useState } from "react";
import { cleanup, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, describe, expect, it, vi } from "vitest";
import { createDeviceToolsApiMock, createDevicesMock, deviceFixtures } from "../../../../mock/devices";
import { useUi } from "../../../product/state/ui";
import { DevicesPanel } from "../DevicesPanel";
import { DeviceTabs } from "../DeviceTabs";
import { setDevicesApi } from "../api";
import type { Device } from "../contract";
import { setDeviceToolsApi } from "../toolsApi";

afterEach(() => {
  cleanup();
  setDevicesApi(null);
  setDeviceToolsApi(null);
  useUi.setState({ devices: { open: [], active: null, names: {}, float: null } });
  vi.unstubAllGlobals();
});

async function openDevice(name: RegExp) {
  const user = userEvent.setup();
  await user.click(await screen.findByRole("button", { name }));
  return user;
}

it("focuses the hinge slider on open and restores focus on Escape/apply without stealing external focus", async () => {
  const mock = createDevicesMock();
  let holdAct: Promise<void> | null = null;
  let releaseAct: (() => void) | null = null;
  const origAct = mock.act.bind(mock);
  mock.act = async (id, action) => { if (holdAct) await holdAct; return origAct(id, action); };
  setDevicesApi(mock);
  render(<><button type="button">Outside target</button><DevicesPanel /></>);
  const user = await openDevice(/Pixel Fold/);
  const trigger = await screen.findByRole("button", { name: "Hinge angle" });

  await user.click(trigger);
  expect(await screen.findByRole("slider", { name: "Angle in degrees" })).toHaveFocus();
  await user.keyboard("{Escape}");
  expect(screen.queryByRole("dialog", { name: "Hinge angle" })).toBeNull();
  expect(trigger).toHaveFocus();

  await user.click(trigger);
  expect(await screen.findByRole("slider", { name: "Angle in degrees" })).toHaveFocus();
  await user.click(screen.getByRole("button", { name: "Set angle" }));
  await waitFor(() => expect(screen.queryByRole("dialog", { name: "Hinge angle" })).toBeNull());
  await waitFor(() => expect(trigger).toHaveFocus());

  holdAct = new Promise<void>((resolve) => { releaseAct = resolve; });
  await user.click(trigger);
  await user.click(await screen.findByRole("button", { name: "Set angle" }));
  const outside = screen.getByRole("button", { name: "Outside target" });
  outside.focus();
  releaseAct!();
  holdAct = null;
  await waitFor(() => expect(screen.queryByRole("dialog", { name: "Hinge angle" })).toBeNull());
  expect(outside).toHaveFocus();
});

it("does not hijack Escape from DeviceToolsDrawer or external controls when hinge panel is open", async () => {
  setDevicesApi(createDevicesMock());
  setDeviceToolsApi(createDeviceToolsApiMock({ platform: "android" }));
  render(<><button type="button">External control</button><DevicesPanel /></>);
  const user = await openDevice(/Pixel Fold/);
  await user.click(await screen.findByRole("button", { name: "Hinge angle" }));
  expect(await screen.findByRole("dialog", { name: "Hinge angle" })).toBeVisible();

  const external = screen.getByRole("button", { name: "External control" });
  external.focus();
  await user.keyboard("{Escape}");
  expect(external).toHaveFocus();
  expect(screen.getByRole("dialog", { name: "Hinge angle" })).toBeVisible();

  const toolsTrigger = screen.getByRole("button", { name: "Device tools" });
  await user.click(toolsTrigger);
  const drawer = await screen.findByRole("region", { name: "Device tools" });
  within(drawer).getByRole("button", { name: "Close tools" }).focus();
  await user.keyboard("{Escape}");
  expect(screen.queryByRole("region", { name: "Device tools" })).toBeNull();
  expect(toolsTrigger).toHaveFocus();
  expect(screen.getByRole("dialog", { name: "Hinge angle" })).toBeVisible();
});

it("restores focus on DeviceTabs inline rename Enter/Escape without stealing blur focus, and moves focus on tab close", async () => {
  const user = userEvent.setup();
  const [fold, pixel8] = deviceFixtures();
  const devices = [fold!, pixel8!];
  function Harness() {
    const [openIds, setOpenIds] = useState([fold!.id, pixel8!.id]);
    const [activeId, setActiveId] = useState<string | null>(fold!.id);
    const [names, setNames] = useState<Record<string, string>>({});
    return (
      <>
        <button type="button">External button</button>
        <DeviceTabs devices={devices} open={openIds} active={activeId} names={names} busy={false} onSelect={setActiveId} onClose={(id) => setOpenIds((l) => l.filter((x) => x !== id))} onRename={(id, n) => setNames((p) => ({ ...p, [id]: n }))} onFloat={() => {}} onSetup={() => {}} onAgentAccess={() => {}} onShutdown={() => {}} />
      </>
    );
  }
  render(<Harness />);
  await user.dblClick(screen.getByRole("tab", { name: "Pixel Fold" }));
  const renameInput = screen.getByRole("textbox", { name: "Rename Pixel Fold" });
  expect(renameInput).toHaveFocus();
  await user.clear(renameInput);
  await user.type(renameInput, "Fold Main{Enter}");
  expect(screen.getByRole("tab", { name: "Fold Main" })).toHaveFocus();

  await user.dblClick(screen.getByRole("tab", { name: "Fold Main" }));
  await user.keyboard("{Escape}");
  expect(screen.getByRole("tab", { name: "Fold Main" })).toHaveFocus();

  await user.dblClick(screen.getByRole("tab", { name: "Fold Main" }));
  const external = screen.getByRole("button", { name: "External button" });
  await user.click(external);
  expect(external).toHaveFocus();

  await user.click(screen.getByRole("button", { name: "Close Fold Main tab" }));
  expect(screen.getByRole("tab", { name: "Pixel 8" })).toHaveFocus();
  await user.click(screen.getByRole("button", { name: "Close Pixel 8 tab" }));
  expect(screen.getByRole("button", { name: "Open another device" })).toHaveFocus();
});

it("moves focus into the device list when closing the last open tab in DevicesPanel", async () => {
  setDevicesApi(createDevicesMock());
  render(<DevicesPanel />);
  const user = await openDevice(/Pixel Fold/);
  await user.click(await screen.findByRole("button", { name: "Close Pixel Fold tab" }));
  const list = await screen.findByRole("list", { name: "Devices" });
  expect(within(list).getAllByRole("button")[0]).toHaveFocus();
});

function cssRuleBody(css: string, selector: string): string {
  return [...css.replace(/\/\*[\s\S]*?\*\//g, "").matchAll(/([^{}]+)\{([^{}]*)\}/g)]
    .filter(([, group = ""]) => group.split(",").some((part) => part.replace(/\s+/g, " ").trim() === selector))
    .map(([, , body = ""]) => body)
    .join(";");
}

describe("DeviceTabs inline rename strip sizing and keyboard flows", () => {
  it("constrains the inline rename input and tab slot to the strip container and overrides generic input rules", () => {
    const devicesCss = readFileSync(join(process.cwd(), "src/features/devices/devices.css"), "utf8");
    const baseCss = readFileSync(join(process.cwd(), "src/styles/base.css"), "utf8");

    expect(baseCss).toMatch(/input:not\(\[type="checkbox"\],\s*\[type="radio"\]\)/);

    const barRule = cssRuleBody(devicesCss, ".dev-tab-bar");
    expect(barRule).toMatch(/\bwidth:\s*100%/);
    expect(barRule).toMatch(/\bmin-width:\s*0\b/);
    expect(barRule).toMatch(/\bcontainer-type:\s*inline-size\b/);

    const slotRule = cssRuleBody(devicesCss, ".dev-tab-slot");
    expect(slotRule).toMatch(/\bmin-width:\s*0\b/);
    expect(slotRule).toMatch(/\bmax-width:\s*calc\(100cqi\s*-\s*24px\)/);

    const editRule = cssRuleBody(devicesCss, ".dev-tab-slot input.dev-tab-edit");
    expect(editRule).toMatch(/\bbox-sizing:\s*border-box\b/);
    expect(editRule).toMatch(/\bmin-width:\s*0\b/);
    expect(editRule).toMatch(/\bwidth:\s*min\(130px,\s*calc\(100cqi\s*-\s*60px\)\)/);
    expect(editRule).toMatch(/\bmax-width:\s*calc\(100cqi\s*-\s*60px\)/);
    expect(editRule).toMatch(/\bmin-height:\s*0\b/);
    expect(editRule).toMatch(/\bpadding:\s*3px 5px\b/);
    expect(editRule).toMatch(/\bfont-size:\s*var\(--text-meta\)/);
    expect(cssRuleBody(devicesCss, ".dev-tab-slot input.dev-tab-edit:focus-visible")).toMatch(/\boutline-offset:\s*-2px\b/);
    expect(cssRuleBody(devicesCss, ".dev-tab-more")).toMatch(/\bflex:\s*none\b/);
    expect(cssRuleBody(devicesCss, ".dev-tab-close")).toMatch(/\bflex:\s*none\b/);
  });

  it("supports double-click rename across first, middle, and last tabs with short/long labels, key navigation, Escape, unchanged Enter, and visible picker", async () => {
    const user = userEvent.setup();
    const base = deviceFixtures();
    const devices: Device[] = [
      { ...base[0]!, name: "Example 0" },
      { ...base[1]!, name: "Example 1" },
      { ...base[2]!, name: "Example 2" },
      { ...base[3]!, name: "Example 3" },
    ];
    const onRename = vi.fn();
    function Harness() {
      const [openIds, setOpenIds] = useState(devices.map((d) => d.id));
      const [activeId, setActiveId] = useState<string | null>(devices[0]!.id);
      const [names, setNames] = useState<Record<string, string>>({});
      return (
        <DeviceTabs
          devices={devices}
          open={openIds}
          active={activeId}
          names={names}
          busy={false}
          onSelect={setActiveId}
          onClose={(id) => setOpenIds((list) => list.filter((x) => x !== id))}
          onRename={(id, value) => {
            onRename(id, value);
            setNames((prev) => ({ ...prev, [id]: value }));
          }}
          onFloat={() => {}}
          onSetup={() => {}}
          onAgentAccess={() => {}}
          onShutdown={() => {}}
        />
      );
    }

    render(<Harness />);
    const picker = screen.getByRole("button", { name: "Open another device" });
    expect(picker).toBeVisible();

    for (const [index, label] of [
      [0, "Example 0"],
      [1, "Example 1"],
      [3, "Example 3"],
    ] as const) {
      const tab = within(screen.getByRole("tablist", { name: "Device tabs" })).getAllByRole("tab")[index]!;
      await user.dblClick(tab);
      const input = screen.getByRole("textbox", { name: `Rename ${label}` });
      expect(input).toHaveAttribute("type", "text");
      expect(input).toHaveAttribute("size", "1");
      expect(input).toHaveFocus();
      expect(picker).toBeVisible();

      // Home, End, and horizontal arrows stay inside the rename field without losing focus.
      await user.keyboard("{Home}{ArrowRight}{End}{ArrowLeft}");
      expect(input).toHaveFocus();

      // Unchanged Enter exits editing and restores tab focus without triggering onRename.
      await user.keyboard("{Enter}");
      expect(screen.queryByRole("textbox")).toBeNull();
      expect(onRename).not.toHaveBeenCalled();
      expect(within(screen.getByRole("tablist", { name: "Device tabs" })).getAllByRole("tab")[index]).toHaveFocus();

      // Editing then reverting to the original label (even with surrounding whitespace) also skips onRename on Enter.
      await user.dblClick(within(screen.getByRole("tablist", { name: "Device tabs" })).getAllByRole("tab")[index]!);
      const revertedInput = screen.getByRole("textbox", { name: `Rename ${label}` });
      await user.clear(revertedInput);
      await user.type(revertedInput, `  ${label}  {Enter}`);
      expect(screen.queryByRole("textbox")).toBeNull();
      expect(onRename).not.toHaveBeenCalled();
      expect(within(screen.getByRole("tablist", { name: "Device tabs" })).getAllByRole("tab")[index]).toHaveFocus();

      // Typing a draft then pressing Escape discards changes and restores focus to the tab.
      await user.dblClick(within(screen.getByRole("tablist", { name: "Device tabs" })).getAllByRole("tab")[index]!);
      const draftInput = screen.getByRole("textbox", { name: `Rename ${label}` });
      await user.clear(draftInput);
      await user.type(draftInput, "Temporary draft{Escape}");
      expect(onRename).not.toHaveBeenCalled();
      expect(within(screen.getByRole("tablist", { name: "Device tabs" })).getAllByRole("tab")[index]).toHaveFocus();
    }

    // Saving a short label on the first tab and a 60-character label on the last tab persists and restores focus.
    await user.dblClick(screen.getByRole("tab", { name: "Example 0" }));
    const shortInput = screen.getByRole("textbox", { name: "Rename Example 0" });
    await user.clear(shortInput);
    await user.type(shortInput, "Ex{Enter}");
    expect(onRename).toHaveBeenCalledWith(devices[0]!.id, "Ex");
    expect(screen.getByRole("tab", { name: "Ex" })).toHaveFocus();

    const longName = "VeryLongDeviceLabel0123456789ABCDEFGHIJKLMNOPQRSTUVWXYZ78901";
    await user.dblClick(screen.getByRole("tab", { name: "Example 3" }));
    const longInput = screen.getByRole("textbox", { name: "Rename Example 3" });
    await user.clear(longInput);
    await user.type(longInput, `${longName}{Enter}`);
    expect(onRename).toHaveBeenCalledWith(devices[3]!.id, longName);
    expect(screen.getByRole("tab", { name: longName })).toHaveFocus();

    // Picker button remains visible and interactive after inline edits.
    await user.click(picker);
    const menu = await screen.findByRole("menu", { name: "Open another device" });
    expect(within(menu).getByRole("menuitem", { name: "Every listed device is open" })).toBeVisible();
    await user.keyboard("{Escape}");
    expect(picker).toHaveFocus();
  });
});
