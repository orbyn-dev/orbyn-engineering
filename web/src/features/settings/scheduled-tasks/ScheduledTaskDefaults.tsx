import { PreferenceGroups } from "../rows/PreferenceRows";
import { settingsLabel } from "../settingsSearch";
import { SettingGroup, SettingRow } from "../rows/SettingRow";
import { useUi } from "../../../product/state/ui";
import { ToggleSwitch } from "../../../ui/native";

/** What every task follows: whether a run waits for room under a usage limit, and whether you hear when one ends. */
export function ScheduledTaskDefaults() {
  const notify = useUi((state) => state.taskRunNotifications);
  const setPrefs = useUi((state) => state.setPrefs);
  const title = settingsLabel("tasks-notify-runs");
  return (
    <>
      <PreferenceGroups groups={[{ title: "", rows: [{
        key: "task_skip_near_limit",
        title: settingsLabel("tasks-skip-near-limit"),
        description: "Waits when Codex’s usage window reaches 90%+. Applies to scheduled and follow-up runs.",
      }] }]} />
      <SettingGroup>
        <SettingRow title={title}>
          <ToggleSwitch
            checked={notify}
            onChange={(checked) => setPrefs({ taskRunNotifications: checked })}
            label={title}
            className="setting-toggle-bare"
          />
        </SettingRow>
      </SettingGroup>
    </>
  );
}
