import { Fragment } from "react";
import type { SettingsSection } from "../../../product/state/route";
import { groups, sectionIcons } from "./settingsGroups";

/** The calm 8-tab Settings side list: every top-level section is a single click away. */
export function SettingsPanelList({ current, labelOf, hrefOf, onOpen }: {
  current: SettingsSection;
  labelOf(section: SettingsSection): string;
  hrefOf(section: SettingsSection): string;
  onOpen(section: SettingsSection): void;
}) {
  const sections = groups.flatMap((group) => group.sections);
  return (
    <div className="settings-group-list" data-settings-tabs={sections.length}>
      {groups.map(({ label, sections: entries }) => (
        <Fragment key={label}>
          <h2 className="settings-category">{label}</h2>
          {entries.map((section) => {
            const Icon = sectionIcons[section];
            return (
              <a
                key={section}
                href={hrefOf(section)}
                data-settings-tab={section}
                onClick={() => onOpen(section)}
                aria-current={section === current ? "page" : undefined}
              >
                <Icon size={16} strokeWidth={1.5} aria-hidden />
                {labelOf(section)}
              </a>
            );
          })}
        </Fragment>
      ))}
    </div>
  );
}
