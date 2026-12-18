import { useContext } from "react";
import { BrowserProfilesPanel, PluginAliasBanner } from "../../plugins";
import { SettingRowIds } from "../rows/SettingRow";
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
      <BrowserProfilesPanel headingId={searchId} />
    </>
  );
}
