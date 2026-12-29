import { useState } from "react";
import { cleanup, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, expect, it, vi } from "vitest";
import { createDeviceToolsApiMock, createDevicesMock, deviceFixtures } from "../../../../mock/devices";
import { useUi } from "../../../product/state/ui";
import { DevicesPanel } from "../DevicesPanel";
import { DeviceTabs } from "../DeviceTabs";
import { setDevicesApi } from "../api";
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
