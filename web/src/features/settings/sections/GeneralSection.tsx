import { SettingsJumps } from "../nav/SettingsJumps";
import { settingsLabel } from "../settingsSearch";
import { api } from "../api";
import { useAsync } from "../../../lib/useAsync";
import { useRoute } from "../../../product/state/route";
import { SettingsScopeProvider } from "../rows/SettingsScopeContext";
import { useUi } from "../../../product/state/ui";
import { Segmented } from "../../../ui/Segmented";
import { AppearanceSection } from "../pages/Appearance";
import { SettingGroup, SettingRow } from "../rows/SettingRow";
import { PreferenceGroups } from "../rows/PreferenceRows";
import { ChatSection } from "./ChatSection";
import { Toggle } from "./parts";
import { WelcomeStepsRows } from "./WelcomeStepsRows";
import { PlannerConnection, usePlannerAccess } from "./connected-apps/PlannerConnection";
import { ACTIVITY_PROFILE_DESCRIPTION, BackgroundPauseStatus, useBackgroundPause } from "./BackgroundPauseBlock";

export function GeneralSection() {
  const route = useRoute();
  const scoped = route.name === "settings" && (route.selection !== undefined || route.machine !== undefined);
  const notifications = useUi((state) => state.threadNotifications);
  const inApp = useUi((state) => state.inAppNotifications);
  const taskRunNotifications = useUi((state) => state.taskRunNotifications);
  const setPrefs = useUi((state) => state.setPrefs);
  const sound = useUi((state) => state.threadSound);
  // ⌘Q is the macOS desktop app's key, so its confirmation is the only row drawn there.
  const info = useAsync("environment-identity", (signal) => api.info(signal), { keep: true });
  const macos = info.data?.platform === "macos";
  const background = useBackgroundPause();
  const plannerAccess = usePlannerAccess();

  return (
    <>
      <SettingsJumps section="general" />
      <WelcomeStepsRows />
      <AppearanceSection />
      <SettingGroup title="Notifications">
        <SettingRow title={settingsLabel("general-thread-notifications")} description="Desktop alerts appear when Orbyn is in the background. Sound can play while you work.">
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
          description="Show a banner in Orbyn when another thread finishes, fails or needs input."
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
      {plannerAccess && <PlannerConnection />}
      {/* General stays device-only. A saved project link still scopes its thread preferences. */}
      <SettingsScopeProvider section="general" forceActive={scoped}>
        <ChatSection hideAccessControls />
      </SettingsScopeProvider>
    </>
  );
}
