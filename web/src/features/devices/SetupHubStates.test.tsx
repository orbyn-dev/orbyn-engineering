import { cleanup, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, expect, it, vi } from "vitest";
import { ApiFailure } from "../../api/client";
import { createAgentDeviceApiMock, createDevicesMock } from "../../../mock/devices";
import type { DeviceToolRow, PlatformStatus } from "./contract";
import { setAgentApi } from "./agentApi";
import { setDevicesApi } from "./api";
import { setDevicesPlannedApi } from "./planned";
import { SetupHub } from "./setup/SetupHub";

afterEach(() => { cleanup(); setAgentApi(null); setDevicesApi(null); setDevicesPlannedApi(null); vi.unstubAllGlobals(); vi.restoreAllMocks(); });

const available: PlatformStatus[] = [{ platform: "android", available: true }, { platform: "ios", available: true }];
const MISSING_TOOL_NOTE = "Not found on this computer. Orbyn installs no toolchain: use the vendor’s own installer, then Check again.";

const page = (step: 1 | 2 | 3 | "done" = 1, platform: "android" | "ios" = "android") => (
  <SetupHub platforms={available} deviceToOpen={{ id: "ios:one", name: "iPhone 17 Pro", platform: "ios", state: "booted", version: "26.1", foldable: false }} initialStep={step} initialPlatform={platform} onOpen={() => {}} onClose={() => {}} />
);

const iosRows = (xcrun: "ready" | "missing", agentDevice: "ready" | "missing"): DeviceToolRow[] => [
  { id: "adb", name: "adb", required: true, state: "ready", version: "35.0.2" },
  { id: "emulator", name: "emulator", required: true, state: "ready", version: "35.1.4" },
  xcrun === "ready" ? { id: "xcrun", name: "xcrun", required: true, state: "ready", version: "16.2" } : { id: "xcrun", name: "xcrun", required: true, state: "missing" },
  agentDevice === "ready" ? { id: "agent-device", name: "agent-device", required: false, state: "ready", version: "0.21.44" } : { id: "agent-device", name: "agent-device", required: false, state: "missing" },
];

it("draws the done page's Off line and a Change button when agent access is off", async () => {
  setAgentApi(createAgentDeviceApiMock());
  setDevicesApi(createDevicesMock());
  const user = userEvent.setup();
  render(page("done", "android"));
  expect(await screen.findByRole("heading", { name: "Devices are ready" })).toBeVisible();
  expect(await screen.findByText("Off. Agents cannot use devices.")).toBeVisible();
  await user.click(screen.getByRole("button", { name: "Change" }));
  expect(await screen.findByRole("heading", { name: "Agent access" })).toBeVisible();
});

it("answers Check again with the unavailable sentence when the service has no tool route", async () => {
  setDevicesApi({ ...createDevicesMock(), tools: async () => { throw new ApiFailure("not_found", "No such route.", 404); } });
  const user = userEvent.setup();
  render(page(2, "android"));
  expect(await screen.findByText(/Tool checks aren’t available on this service yet/)).toBeVisible();
  await user.click(screen.getByRole("button", { name: "Check again" }));
  expect(await screen.findByRole("alert")).toHaveTextContent("Tool checks aren’t available on this service yet.");
  expect(screen.getByRole("button", { name: "Continue" })).toBeDisabled();
});

it("draws the iOS tools step with the service's xcrun row, the ready count and Continue open while agent-device is missing", async () => {
  setDevicesApi(createDevicesMock({ tools: iosRows("ready", "missing") }));
  render(page(2, "ios"));
  expect(await screen.findByRole("heading", { name: "Tools for the iOS Simulator" })).toBeVisible();
  const list = await screen.findByRole("list", { name: "Tools" });
  const rows = within(list).getAllByRole("listitem");
  expect(rows).toHaveLength(2);
  expect(rows[0]).toHaveTextContent("xcrun");
  expect(within(rows[0]!).getByText("Ready")).toBeVisible();
  expect(within(rows[0]!).getByText("Version 16.2")).toBeVisible();
  expect(rows[1]).toHaveTextContent("agent-device");
  expect(within(rows[1]!).getByText("Missing")).toBeVisible();
  expect(within(list).queryByText("adb")).toBeNull();
  expect(screen.getByText("1 of 2 ready · agent-device is optional")).toBeVisible();
  await waitFor(() => expect(screen.getByRole("button", { name: "Continue" })).toBeEnabled());
});

it("keeps Continue shut and draws the vendor-installer note on a Missing xcrun row, even with agent-device ready", async () => {
  setDevicesApi(createDevicesMock({ tools: iosRows("missing", "ready") }));
  render(page(2, "ios"));
  const list = await screen.findByRole("list", { name: "Tools" });
  const xcrun = within(within(list).getByText("xcrun").closest("li") as HTMLElement);
  expect(xcrun.getByText("Missing")).toBeVisible();
  expect(xcrun.getByText(MISSING_TOOL_NOTE)).toBeVisible();
  expect(xcrun.queryByRole("button")).toBeNull();
  const agentDevice = within(within(list).getByText("agent-device").closest("li") as HTMLElement);
  expect(agentDevice.getByText("Ready")).toBeVisible();
  expect(screen.getByText("1 of 2 ready · agent-device is optional")).toBeVisible();
  expect(screen.getByRole("button", { name: "Continue" })).toBeDisabled();
});

it("uses neutral host copy without inferring Windows on Linux or remote clients and states Mac/Xcode once", () => {
  vi.spyOn(window.navigator, "userAgent", "get").mockReturnValue("Mozilla/5.0 (X11; Linux x86_64)");
  setDevicesApi(createDevicesMock());
  const { container } = render(
    <SetupHub platforms={[]} deviceToOpen={null} initialStep={1} initialPlatform="ios" onOpen={() => {}} onClose={() => {}} />,
  );
  const text = container.textContent ?? "";
  expect(text).not.toContain("Windows");
  expect(text.match(/Needs a Mac/gi)).toHaveLength(1);
  expect(text.match(/Xcode/gi)).toHaveLength(1);
  expect(screen.getByText("Android stays available on this computer.")).toBeVisible();
  expect(screen.getByRole("button", { name: "Continue" })).toBeDisabled();
});

it("keeps Xcode guidance readable on macOS without repeating Needs a Mac", () => {
  setDevicesApi(createDevicesMock());
  const { container } = render(
    <SetupHub platforms={available} deviceToOpen={null} initialStep={1} initialPlatform="ios" host="mac" onOpen={() => {}} onClose={() => {}} />,
  );
  const ios = screen.getByRole("radio", { name: /iOS Simulator/ });
  expect(ios).toBeEnabled();
  expect(ios).toHaveTextContent("iPhone and iPad simulators from Xcode.");
  expect(ios).toHaveTextContent("Available on this Mac");
  expect(container.textContent).not.toMatch(/Needs a Mac/i);
});
