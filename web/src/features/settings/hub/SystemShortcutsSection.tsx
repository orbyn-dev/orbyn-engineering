import { isMacClient } from "../../../lib/platform";
import { AccountSection, useAccountGate } from "../../account";
import { MaintenanceSection } from "../maintenance/Maintenance";
import { KeybindingsSection } from "../pages/Keybindings";
import { ProjectsSection } from "../projects/Projects";
import { AdvancedGroup } from "../rows/AdvancedGroup";
import { SettingGroup, SettingRow } from "../rows/SettingRow";
import { SettingsScopeProvider } from "../rows/SettingsScopeContext";
import { DesktopApp } from "../sections/DesktopApp";

const CORE_SHORTCUTS = [
  ["dictate", "Dictate", "Push-to-talk or toggle voice dictation", "⌘D", "Ctrl+D"],
  ["point-and-chat", "Point & Chat", "Screen overlay and quick launcher", "⌥ Space", "Alt+Space"],
  ["sidebar", "Toggle Sidebar", "Show or collapse the workspace rail", "⌘B", "Ctrl+B"],
  ["diff", "Toggle Diff", "Open or hide the Changes panel", "⌘⇧D", "Ctrl+Shift+D"],
  ["terminal", "Toggle Terminal", "Open or hide the integrated terminal", "⌃`", "Ctrl+`"],
] as const;

/** Consolidated System & Shortcuts tab: unified shortcuts, CLI, Projects & Workspaces, Account & Sync, and Updates & About. */
export function SystemShortcutsSection() {
  const mac = isMacClient();
  const account = useAccountGate();
  return (
    <>
      <SettingGroup title="Keyboard shortcuts">
        <div id="maintenance-shortcuts" tabIndex={-1} className="settings-shortcuts-summary" data-system-shortcuts="true">
          {CORE_SHORTCUTS.map(([id, label, detail, m, o]) => <SettingRow key={id} title={label} description={detail}><kbd className="settings-shortcut-cap">{mac ? m : o}</kbd></SettingRow>)}
        </div>
      </SettingGroup>
      <AdvancedGroup id="system-all-keybindings" label="Customize all keybindings" summary="Quick launcher hotkey, custom chords, and keybindings.json"><KeybindingsSection /></AdvancedGroup>
      <DesktopApp mode="cli" />
      <SettingGroup title="Projects & workspaces"><SettingsScopeProvider section="maintenance" forceActive><ProjectsSection hideModelDefaults /></SettingsScopeProvider></SettingGroup>
      {account.on ? <SettingGroup title="Account & sync"><AccountSection /></SettingGroup> : null}
      <MaintenanceSection />
    </>
  );
}
