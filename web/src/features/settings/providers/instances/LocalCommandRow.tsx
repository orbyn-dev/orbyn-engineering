import { useState } from "react";
import { ApiFailure } from "../../../../api/client";
import type { EngineStatus } from "../../../../api/types";
import { useUi } from "../../../../product/state/ui";
import { useWorkspace } from "../../../../product/state/workspace";
import { ConfirmDialog } from "../../../../ui/Dialog";
import { NativeButton, ToggleSwitch } from "../../../../ui/native";
import type { InstanceStore } from "../ProviderInstances";
import type { useProvidersInUse } from "../ProviderTable";
import { readInstance, type ProviderInstanceRecord } from "../providerInstanceData";
import { readinessStatus, useReadiness } from "../workspace/providerWorkspaceData";
import { Mark, TonePill } from "../workspace/providerReadinessUi";

export function LocalCommandRow({ instance, engine, offline, epoch, store, inUse, onEdit }: {
  instance: ProviderInstanceRecord;
  engine?: EngineStatus;
  offline: boolean;
  epoch: number;
  store: InstanceStore;
  inUse: ReturnType<typeof useProvidersInUse>;
  onEdit(): void;
}) {
  const [confirming, setConfirming] = useState(false);
  const name = instance.name?.trim() || instance.id;
  const { row } = inUse;
  // The aggregate list can differ for unrelated commands. Never write a replacement list across mixed scopes.
  const disabled = row?.mixed ? row.members.map(({ view }) =>
    Array.isArray(view.value) ? view.value.includes(instance.id) : null) : [inUse.off.includes(instance.id)];
  const off = disabled.every((value) => value === disabled[0]) ? disabled[0] : null;
  const running = useWorkspace((state) => Object.values(state.threads).find((thread) =>
    thread.engine === instance.id && thread.active_run !== null));
  const reason = running ? `A thread is running on ${name}: “${running.title}”. Stop it, then remove it.` : null;
  const { record, checking, error } = useReadiness(instance.enabled && engine ? engine : null, epoch);
  // A local command has limited support even when all probes pass. Keep probe failures and offline state visible.
  const status = !instance.enabled || !engine
    ? { label: instance.enabled ? "Not reported" : "Disabled", tone: "muted" as const }
    : readinessStatus(error && !offline ? null : record, {
        limited: !offline && !error, offline, loading: checking, error: !!error, engine,
      });
  return (
    <tr role="row">
      <th scope="row" role="rowheader" className="pw-row-provider">
        <span className="pw-row-static">
          <Mark engine={{ id: instance.id, name }} />
          <span className="pw-row-name"><b>{name}</b><small>via ACP</small></span>
        </span>
        <div className="pw-row-actions">
          <NativeButton size="sm" aria-label={`Edit ${name}`} disabled={store.disabled} onClick={onEdit}>Edit</NativeButton>
          <NativeButton size="sm" variant="ghost" className="set-remove" aria-label={`Remove ${name}`} disabled={store.disabled || !!running} title={reason ?? undefined} onClick={() => setConfirming(true)}>Remove…</NativeButton>
        </div>
        {reason ? <small>{reason}</small> : null}
        {confirming ? (
          <ConfirmDialog
            title={`Remove ${name}?`}
            confirmLabel="Remove"
            tone="danger"
            confirmDisabled={store.disabled || !!running}
            onClose={() => setConfirming(false)}
            onConfirm={async () => {
              const error = await store.save(store.raw.filter((value) => readInstance(value)?.id !== instance.id));
              if (error) throw new ApiFailure("save_failed", error, 0);
              useUi.getState().pushToast(`${name} removed`);
            }}
          >
            <p>It leaves Orbyn’s list. Its sign-in and sessions stay with the engine.</p>
          </ConfirmDialog>
        ) : null}
      </th>
      <td role="cell" data-label="Runtime">{engine?.version ?? "—"}</td>
      <td role="cell" data-label="Readiness"><TonePill tone={status.tone} label={status.label} /></td>
      <td role="cell" data-label="Account">—</td>
      <td role="cell" data-label="Default model">—</td>
      <td role="cell" data-label="In use">
        {!instance.enabled || !engine || !row ? "—" : off == null ? "Mixed" : (
          <ToggleSwitch
            checked={!off}
            onChange={(checked) => void inUse.set(instance.id, checked)}
            label={`Use ${name}`}
            disabled={store.disabled || inUse.blocked || inUse.row?.mixed}
            className="setting-toggle-bare"
          />
        )}
      </td>
    </tr>
  );
}
