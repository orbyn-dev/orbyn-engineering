import { useLayoutEffect, useRef, type JSX, type RefObject } from "react";
import type { BotSelectionView } from "../../../generated/BotSelectionView";
import type { EngineModels, ModelInfo } from "../../../api/types";
import { useWorkspace } from "../../../product/state/workspace";
import { NativeButton, NativeSelect, ToggleSwitch } from "../../../ui/native";
import {
  BotFaceStyleButton,
  normalizeBotSilhouette,
  resolveBotColor,
} from "../bot-faces";
import "../settings/crewSettings.css";
import {
  CUSTOM_BOT_ROLE_OPTIONS,
  isCoreRoleId,
  isWriterBotRole,
  toCanonicalBotRole,
  type CustomBotRole,
} from "./botRole";
import { roleTypeUpdatePatch, toWireProvider } from "./crewProfileCodec";
import {
  defaultEffortForModel,
  type CrewRoleConfig,
} from "./crewProfileStore";
import { CrewModelPicker } from "./picker/CrewModelPicker";
import { reviewerOnlyBlockedReason } from "./picker/crewModelPickerModel";
import { CrewEffortSelect } from "./selection/CrewEffortSelect";
import type { CrewSelectionEffortOverrides } from "./selection/crewSelection";

export interface CrewSetupRoleTableProps {
  roles: readonly CrewRoleConfig[];
  providerOptions: readonly string[];
  byEngine: Record<string, EngineModels>;
  animated: boolean;
  liveModelsFor: (provider: string) => readonly ModelInfo[] | undefined;
  onUpdateRole: (id: string, patch: Partial<CrewRoleConfig>) => void;
  onRemoveRole: (id: string) => void;
  addRoleBtnRef?: RefObject<HTMLButtonElement | null>;
  /** Saved v2 views per bot; absent keeps the legacy six-label effort select. */
  selectionViews?: Readonly<Record<string, BotSelectionView>>;
  /** Explicit live effort ids picked in this edit. */
  selectionEfforts?: CrewSelectionEffortOverrides;
  onEffortChange?: (id: string, effortId: string | null) => void;
}

