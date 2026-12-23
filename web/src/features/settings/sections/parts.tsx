import { ToggleSwitch } from "../../../ui/native";
import { SettingRow } from "../rows/SettingRow";

export function Toggle({ title, description, note, on, set }: { title: string; description?: string; note?: string; on: boolean; set(on: boolean): void }) {
  return (
    <SettingRow title={title} description={description} note={note}>
      <ToggleSwitch checked={on} onChange={set} label={title} className="setting-toggle-bare" />
    </SettingRow>
  );
}
