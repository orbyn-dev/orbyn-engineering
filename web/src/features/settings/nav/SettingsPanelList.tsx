import { useId } from "react";
import type { SettingsSection } from "../../../product/state/route";
import { groups, sectionIcons } from "./settingsGroups";

/** The wide side panel's list: every page under its group's heading, so each one is a single click away. */
export function SettingsPanelList({ current, visible, labelOf, hrefOf, onOpen }: {
  current: SettingsSection;
  visible(section: SettingsSection): boolean;
  labelOf(section: SettingsSection): string;
  hrefOf(section: SettingsSection): string;
  onOpen(): void;
}) {
  const id = useId();
  return groups.map((group, index) => {
    const pages = group.sections.filter(visible);
    if (!pages.length) return null;
    return (
      <div className="settings-group-list" role="group" aria-labelledby={`${id}-${index}`} key={group.label}>
        <p className="settings-group" id={`${id}-${index}`}>{group.label}</p>
        {pages.map((section) => {
          const Icon = sectionIcons[section];
          return (
            <a key={section} href={hrefOf(section)} onClick={onOpen} aria-current={section === current ? "page" : undefined}>
              <Icon size={16} strokeWidth={1.5} aria-hidden />{section === "general" ? "Overview" : labelOf(section)}
            </a>
          );
        })}
      </div>
    );
  });
}