export function CrewSetupRoleTable({
  roles,
  providerOptions,
  byEngine,
  animated,
  liveModelsFor,
  onUpdateRole,
  onRemoveRole,
  addRoleBtnRef,
  selectionViews,
  selectionEfforts,
  onEffortChange,
}: CrewSetupRoleTableProps): JSX.Element {
  const engines = useWorkspace((state) => state.engines.data);
  const hasRemovableRole = roles.some((role) => !isCoreRoleId(role.id));
  const rowRefs = useRef(new Map<string, HTMLTableRowElement>());
  const pendingRemoveFocusRef = useRef<{ removedId: string; fallbackId: string | null } | null>(null);

  useLayoutEffect(() => {
    const pending = pendingRemoveFocusRef.current;
    if (!pending || roles.some((role) => role.id === pending.removedId)) return;
    pendingRemoveFocusRef.current = null;
    const active = document.activeElement;
    if (active !== null && active !== document.body) return;
    const targetRow = pending.fallbackId ? rowRefs.current.get(pending.fallbackId) : undefined;
    const target =
      targetRow?.querySelector<HTMLElement>('button[aria-label^="Remove "]:not(:disabled)') ??
      targetRow?.querySelector<HTMLElement>(".ch-role-name-input:not(:disabled)") ??
      addRoleBtnRef?.current;
    target?.focus({ preventScroll: true });
  }, [roles, addRoleBtnRef]);

  return (
    <table
      className="ch-role-table"
      data-has-removable={hasRemovableRole || undefined}
    >
      <thead>
        <tr>
          <th scope="col">Role</th>
          <th scope="col">Responsibility</th>
          <th scope="col">Model</th>
          <th scope="col">Effort</th>
          <th scope="col" data-align="center">Isolated</th>
          <th scope="col" data-align="end">Enabled</th>
        </tr>
      </thead>
      <tbody>
        {roles.map((role, index) => {
          const roleLabel = role.name || role.role;
          const isCore = isCoreRoleId(role.id);
          const canIsolate = isWriterBotRole(role.role);
          const canonicalRole = toCanonicalBotRole(role.role);
          const roleShape = normalizeBotSilhouette(role.savedFace?.face_shape, canonicalRole);
          const roleColor = resolveBotColor(role.savedFace?.face_color, canonicalRole);
          const providerBlocked = reviewerOnlyBlockedReason(engines, role.provider, role.role);
          return (
            <tr
              key={role.id}
              ref={(node) => {
                if (node) rowRefs.current.set(role.id, node);
                else rowRefs.current.delete(role.id);
              }}
            >
              <td>
                <div className="ch-role-cell">
                  <BotFaceStyleButton
                    role={canonicalRole}
                    value={role.faceStyle}
                    shape={roleShape}
                    color={roleColor.id ?? roleColor.bg}
                    botName={roleLabel}
                    size={28}
                    phaseSeed={role.id}
                    animated={animated}
                    onChange={(faceStyle) => onUpdateRole(role.id, { faceStyle })}
                    onAvatarChange={({ face_shape, face_color, faceStyle }) =>
                      onUpdateRole(role.id, {
                        ...(faceStyle ? { faceStyle } : {}),
                        savedFace: { face_shape, face_color },
                      })
                    }
                  />
                  <div className="ch-role-meta">
                    <input
                      type="text"
                      className="ch-role-name-input"
                      aria-label={`Role name for ${roleLabel}`}
                      value={role.name}
                      onChange={(event) =>
                        onUpdateRole(role.id, { name: event.target.value })
                      }
                    />
                    {!isCore ? (
                      <NativeSelect
                        className="ch-role-type-select"
                        ariaLabel={`Role type for ${roleLabel}`}
                        options={
                          role.role === "chief"
                            ? [{ value: "chief", label: "Chief of Staff" }, ...CUSTOM_BOT_ROLE_OPTIONS]
                            : CUSTOM_BOT_ROLE_OPTIONS
                        }
                        value={role.role}
                        onChange={(value) =>
                          onUpdateRole(
                            role.id,
                            roleTypeUpdatePatch(role, value as CustomBotRole),
                          )
                        }
                      />
                    ) : null}
                  </div>
                </div>
              </td>
              <td>{role.responsibility}</td>
              <td data-field="Model">
                <CrewModelPicker
                  provider={role.provider}
                  model={role.model}
                  providerOptions={providerOptions}
                  liveModelsFor={liveModelsFor}
                  ariaLabel={`${roleLabel} model`}
                  roleType={role.role}
                  wrapperClassName="ch-model-combo"
                  onSelect={(nextProvider, nextModel) => {
                    const nextEntry = byEngine[toWireProvider(nextProvider)];
                    const nextEffort = defaultEffortForModel(
                      nextProvider,
                      nextModel,
                      role.effort,
                      nextEntry,
                    );
                    onUpdateRole(role.id, {
                      provider: nextProvider,
                      model: nextModel,
                      effort: nextEffort,
                    });
                  }}
                />
                {providerBlocked ? <p className="field-error" role="alert">{providerBlocked}</p> : null}
              </td>
              <td data-field="Effort">
                <CrewEffortSelect
                  role={role}
                  view={selectionViews?.[role.id]}
                  overrides={selectionEfforts}
                  byEngine={byEngine}
                  liveModelsFor={liveModelsFor}
                  className="ch-role-select"
                  ariaLabel={`${roleLabel} effort`}
                  onUpdateRole={onUpdateRole}
                  onEffortChange={onEffortChange}
                  selectionEnabled={selectionViews !== undefined}
                />
              </td>
              <td data-align="center" data-field="Isolated">
                {canIsolate ? (
                  <ToggleSwitch
                    className="crew-table-toggle"
                    hideLabel
                    label={`Isolated worktree for ${roleLabel}`}
                    checked={role.isolatedWorktree}
                    onChange={(checked) =>
                      onUpdateRole(role.id, { isolatedWorktree: checked })
                    }
                  />
                ) : (
                  <span className="ch-role-readonly">Read-only</span>
                )}
              </td>
              <td data-align="end" data-field="Enabled">
                <div className="ch-role-end-controls">
                  <ToggleSwitch
                    className="crew-table-toggle"
                    hideLabel
                    label={`Enable ${roleLabel}`}
                    checked={role.enabled}
                    onChange={(checked) =>
                      onUpdateRole(role.id, { enabled: checked })
                    }
                  />
                  {!isCore ? (
                    <NativeButton
                      size="sm"
                      variant="ghost"
                      aria-label={`Remove ${roleLabel}`}
                      onClick={() => {
                        const fallbackId = roles[index + 1]?.id ?? roles[index - 1]?.id ?? null;
                        pendingRemoveFocusRef.current = { removedId: role.id, fallbackId };
                        onRemoveRole(role.id);
                      }}
                    >
                      Remove
                    </NativeButton>
                  ) : null}
                </div>
              </td>
            </tr>
          );
        })}
      </tbody>
    </table>
  );
}