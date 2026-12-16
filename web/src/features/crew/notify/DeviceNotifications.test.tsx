import { fireEvent, render, screen, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import { useUi } from "../../../product/state/ui";
import { installMockFetch } from "../../../test-support";
import { DeviceNotifications } from "./DeviceNotifications";

const all = { questions: true, approvals: true, blockedMerges: true, failingWatch: true, dailyDigest: true };

beforeEach(() => {
  installMockFetch();
  useUi.setState({ threadNotifications: true, crewNotifications: true, crewNotificationTriggers: { ...all } });
});

afterEach(() => vi.unstubAllGlobals());

it("refreshes a denied permission on focus without asking for permission", () => {
  const notifications = { permission: "denied", requestPermission: vi.fn() };
  vi.stubGlobal("Notification", notifications);
  render(<DeviceNotifications />);
  const row = within(screen.getByRole("region", { name: "Device notifications" }));
  expect(row.getByRole("status")).toHaveTextContent("Notifications are blocked by your computer.");
  notifications.permission = "granted";
  fireEvent.focus(window);
  expect(row.getByRole("status")).toHaveTextContent("Your computer allows notifications");
  expect(notifications.requestPermission).not.toHaveBeenCalled();
});

it("keeps the five independent trigger choices when the master switch is turned off and back on", async () => {
  const user = userEvent.setup();
  render(<DeviceNotifications />);
  const master = screen.getByRole("switch", { name: "Device notifications" });
  const list = within(screen.getByRole("list", { name: "Notification triggers" }));
  const names = ["Questions", "Approvals", "Blocked merges", "Failing watch", "Daily digest"];
  const switches = names.map((name) => list.getByRole("switch", { name }));
  for (const control of switches) expect(control).toBeChecked();
  await user.click(list.getByRole("switch", { name: "Approvals" }));
  await user.click(master);
  expect(master).not.toBeChecked();
  for (const control of switches) expect(control).toBeDisabled();
  await user.click(master);
  for (const control of switches) expect(control).toBeEnabled();
  expect(list.getByRole("switch", { name: "Approvals" })).not.toBeChecked();
  expect(useUi.getState().crewNotificationTriggers).toEqual({ ...all, approvals: false });
});

it("directs people to General when thread alerts are off, without enabling alerts for them", async () => {
  const user = userEvent.setup();
  useUi.setState({ threadNotifications: false });
  render(<DeviceNotifications />);
  expect(screen.getByRole("status")).toHaveTextContent("Thread notifications are off");
  await user.click(screen.getByRole("button", { name: "Open General" }));
  expect(window.location.hash).toBe("#/settings/general");
  expect(useUi.getState().threadNotifications).toBe(false);
});
