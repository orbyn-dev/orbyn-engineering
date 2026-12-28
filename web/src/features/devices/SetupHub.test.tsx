import { cleanup, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import { ApiFailure } from "../../api/client";
import { createAgentDeviceApiMock, createDevicesMock, createDevicesPlannedMock } from "../../../mock/devices";
import { installMockFetch } from "../../test-support";
import type { PlatformStatus } from "./contract";
import { setAgentApi } from "./agentApi";
import { setDevicesApi } from "./api";
import { setDevicesPlannedApi } from "./planned";
import { SetupHub } from "./setup/SetupHub";
import { ToolVersions } from "./setup/ToolVersions";

let devices: ReturnType<typeof createDevicesMock>;

beforeEach(() => {
  // The service's tool rows and install answer come from the feature mock; the platform rows and access stay Planned.
  devices = createDevicesMock();
  setDevicesApi(devices);
});

afterEach(() => { cleanup(); setAgentApi(null); setDevicesApi(null); setDevicesPlannedApi(null); vi.unstubAllGlobals(); vi.restoreAllMocks(); });

const available: PlatformStatus[] = [{ platform: "android", available: true }, { platform: "ios", available: true }];
const INSTALL_NOTE = "Install downloads agent-device 0.21.44 from the npm registry, checks it against a pinned hash, and unpacks it into Orbyn’s own folder. Nothing is run and nothing is added to your PATH.";
const MISSING_SUB = "Installs into Orbyn’s own folder";
const READY_SUB = "Version 0.21.44 · in Orbyn’s own folder";
const agent = async () => {
  await waitFor(() => expect(devices.deviceTools.reads).toBeGreaterThan(0));
  const row = screen.getByText("agent-device").closest("li");
  expect(row).not.toBeNull();
  return within(row as HTMLElement);
};

const page = (step: 1 | 2 | 3 | "done" = 1, platform: "android" | "ios" = "android") => (
  <SetupHub platforms={available} deviceToOpen={{ id: "ios:one", name: "iPhone 17 Pro", platform: "ios", state: "booted", version: "26.1", foldable: false }} initialStep={step} initialPlatform={platform} onOpen={() => {}} onClose={() => {}} />
);

it("starts on the three-step hub and opens the tools step", async () => {
  setDevicesPlannedApi(createDevicesPlannedMock());
  const user = userEvent.setup();
  render(page());
  expect(screen.getByRole("list", { name: "Device setup steps" })).toBeVisible();
  expect(screen.getByRole("heading", { name: "Choose a platform" })).toBeVisible();
  expect(screen.getByRole("radio", { name: /Android Emulator/ })).toHaveAttribute("aria-checked", "true");
  await user.click(screen.getByRole("button", { name: "Continue" }));
  expect(await screen.findByRole("heading", { name: "Tools for the Android Emulator" })).toBeVisible();
  expect(await screen.findByRole("list", { name: "Tools" })).toBeVisible();
});

it("dims the iOS platform with neutral non-Mac copy on non-Apple clients and preselects Android", async () => {
  vi.spyOn(window.navigator, "userAgent", "get").mockReturnValue("Mozilla/5.0 (Windows NT 10.0; Win64; x64)");
  setDevicesPlannedApi(createDevicesPlannedMock());
  render(page());
  const ios = screen.getByRole("radio", { name: /iOS Simulator/ });
  expect(ios).toBeDisabled();
  expect(ios).toHaveTextContent("iPhone and iPad simulators from Xcode.");
  expect(ios).toHaveTextContent("Needs a Mac. Not available on this computer.");
  expect(ios).not.toHaveTextContent(/Windows/);
  expect(screen.getByRole("radio", { name: /Android Emulator/ })).toHaveAttribute("aria-checked", "true");
});

it("shows the vendor's steps and a required tool blocks Continue", async () => {
  const planned = createDevicesPlannedMock();
  setDevicesPlannedApi(planned);
  const user = userEvent.setup();
  render(page(2, "android"));
  expect(await screen.findByText("Platform tools (adb)")).toBeVisible();
  expect(screen.getByRole("button", { name: "Continue" })).toBeDisabled();
  await user.click(screen.getAllByRole("button", { name: "Show steps" })[0]!);
  expect(await screen.findByText("Steps from the Android developers")).toBeVisible();
  expect(screen.getByText(/sdkmanager "platform-tools"/)).toBeVisible();
  expect(screen.getByRole("link", { name: /developer.android.com/ })).toHaveAttribute("href", "https://developer.android.com/studio");
  await user.click(screen.getByRole("button", { name: "Check again" }));
  await waitFor(() => expect(planned.checks).toBe(1));
});

it("shows the service's platform sentence when a required tool is missing", async () => {
  setDevicesPlannedApi(createDevicesPlannedMock({ iosMissing: true }));
  render(
    <SetupHub
      platforms={[{ platform: "ios", available: false, code: "tool_missing", message: "Xcode was not found. Install Xcode, then try again." }]}
      deviceToOpen={null}
      initialStep={2}
      initialPlatform="ios"
      onOpen={() => {}}
      onClose={() => {}}
    />,
  );
  expect(await screen.findByText("Xcode was not found. Install Xcode, then try again.")).toBeVisible();
  expect(await screen.findByText("Xcode command line tools")).toBeVisible();
  expect(screen.getByRole("button", { name: "Continue" })).toBeDisabled();
});

it("draws agent-device last and Missing with the install note, and asks for nothing until Install is clicked", async () => {
  setDevicesPlannedApi(createDevicesPlannedMock());
  const user = userEvent.setup();
  render(page(2, "android"));
  await agent();
  const list = await screen.findByRole("list", { name: "Tools" });
  const rows = within(list).getAllByRole("listitem");
  expect(rows.at(-1)).toHaveTextContent("agent-device");
  const row = within(rows.at(-1)!);
  expect(row.getByText("Missing")).toBeVisible();
  expect(row.getByText(MISSING_SUB)).toBeVisible();
  expect(row.getByRole("button", { name: "Install" })).toBeVisible();
  expect(row.queryByRole("button", { name: "Show steps" })).toBeNull();
  expect(row.getByText(INSTALL_NOTE)).toBeVisible();
  expect(devices.deviceTools.installs).toBe(0);
  await user.click(row.getByRole("button", { name: "Install" }));
  await waitFor(() => expect(devices.deviceTools.installs).toBe(1));
});

it("draws a ready read with the route's version line, no button and no install note", async () => {
  devices.deviceTools.setAgentDevice("ready", { version: "0.21.44" });
  setDevicesPlannedApi(createDevicesPlannedMock());
  render(page(2, "android"));
  await screen.findByText(READY_SUB);
  const row = await agent();
  expect(row.getByText("Ready")).toBeVisible();
  expect(row.getByText(READY_SUB)).toBeVisible();
  expect(row.queryByRole("button")).toBeNull();
  expect(screen.queryByText(INSTALL_NOTE)).toBeNull();
  expect(devices.deviceTools.installs).toBe(0);
});

it("shows one busy Installing state, then re-reads the tool row to Ready with the version line and no note", async () => {
  setDevicesPlannedApi(createDevicesPlannedMock());
  const release = devices.deviceTools.holdInstall();
  const user = userEvent.setup();
  render(page(2, "android"));
  await agent();
  await user.click(await screen.findByRole("button", { name: "Install" }));
  expect(await screen.findByRole("button", { name: "Installing…" })).toBeDisabled();
  const installing = await agent();
  expect(installing.getAllByText("Installing…").length).toBe(2);
  expect(installing.getByText(INSTALL_NOTE)).toBeVisible();
  expect(screen.queryByRole("progressbar")).toBeNull();
  expect(screen.queryByRole("button", { name: /Copy log|Cancel/ })).toBeNull();
  release();
  await waitFor(() => expect(devices.deviceTools.reads).toBe(2));
  await screen.findByText(READY_SUB);
  await waitFor(() => expect(screen.queryByRole("button", { name: "Installing…" })).toBeNull());
  const ready = await agent();
  expect(ready.getByText("Ready")).toBeVisible();
  expect(ready.getByText(READY_SUB)).toBeVisible();
  expect(ready.queryByRole("button")).toBeNull();
  expect(screen.queryByText(INSTALL_NOTE)).toBeNull();
});

it("shows a failed install's own sentence in red, keeps Missing and offers Try again", async () => {
  setDevicesPlannedApi(createDevicesPlannedMock());
  devices.deviceTools.nextInstall({ state: "failed", error: "agent-device could not be installed. Try again." });
  const user = userEvent.setup();
  render(page(2, "android"));
  await agent();
  await user.click(await screen.findByRole("button", { name: "Install" }));
  const alert = await screen.findByRole("alert");
  expect(alert).toHaveTextContent("agent-device could not be installed. Try again.");
  const row = await agent();
  expect(row.getByText("Missing")).toBeVisible();
  expect(row.getByRole("button", { name: "Try again" })).toBeVisible();
  expect(row.getByText(INSTALL_NOTE)).toBeVisible();
  expect(devices.deviceTools.reads).toBe(1);
  await user.click(row.getByRole("button", { name: "Try again" }));
  await screen.findByText(READY_SUB);
  expect(screen.queryByRole("alert")).toBeNull();
  expect(devices.deviceTools.installs).toBe(2);
});

it("shows the service's install_busy sentence and puts the button back to Install", async () => {
  setDevicesPlannedApi(createDevicesPlannedMock());
  devices.deviceTools.nextInstall({ code: "install_busy" });
  const user = userEvent.setup();
  render(page(2, "android"));
  await agent();
  await user.click(await screen.findByRole("button", { name: "Install" }));
  expect(await screen.findByRole("alert")).toHaveTextContent("Another agent-device install is already running.");
  const row = await agent();
  expect(row.getByRole("button", { name: "Install" })).toBeVisible();
  expect(row.queryByRole("button", { name: "Try again" })).toBeNull();
});

it("shows the service's person sentence when a 403 refuses the install through the real client", async () => {
  setDevicesApi(null);
  const service = installMockFetch();
  service.deviceTools.nextInstall({ code: "desktop_required", message: "This action needs the person at the desktop app." });
  setDevicesPlannedApi(createDevicesPlannedMock());
  const user = userEvent.setup();
  render(page(2, "android"));
  await screen.findByText("agent-device");
  const row = within(screen.getByText("agent-device").closest("li")!);
  await user.click(row.getByRole("button", { name: "Install" }));
  expect(await screen.findByRole("alert")).toHaveTextContent("This action needs the person at the desktop app.");
  expect(service.deviceTools.installs).toBe(1);
  expect(row.getByRole("button", { name: "Install" })).toBeVisible();
  expect(row.queryByRole("button", { name: "Try again" })).toBeNull();
});

it("falls back to the person sentence when a 403 carries none of its own", async () => {
  setDevicesApi(null);
  const service = installMockFetch();
  service.deviceTools.nextInstall({ code: "desktop_required", message: "" });
  setDevicesPlannedApi(createDevicesPlannedMock());
  const user = userEvent.setup();
  render(page(2, "android"));
  await screen.findByText("agent-device");
  const row = within(screen.getByText("agent-device").closest("li")!);
  await user.click(row.getByRole("button", { name: "Install" }));
  expect(await screen.findByRole("alert")).toHaveTextContent("This action needs the person at the desktop app.");
  expect(row.getByRole("button", { name: "Install" })).toBeVisible();
});

it("installs through the real client and re-reads the route to Ready", async () => {
  setDevicesApi(null);
  const service = installMockFetch();
  setDevicesPlannedApi(createDevicesPlannedMock());
  const user = userEvent.setup();
  render(page(2, "android"));
  await screen.findByText("agent-device");
  const row = within(screen.getByText("agent-device").closest("li")!);
  await user.click(row.getByRole("button", { name: "Install" }));
  await screen.findByText(READY_SUB);
  expect(service.deviceTools.installs).toBe(1);
  expect(service.deviceTools.reads).toBe(2);
});

it("draws a failed agent-device read with its own Node.js note and no button, and Check again re-reads", async () => {
  devices.deviceTools.setAgentDevice("failed", { note: "agent-device needs Node.js." });
  setDevicesPlannedApi(createDevicesPlannedMock());
  const user = userEvent.setup();
  render(page(2, "android"));
  await screen.findByText("agent-device needs Node.js.");
  const row = await agent();
  expect(row.getByText("Failed")).toBeVisible();
  expect(row.queryByRole("button")).toBeNull();
  expect(screen.queryByText(INSTALL_NOTE)).toBeNull();
  await user.click(screen.getByRole("button", { name: "Check again" }));
  await waitFor(() => expect(devices.deviceTools.reads).toBe(2));
  expect(devices.deviceTools.installs).toBe(0);
});

it("keeps Continue on the required platform tools alone while agent-device is missing", async () => {
  const planned = createDevicesPlannedMock();
  planned.setTools("android", [
    { id: "platform-tools", name: "Platform tools (adb)", required: true, state: "ready", version: "35.0.2", latest: null },
    { id: "emulator", name: "Android Emulator", required: true, state: "ready", version: "35.1.4", latest: null },
  ]);
  setDevicesPlannedApi(planned);
  render(page(2, "android"));
  await screen.findByText("Platform tools (adb)");
  await agent();
  expect(screen.getByRole("button", { name: "Continue" })).toBeEnabled();
});

it("turns agent access on through the service and finishes with the device summary", async () => {
  const agentApi = createAgentDeviceApiMock();
  setAgentApi(agentApi);
  setDevicesPlannedApi(createDevicesPlannedMock());
  const user = userEvent.setup();
  render(page(3, "android"));
  const toggle = await screen.findByRole("switch", { name: "Let agents use devices" });
  await waitFor(() => expect(toggle).toBeEnabled());
  expect(toggle).toHaveAttribute("aria-checked", "false");
  expect(agentApi.writes).toEqual([]);
  await user.click(toggle);
  await waitFor(() => expect(agentApi.writes).toEqual([{ type: "access", enabled: true }]));
  await waitFor(() => expect(toggle).toHaveAttribute("aria-checked", "true"));
  await user.click(screen.getByRole("button", { name: "Finish" }));
  expect(await screen.findByRole("heading", { name: "Devices are ready" })).toBeVisible();
  expect(await screen.findByText("On. Agents can use devices when a run asks.")).toBeVisible();
  expect(screen.getByRole("button", { name: "Open iPhone 17 Pro" })).toBeVisible();
});

it("draws the Planned note on step 3 when the service has no agent-access route", async () => {
  const agentApi = createAgentDeviceApiMock();
  agentApi.failNextRead("not_found");
  setAgentApi(agentApi);
  render(page(3, "android"));
  expect(await screen.findByText("Agent access is not available on this service yet; it always stays off.")).toBeVisible();
  expect(screen.getByRole("switch", { name: "Let agents use devices" })).toBeDisabled();
  expect(agentApi.writes).toEqual([]);
});

it("says the setup is Planned and keeps Continue shut when the service has no tool route either", async () => {
  setDevicesApi({ ...devices, tools: async () => { throw new ApiFailure("not_found", "No such route.", 404); } });
  render(page(2, "android"));
  expect(await screen.findByText(/Tool checks aren’t available on this service yet/)).toBeVisible();
  expect(screen.getByRole("button", { name: "Continue" })).toBeDisabled();
});

it("takes the platform's tool rows from the service when the Planned client answers nothing, so Continue reaches Agent access", async () => {
  const agentApi = createAgentDeviceApiMock();
  setAgentApi(agentApi);
  const user = userEvent.setup();
  render(page(2, "android"));
  const list = await screen.findByRole("list", { name: "Tools" });
  expect(within(list).getByText("adb")).toBeVisible();
  expect(within(list).getByText("emulator")).toBeVisible();
  expect(within(list).queryByText("xcrun")).toBeNull();
  expect(screen.queryByText(/Tool checks aren’t available on this service yet/)).toBeNull();
  const next = screen.getByRole("button", { name: "Continue" });
  await waitFor(() => expect(next).toBeEnabled());
  await user.click(next);
  expect(await screen.findByRole("switch", { name: "Let agents use devices" })).toBeVisible();
});

it("keeps Continue shut and says how to fix it while a required tool of the service is missing", async () => {
  setDevicesApi(createDevicesMock({ tools: [
    { id: "adb", name: "adb", required: true, state: "ready", version: "35.0.2" },
    { id: "emulator", name: "emulator", required: true, state: "missing" },
    { id: "xcrun", name: "xcrun", required: true, state: "ready" },
  ] }));
  render(page(2, "android"));
  const list = await screen.findByRole("list", { name: "Tools" });
  expect(within(list).getByText(/Not found on this computer\. Orbyn installs no toolchain/)).toBeVisible();
  expect(within(list).getByText(/Version 35\.0\.2/)).toBeVisible();
  expect(screen.getByRole("button", { name: "Continue" })).toBeDisabled();
});

it("needs only xcrun on iOS", async () => {
  setDevicesApi(createDevicesMock({ tools: [
    { id: "adb", name: "adb", required: true, state: "missing" },
    { id: "emulator", name: "emulator", required: true, state: "missing" },
    { id: "xcrun", name: "xcrun", required: true, state: "ready" },
  ] }));
  render(page(2, "ios"));
  const list = await screen.findByRole("list", { name: "Tools" });
  expect(within(list).getByText("xcrun")).toBeVisible();
  expect(within(list).queryByText("adb")).toBeNull();
  await waitFor(() => expect(screen.getByRole("button", { name: "Continue" })).toBeEnabled());
});

it("checks tool versions, shows Not checked offline, and opens the vendor's steps", async () => {
  setDevicesPlannedApi(createDevicesPlannedMock({ offline: true }));
  const user = userEvent.setup();
  render(<ToolVersions onBack={() => {}} initialOpenSteps={["ios-runtime"]} />);
  expect(await screen.findByText("Could not check for updates. You are offline, so these are the versions found on this computer.")).toBeVisible();
  expect(screen.getAllByText("Not checked").length).toBeGreaterThan(0);
  expect(await screen.findByText("How to update the iOS Simulator runtime (example)")).toBeVisible();
  expect(screen.getByRole("link", { name: /developer.apple.com/ })).toBeVisible();
  await user.click(screen.getByRole("button", { name: "Check again" }));
  expect(await screen.findByText("Checked 14:02")).toBeVisible();
});

it("keeps the version labels while a check runs", async () => {
  setDevicesPlannedApi(createDevicesPlannedMock({ delayMs: 40 }));
  render(<ToolVersions onBack={() => {}} />);
  expect(screen.getAllByText("Checking…").length).toBeGreaterThan(0);
  expect(await screen.findByRole("list", { name: "Tool versions" })).toBeVisible();
});

const serviceRows = {
  tools: [
    { id: "adb", name: "adb", required: true, state: "ready", version: "35.0.2" },
    { id: "emulator", name: "Android Emulator", required: true, state: "missing" },
    { id: "agent-device", name: "agent-device", required: false, state: "failed", note: "agent-device could not be read." },
  ],
  checked_at: "2026-12-02T14:02:00Z",
};

it("says tool versions are Planned without drawing rows when the service has no tools route", async () => {
  setDevicesApi(null);
  vi.stubGlobal("fetch", vi.fn(async () => new Response(JSON.stringify({ error: { code: "not_found", message: "Not found." } }), { status: 404, headers: { "content-type": "application/json" } })));
  render(<ToolVersions onBack={() => {}} />);
  expect(await screen.findByText(/Tool versions aren’t available on this service yet/)).toBeVisible();
  expect(screen.queryByRole("list", { name: "Tool versions" })).toBeNull();
  expect(screen.getByRole("button", { name: "Check now" })).toBeDisabled();
});

it("draws the installed versions the service reports, with no comparison or update claims", async () => {
  setDevicesApi(null);
  const reads = vi.fn(async (_url: string, _init?: RequestInit) => new Response(JSON.stringify(serviceRows), { status: 200, headers: { "content-type": "application/json" } }));
  vi.stubGlobal("fetch", reads);
  const user = userEvent.setup();
  render(<ToolVersions onBack={() => {}} />);
  const list = await screen.findByRole("list", { name: "Tool versions" });
  const row = (name: string) => within(within(list).getByText(name).closest("li") as HTMLElement);
  expect(row("adb").getByText("Ready")).toBeVisible();
  expect(row("adb").getByText("Version 35.0.2")).toBeVisible();
  expect(row("Android Emulator").getByText("Missing")).toBeVisible();
  expect(row("Android Emulator").getByText("Not found on this computer")).toBeVisible();
  expect(row("agent-device").getByText("Failed")).toBeVisible();
  expect(row("agent-device").getByText("agent-device could not be read.")).toBeVisible();
  expect(screen.queryByText(/Update available/)).toBeNull();
  expect(screen.queryByText(/latest/i)).toBeNull();
  expect(screen.queryByText(/tested with/)).toBeNull();
  expect(screen.queryByText(/Tool versions aren’t available/)).toBeNull();
  expect(screen.getByText(/^Checked \d\d:\d\d$/)).toBeVisible();
  expect(reads).toHaveBeenCalledTimes(1);
  await user.click(screen.getByRole("button", { name: "Check again" }));
  await waitFor(() => expect(reads).toHaveBeenCalledTimes(2));
});

it("keeps a hostile tool name as text", async () => {
  const planned = createDevicesPlannedMock();
  planned.setTools("android", [{ id: "x", name: "<img src=x onerror=alert(1)>", required: true, state: "missing", version: null, latest: null, steps: { title: "<script>1</script>", text: "x" } }]);
  setDevicesPlannedApi(planned);
  const { container } = render(page(2, "android"));
  expect(await screen.findByText("<img src=x onerror=alert(1)>")).toBeVisible();
  expect(container.querySelector("img, script")).toBeNull();
});

it("has a Copy button for a vendor command whose action does not run an install", async () => {
  const planned = createDevicesPlannedMock();
  setDevicesPlannedApi(planned);
  const user = userEvent.setup();
  render(page(2, "android"));
  await screen.findByText("Platform tools (adb)");
  await user.click(screen.getAllByRole("button", { name: "Show steps" })[0]!);
  expect(screen.getByRole("button", { name: "Copy command" })).toBeVisible();
  expect(planned.installs).toBe(0);
});

it("focuses the step heading on step transitions without stealing focus on initial mount", async () => {
  const planned = createDevicesPlannedMock();
  planned.setTools("android", [{ id: "adb", name: "Platform tools (adb)", required: true, state: "ready", version: "35.0.2", latest: null }]);
  setDevicesPlannedApi(planned);
  const user = userEvent.setup();
  render(page(1, "android"));

  const step1Heading = screen.getByRole("heading", { name: "Choose a platform" });
  expect(step1Heading).toHaveAttribute("tabindex", "-1");
  expect(step1Heading).not.toHaveFocus();

  await user.click(screen.getByRole("button", { name: "Continue" }));
  const step2Heading = await screen.findByRole("heading", { name: "Tools for the Android Emulator" });
  expect(step2Heading).toHaveFocus();

  await waitFor(() => expect(screen.getByRole("button", { name: "Continue" })).toBeEnabled());
  await user.click(screen.getByRole("button", { name: "Continue" }));
  const step3Heading = await screen.findByRole("heading", { name: "Agent access" });
  expect(step3Heading).toHaveFocus();

  await user.click(screen.getByRole("button", { name: "Finish" }));
  const doneHeading = await screen.findByRole("heading", { name: "Devices are ready" });
  expect(doneHeading).toHaveFocus();

  await user.click(screen.getByRole("button", { name: "Change" }));
  expect(await screen.findByRole("heading", { name: "Agent access" })).toHaveFocus();
});
