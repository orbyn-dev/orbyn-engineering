import { settingsLabel } from "../settingsSearch";
import { useEffect, useState } from "react";
import { useCrewFlag } from "../../crew";
import { api } from "../api";
import { useAsync } from "../../../lib/useAsync";
import { useUi } from "../../../product/state/ui";
import { Segmented } from "../../../ui/Segmented";
import { SettingGroup, SettingRow } from "../rows/SettingRow";
import { DesktopApp } from "./DesktopApp";
import { AdvancedGroup } from "../rows/AdvancedGroup";
import { PreferenceGroups } from "../rows/PreferenceRows";
import { Toggle } from "./parts";
import { WelcomeStepsRows } from "./WelcomeStepsRows";
import { ACTIVITY_PROFILE_DESCRIPTION, BackgroundPauseStatus, useBackgroundPause } from "./BackgroundPauseBlock";

/**
 * A number with its unit beside it, kept within min and max and saved when the field loses focus.
 * The draft follows the stored value, so an async update or reverted save shows the stored value;
 * whole numbers are the default, because the service refuses fractions for these fields.
 */
export function NumberWithUnit({ value, unit, label, save, disabled, min = 1, max, decimal = false }: {
  value: unknown; unit: string; label: string; save(next: number): void; disabled: boolean; min?: number; max?: number; decimal?: boolean;
}) {
  const stored = typeof value === "number" && Number.isFinite(value) ? value : undefined;
  const [draft, setDraft] = useState(stored !== undefined ? String(stored) : "");
  useEffect(() => { setDraft(stored !== undefined ? String(stored) : ""); }, [stored]);
  return (
    <span className="unit-field">
      <input type="number" min={min} max={max} step={decimal ? "any" : 1} aria-label={label} disabled={disabled} value={draft}
        onChange={(event) => setDraft(event.target.value)}
        onBlur={() => {
          const text = draft.trim();
          const typed = Number(text);
          // An emptied field goes back to the stored value: saving nothing would leave
          // the row reading differently from what the service holds.
          if (text === "" || !Number.isFinite(typed) || (!decimal && !Number.isInteger(typed))) {
            setDraft(stored !== undefined ? String(stored) : "");
            return;
          }
          const next = Math.min(max ?? Number.POSITIVE_INFINITY, Math.max(min, typed));
          setDraft(String(next));
          if (next !== value) save(next);
        }} />
      <span className="t3">{unit}</span>
    </span>
  );
}

export function GeneralSection() {
  const notifications = useUi((state) => state.threadNotifications);
  const inApp = useUi((state) => state.inAppNotifications);
  const taskRunNotifications = useUi((state) => state.taskRunNotifications);
  const setPrefs = useUi((state) => state.setPrefs);
  const sound = useUi((state) => state.threadSound);
  const crewOn = useCrewFlag();
  // ⌘Q is the macOS desktop app's key, so its confirmation is the only row drawn there.
  const info = useAsync("environment-identity", (signal) => api.info(signal));
  const macos = info.data?.platform === "macos";
  const background = useBackgroundPause();

  return (
    <>
      <WelcomeStepsRows />
      <SettingGroup title="Notifications">
        <SettingRow title={settingsLabel("general-thread-notifications")} description="When a thread finishes, fails or needs you">
          <Segmented
            label="Thread notifications"
            value={notifications ? (sound ? "both" : "alert") : sound ? "sound" : "off"}
            options={[
              { value: "off", label: "Off" },
              { value: "alert", label: "Notifications" },
              { value: "sound", label: "Sound" },
              { value: "both", label: "Both" },
            ]}
            onChange={(value) => {
              const alert = value === "alert" || value === "both";
              if (alert && "Notification" in window) void Notification.requestPermission();
              setPrefs({ threadNotifications: alert, threadSound: value === "sound" || value === "both" });
            }}
          />
        </SettingRow>
        <Toggle
          title={settingsLabel("general-in-app-notifications")}
          description="A toast when another thread finishes, fails or needs input"
          on={inApp}
          set={(on) => setPrefs({ inAppNotifications: on })}
        />
        <Toggle
          title={settingsLabel("general-scheduled-run-alerts")}
          description="Notify when a scheduled or follow-up run finishes or fails."
          on={taskRunNotifications}
          set={(on) => setPrefs({ taskRunNotifications: on })}
        />
      </SettingGroup>
      <PreferenceGroups groups={[{ title: "", rows: [
        {
          key: "terminal_attention_enabled",
          title: settingsLabel("general-terminal-agents-waiting"),
          description: "Notify when a terminal agent pauses for your input.",
        },
      ] }]} />
      <PreferenceGroups groups={[{ title: "App & power", rows: [
        {
          key: "default_thread_env_mode",
          title: settingsLabel("general-new-threads-start-in"),
          description: "Work in your current folder, or in an isolated copy (worktree).",
          options: [
            { value: "local", label: "Current checkout" },
            { value: "worktree", label: "A new worktree" },
          ],
        },
        {
          key: "keep_awake_during_runs",
          title: settingsLabel("general-keep-the-computer-awake-during-runs"),
          description: "Stop the computer sleeping while a task runs. The screen can still sleep.",
        },
        ...(macos ? [{
          key: "quit_confirmation",
          title: settingsLabel("general-quit-confirmation"),
          description: "How ⌘Q quits the desktop app on macOS. The Quit menu item quits.",
          segmented: true,
          options: [
            { value: "direct", label: "Quit at once" },
            { value: "hold", label: "Hold ⌘Q" },
            { value: "double_press", label: "Press ⌘Q twice" },
          ],
        }] : []),
        {
          key: "background_activity_profile",
          title: settingsLabel("general-activity-profile"),
          description: ACTIVITY_PROFILE_DESCRIPTION,
          segmented: true,
          options: [
            { value: "balanced", label: "Balanced" },
            { value: "saver", label: "Saver" },
            { value: "performance", label: "Performance" },
          ],
        },
      ] }]} />
      <BackgroundPauseStatus state={background} />
      <DesktopApp />
      <AdvancedGroup id="general-advanced" label="Advanced" summary="Provider updates, saved logins, pull request polling, and Crew budget">
        <PreferenceGroups groups={[{ title: "", rows: [
          { key: "enable_provider_update_checks", title: settingsLabel("general-check-providers-for-updates"), description: "Look for newer versions of installed AI providers." },
          { key: "poll_pull_requests", title: settingsLabel("general-poll-pull-requests"), description: "Check linked pull requests in the background every two minutes." },
          { key: "prefer_saved_login", title: settingsLabel("general-prefer-saved-login"), description: "Ignore API keys and endpoint overrides inherited from this computer’s environment so engines use their saved sign-in." },
          ...(crewOn ? [{ key: "crew_turn_budget", title: settingsLabel("general-crew-turn-budget"), description: "Turns each crew may spend. Once spent, no new Crew task starts; running tasks finish. 0 is no budget.",
            render: (value: unknown, save: (next: unknown) => void, control: { disabled: boolean }) => <NumberWithUnit value={value} unit="turns" min={0} label={settingsLabel("general-crew-turn-budget")} save={save} disabled={control.disabled} /> }] : []),
        ] }]} />
      </AdvancedGroup>
    </>
  );
}
