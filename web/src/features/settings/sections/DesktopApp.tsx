import { settingsLabel } from "../settingsSearch";
import { useEffect } from "react";
import { api } from "../api";
import { onShellChange } from "../api";
import type { ShellAction } from "../../../api/types";
import { toFailure, useAsync } from "../../../lib/useAsync";
import { useUi } from "../../../product/state/ui";
import { Button } from "../../../ui/controls";
import { StatusPill } from "../../../ui/native";
import { SettingGroup, SettingRow } from "../rows/SettingRow";

const PERMISSIONS: Record<string, { title: string; missing?: string; open: ShellAction }> = {
  accessibility: {
    title: settingsLabel("general-accessibility"),
    open: "open_accessibility_settings",
  },
  screen_recording: {
    title: settingsLabel("general-screen-recording"),
    missing: "Needed to capture the screen for a thread.",
    open: "open_screen_recording_settings",
  },
};

/** What only the desktop app can do. Nothing shows on a plain server. */
export function DesktopApp({ mode = "all" }: { mode?: "all" | "cli" | "permissions" } = {}) {
  const status = useAsync("shell-status", (signal, how) => api.shell(signal, how.force), { keep: true });
  const pushToast = useUi((state) => state.pushToast);
  // A shell-changed event reads past any read in flight: that answer may hold the older facts.
  const reload = status.reloadNow;
  useEffect(() => onShellChange(reload), [reload]);
  if (!status.data?.attached) return null;
  const { cli, permissions } = status.data.facts;
  const showCli = mode !== "permissions" && Boolean(cli);
  const knownPermissions = mode === "cli" ? [] : permissions.filter((permission) => Boolean(PERMISSIONS[permission.id]));
  if (!showCli && knownPermissions.length === 0) return null;
  const act = (action: ShellAction) => {
    api.shellAction(action).catch((failure: unknown) => pushToast(toFailure(failure).message));
  };
  return (
    <SettingGroup title={mode === "cli" ? "Command line tool" : mode === "permissions" ? "Desktop permissions" : "Desktop"}>
      {showCli && cli ? (
        <SettingRow
          title={settingsLabel("general-command-line-tool")}
          description={cli.installed ? `Installed at ${cli.path}.` : `Not installed. Installs orbyn into ${cli.path}.`}
          note={
            cli.installed && cli.on_path === false && cli.folder
              ? `${cli.folder} isn't on PATH. Add it and open a new terminal.`
              : undefined
          }
        >
          <Button small onClick={() => act(cli.installed ? "remove_cli" : "install_cli")}>
            {cli.installed ? "Remove" : "Install"}
          </Button>
        </SettingRow>
      ) : null}
      {knownPermissions.map((permission) => {
        const known = PERMISSIONS[permission.id]!;
        return (
          <SettingRow key={permission.id} title={known.title} description={permission.granted ? "Granted by macOS" : known.missing}>
            {permission.granted ? (
              <StatusPill tone="done" label="Granted" />
            ) : (
              <>
                <StatusPill tone="idle" label="Not granted" />
                <Button small onClick={() => act(known.open)}>
                  Open System Settings
                </Button>
              </>
            )}
          </SettingRow>
        );
      })}
    </SettingGroup>
  );
}
