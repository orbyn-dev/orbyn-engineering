import { useEffect, useState } from "react";
import { navigate } from "../../../product/state/route";
import { useUi, type CrewNotificationTriggers } from "../../../product/state/ui";
import { NativeButton, ToggleSwitch } from "../../../ui/native";
import "./DeviceNotifications.css";

const triggers: readonly [keyof CrewNotificationTriggers, string, string][] = [
  ["questions", "Questions", "A worker needs your answer."],
  ["approvals", "Approvals", "A command or tool needs your approval."],
  ["blockedMerges", "Blocked merges", "A merge is waiting for your decision."],
  ["failingWatch", "Failing watch", "A watch failed or could not run."],
  ["dailyDigest", "Daily digest", "A summary at your scheduled digest time."],
];

const readPermission = () => window.Notification?.permission;

function guidance(permission: NotificationPermission | undefined) {
  switch (permission) {
    case "denied":
      return "Notifications are blocked by your computer. Allow Orbyn in System Settings › Notifications on macOS or Settings › System › Notifications on Windows.";
    case "default":
      return "Choose Notifications or Both for Thread notifications in General to request permission.";
    case "granted":
      return "Your computer allows notifications when Orbyn is in the background.";
    default:
      return "Device notifications are unavailable in this browser.";
  }
}

/** Crew filters the alerts enabled in General. Only General requests system permission. */
export function DeviceNotifications() {
  const enabled = useUi((state) => state.crewNotifications);
  const threads = useUi((state) => state.threadNotifications);
  const selected = useUi((state) => state.crewNotificationTriggers);
  const setPrefs = useUi((state) => state.setPrefs);
  const [permission, setPermission] = useState(readPermission);
  useEffect(() => {
    const refresh = () => setPermission(readPermission());
    window.addEventListener("focus", refresh);
    return () => window.removeEventListener("focus", refresh);
  }, []);

  const status = !enabled ? "Crew notifications are off. Items still appear in Inbox."
    : !threads ? "Thread notifications are off. Choose Notifications or Both in General."
    : guidance(permission);
  return (
    <section className="dn-row" aria-label="Device notifications">
      <div>
        <b>Device notifications</b>
        <small>Choose which Crew updates to receive on this device across all projects.</small>
      </div>
      <div className="crew-switch-wrap">
        <span className="crew-switch-label">{enabled ? "On" : "Off"}</span>
        <ToggleSwitch className="crew-table-toggle" label="Device notifications" checked={enabled}
          onChange={(crewNotifications) => setPrefs({ crewNotifications })} />
      </div>
      <p className="dn-status" role="status">
        <span>{status}</span>
        {enabled && (!threads || permission === "default") && (
          <NativeButton size="sm" variant="secondary" onClick={() => navigate({ name: "settings", section: "general" })}>
            Open General
          </NativeButton>
        )}
      </p>
      <ul className="dn-triggers" aria-label="Notification triggers">
        {triggers.map(([key, label, description]) => (
          <li key={key} className="dn-trigger">
            <div><b>{label}</b><small>{description}</small></div>
            <ToggleSwitch className="crew-table-toggle" label={label} checked={selected[key]} disabled={!enabled}
              onChange={(checked) => setPrefs({ crewNotificationTriggers: { ...selected, [key]: checked } })} />
          </li>
        ))}
      </ul>
    </section>
  );
}
