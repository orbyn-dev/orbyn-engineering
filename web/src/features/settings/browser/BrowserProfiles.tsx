import { useContext } from "react";
import { BrowserProfilesPanel, PluginAliasBanner } from "../../plugins";
import { SettingRowIds } from "../rows/SettingRow";
import { PreferenceGroups } from "../rows/PreferenceRows";
import { NumberWithUnit } from "../sections/GeneralSection";
import { settingsLabel } from "../settingsSearch";
import "./browserProfiles.css";

/**
 * Settings › Browser: delegates to `BrowserProfilesPanel` from Plugins while keeping the
 * Settings row anchor ID and linking to `#/plugins/browser`.
 */
export function BrowserProfilesSection() {
  const searchId = useContext(SettingRowIds)("Browser profiles");
  return (
    <>
      <PluginAliasBanner
        route={{ name: "plugins", plugin: "browser" }}
        label="Browser & Page Checks"
      />
      <PreferenceGroups groups={[{ title: "New tabs", rows: [
        { key: "preview_appearance", title: settingsLabel("browser-preview-appearance"),
          description: "Appearance of new Browser tabs.",
          segmented: true,
          options: [
            { value: "system", label: "System" },
            { value: "light", label: "Light" },
            { value: "dark", label: "Dark" },
          ] },
        { key: "preview_zoom", title: settingsLabel("browser-preview-zoom"),
          description: "Zoom for new Browser tabs, from 0.25 to 3 times.",
          render: (value, save, control) => <NumberWithUnit value={value} unit="×" label={settingsLabel("browser-preview-zoom")} save={save} disabled={control.disabled} min={0.25} max={3} decimal /> },
      ] }]} />
      <BrowserProfilesPanel headingId={searchId} />
    </>
  );
}
