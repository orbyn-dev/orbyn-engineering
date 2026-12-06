// Settings › Crew › Device notifications (Crew Designs v140, frames `kc10-notify-settings*`). Black-box through the
// rendered screen: the network is the mock and the browser's Notification global is the only other stand-in.
import { act, fireEvent, render, screen, within } from "@testing-library/react";
import { beforeEach, describe, expect, it, vi } from "vitest";
import type { MockApi } from "../../../../mock/api";
import { routeHref } from "../../../product/state/route";
import { useUi, type CrewNotificationTriggers } from "../../../product/state/ui";
import { installMockFetch } from "../../../test-support";
import { CrewSettingsSection } from "../autopilot/approvals/CrewSettings";
import { DeviceNotifications } from "./DeviceNotifications";

const OFF = "Off. Nothing is raised on this computer. Items still show in Needs you and on the board.";
const THREADS_OFF = "Thread notifications in Settings › General is Off, so no system notification is raised. Choose Notifications or Both there.";
const DENIED = "Your computer is blocking notifications from Orbyn. Allow them in System Settings › Notifications (on Windows: Settings › System › Notifications), then come back. Until then Crew items show in Needs you and on the board.";
const NOT_ASKED = "Not asked yet. Choose Notifications or Both in Settings › General to allow it.";
const ALLOWED = "Allowed by your computer. Thread notifications in Settings › General is on.";
const SENTENCE = "A notification on this computer the first time something needs you: a question, a merge or a review that waits, a watch that turned failing, a start that was refused, a task that stopped. One per item, never repeated; items that arrive together are one. Items still appear in Needs you whatever this says. It uses Thread notifications in Settings › General.";

/** The browser's Notification global: only the static permission the screen reads. */
class ComputerNotification {
  static permission: NotificationPermission = "granted";
}

let mock: MockApi;

const ALL_TRIGGERS: CrewNotificationTriggers = {
  questions: true,
  approvals: true,
  blockedMerges: true,
  failingWatch: true,
  dailyDigest: true,
};

const TRIGGER_ROWS: readonly { key: keyof CrewNotificationTriggers; label: string; description: string }[] = [
  { key: "questions", label: "Questions", description: "Worker or task questions waiting for your answer." },
  { key: "approvals", label: "Approvals", description: "Command and tool approvals waiting for your decision." },
  { key: "blockedMerges", label: "Blocked merges", description: "Merges and merge gates waiting on you." },
  { key: "failingWatch", label: "Failing watch", description: "Watches that turned failing or could not run." },
  { key: "dailyDigest", label: "Daily digest", description: "Once-a-day summary after your scheduled digest time." },
];

const toggle = () => screen.getByRole("switch", { name: "Device notifications" });
const triggerSwitch = (label: string) => screen.getByRole("switch", { name: label });
const setPrefs = (
  crewNotifications: boolean,
  threadNotifications: boolean,
  crewNotificationTriggers: CrewNotificationTriggers = ALL_TRIGGERS,
) => useUi.setState({ crewNotifications, threadNotifications, crewNotificationTriggers: { ...crewNotificationTriggers } });

beforeEach(() => {
  localStorage.clear();
  mock = installMockFetch();
  window.location.hash = "";
  // Every test states all notification prefs, so no test leans on another one's leftovers.
  setPrefs(true, true, ALL_TRIGGERS);
  ComputerNotification.permission = "granted";
  vi.stubGlobal("Notification", ComputerNotification);
});

