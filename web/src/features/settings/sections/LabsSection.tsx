import { settingsLabel } from "../settingsSearch";
import { useUi } from "../../../product/state/ui";
import { PluginAliasBanner } from "../../plugins";
import { SettingGroup } from "../rows/SettingRow";
import { Toggle } from "./parts";

export function LabsSection() {
  const meter = useUi((state) => state.contextMeter);
  const setPrefs = useUi((state) => state.setPrefs);
  return (
    <>
      <PluginAliasBanner route={{ name: "plugins", plugin: "labs" }} label="Labs" />
      <SettingGroup title="Legacy">
        <Toggle
          title={settingsLabel("labs-context-window-indicator")}
          description="Shows how full the context is, as a circle in the composer."
          on={meter}
          set={(on) => setPrefs({ contextMeter: on })}
        />
      </SettingGroup>
    </>
  );
}
