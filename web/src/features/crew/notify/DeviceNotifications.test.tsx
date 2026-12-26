import { act, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, expect, it, onTestFinished, vi } from "vitest";
import { useUi } from "../../../product/state/ui";
import { installMockFetch } from "../../../test-support";
import { holdFetch } from "../../../wire.test-support";
import { DeviceNotifications } from "./DeviceNotifications";

const all = { questions: true, approvals: true, blockedMerges: true, failingWatch: true, dailyDigest: true };

beforeEach(() => {
  installMockFetch().reset("crew");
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

const digestPosts = () => vi.mocked(fetch).mock.calls.filter(([url, init]) =>
  String(url) === "/api/crew/autopilot/digest/schedule/set" && init?.method === "POST");
const digestBody = (call: readonly unknown[]) => JSON.parse(String((call[1] as RequestInit | undefined)?.body));

// The browser reports minutes west of UTC. JSON serializes negative zero as zero.
it.each([
  { browserOffset: 0, wireOffset: 0 },
  { browserOffset: -330, wireOffset: 330 },
  { browserOffset: 480, wireOffset: -480 },
])("saves the daily digest time only on blur with UTC offset $wireOffset", async ({ browserOffset, wireOffset }) => {
  const offset = vi.spyOn(Date.prototype, "getTimezoneOffset").mockReturnValue(browserOffset);
  onTestFinished(() => offset.mockRestore());
  render(<DeviceNotifications />);
  const time = await screen.findByLabelText("Daily digest time");
  await waitFor(() => expect(time).toBeEnabled());
  expect(time).toHaveValue("17:00");
  fireEvent.change(time, { target: { value: "09:30" } });
  expect(digestPosts()).toHaveLength(0);
  expect(time).toHaveValue("09:30");
  fireEvent.blur(time);
  await waitFor(() => expect(digestPosts()).toHaveLength(1));
  expect(digestBody(digestPosts()[0]!)).toEqual({ time: "09:30", utc_offset_minutes: wireOffset });
  expect(time).toHaveValue("09:30");
});

it("restores the stored digest time and shows the error when the save fails", async () => {
  installMockFetch().reset("crew-digest-save-fail");
  render(<DeviceNotifications />);
  const time = await screen.findByLabelText("Daily digest time");
  await waitFor(() => expect(time).toBeEnabled());
  fireEvent.change(time, { target: { value: "09:30" } });
  fireEvent.blur(time);
  expect(await screen.findByRole("alert")).toHaveTextContent("Orbyn hit an internal error.");
  expect(time).toHaveValue("17:00");
});

it("shows an initial digest load failure with Retry instead of hiding it", async () => {
  const mock = installMockFetch();
  mock.reset("crew");
  mock.fail("/api/crew/autopilot/digest/schedule", 1, 500, "internal", "The digest schedule could not be read.", "GET");
  render(<DeviceNotifications />);
  const alert = await screen.findByRole("alert");
  expect(alert).toHaveTextContent("Couldn’t load the daily digest time. The digest schedule could not be read.");
  const user = userEvent.setup();
  await user.click(within(alert).getByRole("button", { name: "Retry" }));
  const time = await screen.findByLabelText("Daily digest time");
  await waitFor(() => expect(time).toBeEnabled());
  expect(time).toHaveValue("17:00");
  expect(screen.queryByRole("alert")).toBeNull();
});

it("keeps the digest input editable while saving and serializes the latest time", async () => {
  const held = holdFetch("POST", "/api/crew/autopilot/digest/schedule/set");
  render(<DeviceNotifications />);
  const time = await screen.findByLabelText("Daily digest time");
  await waitFor(() => expect(time).toBeEnabled());
  fireEvent.change(time, { target: { value: "09:30" } });
  fireEvent.blur(time);
  await waitFor(() => expect(digestPosts()).toHaveLength(1));
  expect(time).toBeEnabled();
  fireEvent.change(time, { target: { value: "10:00" } });
  fireEvent.blur(time);
  await act(async () => { held.release(); });
  await waitFor(() => expect(digestPosts()).toHaveLength(2));
  expect(digestPosts().map((call) => digestBody(call).time)).toEqual(["09:30", "10:00"]);
  await waitFor(() => expect(time).toHaveValue("10:00"));
});

it("saves the old digest time again when changing back while a save is in flight", async () => {
  const held = holdFetch("POST", "/api/crew/autopilot/digest/schedule/set");
  render(<DeviceNotifications />);
  const time = await screen.findByLabelText("Daily digest time");
  await waitFor(() => expect(time).toBeEnabled());
  fireEvent.change(time, { target: { value: "09:30" } });
  fireEvent.blur(time);
  await waitFor(() => expect(digestPosts()).toHaveLength(1));
  fireEvent.change(time, { target: { value: "17:00" } });
  fireEvent.blur(time);
  await act(async () => { held.release(); });
  await waitFor(() => expect(digestPosts()).toHaveLength(2));
  expect(digestPosts().map((call) => digestBody(call).time)).toEqual(["09:30", "17:00"]);
  await waitFor(() => expect(time).toHaveValue("17:00"));
});