describe("Settings › Crew › Device notifications", () => {
  it("starts on", () => {
    expect(useUi.getState().crewNotifications).toBe(true);
    render(<DeviceNotifications />);
    expect(toggle()).toHaveAttribute("aria-checked", "true");
  });

  it("draws the design's label, sentence and switch", () => {
    render(<DeviceNotifications />);
    expect(screen.getByText("Device notifications")).toBeVisible();
    expect(screen.getByText(SENTENCE)).toBeVisible();
    expect(toggle()).toHaveTextContent("On");
  });

  it("says nothing is raised and what still shows when the switch is off", () => {
    setPrefs(false, false);
    render(<DeviceNotifications />);
    expect(screen.getByText(OFF)).toBeVisible();
    expect(toggle()).toHaveAttribute("aria-checked", "false");
  });

  it("points at General when Thread notifications is off, and leaves its own switch on", () => {
    setPrefs(true, false);
    render(<DeviceNotifications />);
    expect(screen.getByText(THREADS_OFF)).toBeVisible();
    expect(screen.getByRole("button", { name: "Open General" })).toBeVisible();
    expect(toggle()).toHaveAttribute("aria-checked", "true");
  });

  it("opens General from that status line", () => {
    setPrefs(true, false);
    render(<DeviceNotifications />);
    fireEvent.click(screen.getByRole("button", { name: "Open General" }));
    expect(window.location.hash).toBe(routeHref({ name: "settings", section: "general" }));
  });

  it("says how to allow notifications when the computer blocks them, and keeps the switch on", () => {
    ComputerNotification.permission = "denied";
    render(<DeviceNotifications />);
    expect(screen.getByText(DENIED)).toBeVisible();
    expect(toggle()).toHaveAttribute("aria-checked", "true");
    expect(screen.queryByRole("button", { name: "Open General" })).toBeNull();
  });

  it("says notifications are allowed when the computer grants them and General is on", () => {
    render(<DeviceNotifications />);
    expect(screen.getByText(ALLOWED)).toBeVisible();
  });

  it("says where to allow notifications while the permission is not asked yet, with no button and no prompt", () => {
    ComputerNotification.permission = "default";
    const ask = vi.fn();
    Object.assign(ComputerNotification, { requestPermission: ask });
    render(<DeviceNotifications />);
    expect(screen.getByText(NOT_ASKED)).toBeVisible();
    expect(screen.queryByRole("button", { name: "Open General" })).toBeNull();
    expect(ask).not.toHaveBeenCalled();
  });

  it("shows no status line when the browser has no Notification global", () => {
    vi.unstubAllGlobals();
    Reflect.deleteProperty(window, "Notification");
    render(<DeviceNotifications />);
    expect(screen.queryByRole("status")).toBeNull();
    expect(toggle()).toBeVisible();
  });

  it("turns the preference off with the switch, and back on", () => {
    render(<DeviceNotifications />);
    fireEvent.click(toggle());
    expect(useUi.getState().crewNotifications).toBe(false);
    expect(toggle()).toHaveAttribute("aria-checked", "false");
    expect(screen.getByText(OFF)).toBeVisible();

    fireEvent.click(toggle());
    expect(useUi.getState().crewNotifications).toBe(true);
    expect(toggle()).toHaveAttribute("aria-checked", "true");
    expect(screen.getByText(ALLOWED)).toBeVisible();
  });

  it("reads the permission again when the window gains focus", () => {
    ComputerNotification.permission = "denied";
    render(<DeviceNotifications />);
    expect(screen.getByText(DENIED)).toBeVisible();

    ComputerNotification.permission = "granted";
    act(() => {
      window.dispatchEvent(new Event("focus"));
    });
    expect(screen.getByText(ALLOWED)).toBeVisible();
    expect(screen.queryByText(DENIED)).toBeNull();
  });

  it("sits on Settings › Crew above the Daily digest row", () => {
    mock.reset("crew");
    render(<CrewSettingsSection />);
    const row = toggle().closest(".dn-row");
    const digest = screen.getByRole("region", { name: "Daily digest" }).closest(".dg-row");
    expect(row).not.toBeNull();
    expect(digest).not.toBeNull();
    expect(row!.compareDocumentPosition(digest!) & Node.DOCUMENT_POSITION_FOLLOWING).toBeTruthy();
  });

  it("renders all 5 notification triggers defaulting On with their descriptions", () => {
    render(<DeviceNotifications />);
    const list = screen.getByRole("list", { name: "Notification triggers" });
    expect(within(list).getAllByRole("listitem")).toHaveLength(5);
    for (const item of TRIGGER_ROWS) {
      expect(within(list).getByText(item.label)).toBeVisible();
      expect(within(list).getByText(item.description)).toBeVisible();
      const sw = within(list).getByRole("switch", { name: item.label });
      expect(sw).toHaveClass("ap-switch");
      expect(sw).toHaveAttribute("aria-checked", "true");
      expect(sw).toHaveTextContent("On");
      expect(sw).toBeEnabled();
    }
  });

  it("toggles each trigger switch and persists the updated map in the store and storage", () => {
    render(<DeviceNotifications />);
    for (const item of TRIGGER_ROWS) {
      const sw = triggerSwitch(item.label);
      fireEvent.click(sw);
      expect(useUi.getState().crewNotificationTriggers[item.key]).toBe(false);
      expect(sw).toHaveAttribute("aria-checked", "false");
      expect(sw).toHaveTextContent("Off");

      const stored = JSON.parse(localStorage.getItem("orbyn.prefs.v1") ?? "{}") as {
        crewNotificationTriggers?: Record<string, boolean>;
      };
      expect(stored.crewNotificationTriggers?.[item.key]).toBe(false);

      fireEvent.click(sw);
      expect(useUi.getState().crewNotificationTriggers[item.key]).toBe(true);
      expect(sw).toHaveAttribute("aria-checked", "true");
    }
  });

  it("disables trigger switches when master Device notifications is Off while keeping saved per-trigger prefs", () => {
    setPrefs(true, true, { ...ALL_TRIGGERS, questions: false, dailyDigest: false });
    render(<DeviceNotifications />);

    expect(triggerSwitch("Questions")).toHaveAttribute("aria-checked", "false");
    expect(triggerSwitch("Daily digest")).toHaveAttribute("aria-checked", "false");
    expect(triggerSwitch("Approvals")).toHaveAttribute("aria-checked", "true");

    fireEvent.click(toggle());
    expect(useUi.getState().crewNotifications).toBe(false);
    expect(useUi.getState().crewNotificationTriggers).toEqual({
      ...ALL_TRIGGERS,
      questions: false,
      dailyDigest: false,
    });

    for (const item of TRIGGER_ROWS) {
      expect(triggerSwitch(item.label)).toBeDisabled();
    }
    // Clicking a disabled switch does not flip saved state.
    fireEvent.click(triggerSwitch("Approvals"));
    expect(useUi.getState().crewNotificationTriggers.approvals).toBe(true);

    // Turning master back On re-enables switches with saved values preserved.
    fireEvent.click(toggle());
    expect(triggerSwitch("Questions")).toBeEnabled();
    expect(triggerSwitch("Questions")).toHaveAttribute("aria-checked", "false");
    expect(triggerSwitch("Daily digest")).toHaveAttribute("aria-checked", "false");
    expect(triggerSwitch("Approvals")).toHaveAttribute("aria-checked", "true");
  });
});
