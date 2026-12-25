/** Mature runtime controls kept beside the readiness view: install/update, engine host, native sessions, feedback and removal. */
import { useState } from "react";
import type { EngineStatus } from "../../../../api/types";
import { useWorkspace } from "../../../../product/state/workspace";
import { ConfirmDialog } from "../../../../ui/Dialog";
import { NativeButton } from "../../../../ui/native";
import { api, ApiFailure } from "../../api";
import { EngineHostCard } from "../../engineHost/HostCard";
import { PreferenceGroups } from "../../rows/PreferenceRows";
import { SettingGroup, SettingRow } from "../../rows/SettingRow";
import { NativeSessions } from "../../maintenance/NativeSessions";
import { familyOf, isCustomAdapter } from "./providerWorkspaceData";
import { InstallBanner, InstallBody, InstallLog, useInstallView, VendorInstall } from "../InstallPanel";
import { FeedbackAction, hasFeedback } from "../ProviderParts";
import type { InstanceStore } from "../ProviderInstances";

export interface RuntimeExtrasProps {
  engine: EngineStatus;
  store: InstanceStore;
  onRecheck(): void;
  onRemoved(): void;
}

export function RuntimeExtras({ engine, store, onRecheck, onRemoved }: RuntimeExtrasProps) {
  const refreshEngines = useWorkspace((state) => state.refreshEngines);
  const install = useInstallView(engine);
  const [removing, setRemoving] = useState(false);
  const instance = store.instances.find((entry) => entry.id === engine.id);
  const family = familyOf(engine);
  const opencode = family === "opencode";
  const failed = install.shown !== null && !install.shown.ok;
  const removable = instance !== undefined || engine.tier !== "native";
  return (
    <div className="pw-extras">
      {!engine.installed ? (
        <VendorInstall engine={engine} view={install} checking={false} onCheck={onRecheck} />
      ) : null}
      <InstallBanner engine={engine} view={install} />
      {!engine.installed && failed && install.shown ? <InstallLog command={install.shown.command ?? null} lines={install.shown.output} failed /> : null}
      {engine.installed ? <InstallBody view={install} /> : null}
      {family === "claude" ? (
        <PreferenceGroups
          groups={[{
            title: "",
            rows: [{
              key: "warm_next_turn",
              title: "Warm the next turn",
              description: "Pre-start the next Claude process after a turn finishes; unused processes still run Claude’s launch hooks and MCP servers.",
            }],
          }]}
        />
      ) : null}
      {family !== "claude" ? <EngineHostCard engineId={family} /> : null}
      {engine.installed && !opencode ? <NativeSessions engine={engine} /> : null}
      {hasFeedback(engine) ? <SettingGroup><FeedbackAction engine={engine} /></SettingGroup> : null}
      {removable ? (
        <SettingGroup>
          <SettingRow
            title="Remove"
            description={instance ? "Removes this named account from Orbyn. Its sign-in and sessions stay with the provider." : "Removes this engine from Orbyn. Its sign-in and sessions stay with the engine."}
          >
            <NativeButton
              size="sm"
              variant="ghost"
              className="set-remove"
              aria-label={`Remove ${engine.name}`}
              disabled={store.disabled && instance !== undefined}
              onClick={() => setRemoving(true)}
            >
              Remove…
            </NativeButton>
          </SettingRow>
        </SettingGroup>
      ) : null}
      {removing ? (
        <ConfirmDialog
          title={`Remove ${engine.name}?`}
          confirmLabel="Remove"
          tone="danger"
          onClose={() => setRemoving(false)}
          onConfirm={async () => {
            if (instance) {
              const reason = await store.save(store.raw.filter((value) => (value as { id?: string } | null)?.id !== instance.id));
              if (reason) throw new ApiFailure("invalid_input", reason, 400);
            } else {
              await api.removeCustomEngine(engine.id);
            }
            await refreshEngines();
            onRemoved();
          }}
        >
          <p>
            It leaves Orbyn’s list. Its sign-in and sessions stay with the engine.
            {!instance && isCustomAdapter(engine) && " External installations and user data stay untouched."}
          </p>
        </ConfirmDialog>
      ) : null}
    </div>
  );
}
