import { useEffect, useRef, useState } from "react";
import { navigate } from "../../../product/state/route";
import { useUi, type CrewNotificationTriggers } from "../../../product/state/ui";
import { toFailure } from "../../../lib/useAsync";
import { NativeButton, ToggleSwitch } from "../../../ui/native";
import { crewApi } from "../autopilot/approvals/api";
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
  const [digestTime, setDigestTime] = useState("17:00");
  const [digestLoaded, setDigestLoaded] = useState(false);
  const [digestLoading, setDigestLoading] = useState(true);
  const [digestLoadError, setDigestLoadError] = useState<string | null>(null);
  const [digestSaveError, setDigestSaveError] = useState<string | null>(null);
  const [savingDigest, setSavingDigest] = useState(false);
  const [digestReload, setDigestReload] = useState(0);
  const savedTime = useRef("17:00");
  const requestedTime = useRef("17:00");
  const saveSequence = useRef(0);
  const saveQueue = useRef<Promise<void>>(Promise.resolve());
  useEffect(() => {
    const refresh = () => setPermission(readPermission());
    window.addEventListener("focus", refresh);
    return () => window.removeEventListener("focus", refresh);
  }, []);
  useEffect(() => {
    const abort = new AbortController();
    setDigestLoading(true);
    setDigestLoadError(null);
    void crewApi.digestSchedule(abort.signal).then((schedule) => {
      if (abort.signal.aborted) return;
      savedTime.current = schedule.time;
      requestedTime.current = schedule.time;
      setDigestTime(schedule.time);
      setDigestLoaded(true);
      setDigestLoading(false);
      setDigestSaveError(null);
    }, (failure: unknown) => {
      if (abort.signal.aborted) return;
      setDigestLoadError(toFailure(failure).message);
      setDigestLoaded(false);
      setDigestLoading(false);
    });
    return () => abort.abort();
  }, [digestReload]);
  const saveDigestTime = (next: string) => {
    const version = ++saveSequence.current;
    requestedTime.current = next;
    setDigestSaveError(null);
    setSavingDigest(true);
    saveQueue.current = saveQueue.current.then(async () => {
      try {
        const saved = await crewApi.setDigestSchedule({ time: next, utc_offset_minutes: -new Date().getTimezoneOffset() });
        savedTime.current = saved.time;
        if (version === saveSequence.current) {
          requestedTime.current = saved.time;
          setDigestTime((current) => (current === next ? saved.time : current));
        }
      } catch (failure) {
        if (version === saveSequence.current) {
          requestedTime.current = savedTime.current;
          setDigestSaveError(toFailure(failure).message);
          setDigestTime(savedTime.current);
        }
      } finally {
        if (version === saveSequence.current) setSavingDigest(false);
      }
    });
  };
  const commitDigestTime = () => {
    if (!digestLoaded) return;
    const next = digestTime.trim();
    if (!/^\d{2}:\d{2}$/.test(next)) {
      setDigestTime(savedTime.current);
      return;
    }
    if (next === savedTime.current && next === requestedTime.current) {
      setDigestSaveError(null);
      return;
    }
    saveDigestTime(next);
  };

  const status = !enabled ? "Crew notifications are off. Items still appear in Inbox."
    : !threads ? "Thread notifications are off. Choose Notifications or Both in General."
    : guidance(permission);
  return (
    <section className="dn-row" id="crew-device-notifications" tabIndex={-1} aria-label="Device notifications">
      <div>
        <b>Device notifications</b>
        <small>Choose which Crew updates to receive on this device across all projects.</small>
      </div>
      <div className="crew-switch-wrap">
        <span className="crew-switch-label">{enabled ? "On" : "Off"}</span>
        <ToggleSwitch className="crew-table-toggle" hideLabel label="Device notifications" checked={enabled}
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
            <div className="dn-trigger-controls">
              {key === "dailyDigest" ? (
                <input type="time" className="dn-digest-time" aria-label="Daily digest time" value={digestTime}
                  disabled={!digestLoaded || digestLoading} aria-busy={savingDigest || undefined}
                  onChange={(event) => setDigestTime(event.target.value)}
                  onBlur={commitDigestTime}
                  onKeyDown={(event) => { if (event.key === "Enter") { event.preventDefault(); event.currentTarget.blur(); } }} />
              ) : null}
              <ToggleSwitch className="crew-table-toggle" hideLabel label={label} checked={selected[key]} disabled={!enabled}
                onChange={(checked) => setPrefs({ crewNotificationTriggers: { ...selected, [key]: checked } })} />
            </div>
          </li>
        ))}
      </ul>
      {digestLoadError ? (
        <p className="field-error" role="alert">
          Couldn’t load the daily digest time. {digestLoadError}
          <NativeButton size="sm" onClick={() => setDigestReload((count) => count + 1)}>Retry</NativeButton>
        </p>
      ) : null}
      {digestSaveError ? <p className="field-error" role="alert">{digestSaveError}</p> : null}
    </section>
  );
}
