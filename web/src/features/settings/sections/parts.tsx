import { ToggleSwitch } from "../../../ui/native";
import { SettingRow } from "../rows/SettingRow";

export function Toggle({ title, description, on, set }: { title: string; description?: string; on: boolean; set(on: boolean): void }) {
  return (
    <SettingRow title={title} description={description}>
      <ToggleSwitch checked={on} onChange={set} label={title} className="setting-toggle-bare" />
    </SettingRow>
  );
}
