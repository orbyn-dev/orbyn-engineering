import { useLayoutEffect, useRef } from "react";
import type { BotSelectionView } from "../../../generated/BotSelectionView";
import type { EngineModels, ModelInfo } from "../../../api/types";
import { useWorkspace } from "../../../product/state/workspace";
import { NativeButton, NativeSelect, ToggleSwitch } from "../../../ui/native";
import {
  BotFaceStyleButton,
  normalizeBotSilhouette,
  resolveBotColor,
} from "../bot-faces";
import {
  CUSTOM_BOT_ROLE_OPTIONS,
  isCoreRoleId,
  isWriterBotRole,
  toCanonicalBotRole,
  type CustomBotRole,
} from "../home/botRole";
import { roleTypeUpdatePatch, toWireProvider } from "../home/crewProfileCodec";
import {
  defaultEffortForModel,
  type CrewRoleConfig,
} from "../home/crewProfileStore";
import { CrewModelPicker } from "../home/picker/CrewModelPicker";
import { reviewerOnlyBlockedReason } from "../home/picker/crewModelPickerModel";
import { CrewEffortSelect } from "../home/selection/CrewEffortSelect";
import type { CrewSelectionEffortOverrides } from "../home/selection/crewSelection";

export interface CrewTemplateTableProps {
  roles: readonly CrewRoleConfig[];
  providerChoices: readonly string[];
  byEngine: Record<string, EngineModels>;
  liveModelsFor: (provider: string) => readonly ModelInfo[] | undefined;
  onUpdateRole: (id: string, patch: Partial<CrewRoleConfig>) => void;
  onRemoveRole: (id: string) => void;
  onEditRole?: (id: string) => void;
  selectionViews?: Readonly<Record<string, BotSelectionView>>;
  selectionEfforts?: CrewSelectionEffortOverrides;
  onEffortChange?: (id: string, effortId: string | null) => void;
}

export function CrewTemplateTable({
  roles,
  providerChoices,
  byEngine,
  liveModelsFor,
  onUpdateRole,
  onRemoveRole,
  onEditRole,
  selectionViews,
  selectionEfforts,
  onEffortChange,
}: CrewTemplateTableProps) {
  const engines = useWorkspace((state) => state.engines.data);
  const hasRemovableRole = roles.some((role) => !isCoreRoleId(role.id));
  const rowRefs = useRef(new Map<string, HTMLDivElement>());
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
      targetRow?.querySelector<HTMLElement>(
        'input:not(:disabled), button:not(:disabled), select:not(:disabled), [tabindex]:not([tabindex="-1"])',
      );
    target?.focus({ preventScroll: true });
  }, [roles]);

  return (
    <div
      className="crew-template-table"
      role="table"
      aria-label="Default team template"
      data-has-removable={hasRemovableRole || undefined}
    >
      <div className="crew-template-row crew-template-head" role="row">
        <span role="columnheader">Role</span>
        <span role="columnheader">Model</span>
        <span role="columnheader">Effort</span>
        <span role="columnheader" data-align="center">Isolated</span>
        <span role="columnheader" data-align="end">Enabled</span>
      </div>

      {roles.map((roleEntry, index) => {
        const roleLabel = roleEntry.name || roleEntry.role;
        const isCore = isCoreRoleId(roleEntry.id);
        const canIsolate = isWriterBotRole(roleEntry.role);
        const providerOptions = providerChoices.includes(roleEntry.provider)
          ? providerChoices
          : [roleEntry.provider, ...providerChoices];
        const canonicalRole = toCanonicalBotRole(roleEntry.role);
        const roleShape = normalizeBotSilhouette(roleEntry.savedFace?.face_shape, canonicalRole);
        const roleColor = resolveBotColor(roleEntry.savedFace?.face_color, canonicalRole);
        const providerBlocked = reviewerOnlyBlockedReason(engines, roleEntry.provider, roleEntry.role);
        return (
          <div
            key={roleEntry.id}
            ref={(node) => {
              if (node) rowRefs.current.set(roleEntry.id, node);
              else rowRefs.current.delete(roleEntry.id);
            }}
            className="crew-template-row"
            role="row"
          >
            <div className="crew-template-cell" role="cell" data-label="Role">
              <div className="crew-role-cell">
                <BotFaceStyleButton
                  role={canonicalRole}
                  value={roleEntry.faceStyle}
                  shape={roleShape}
                  color={roleColor.id ?? roleColor.bg}
                  botName={roleLabel}
                  size={24}
                  phaseSeed={roleEntry.id}
                  animated={false}
                  onChange={(faceStyle) => onUpdateRole(roleEntry.id, { faceStyle })}
                  onAvatarChange={({ face_shape, face_color, faceStyle }) =>
                    onUpdateRole(roleEntry.id, {
                      ...(faceStyle ? { faceStyle } : {}),
                      savedFace: { face_shape, face_color },
                    })
                  }
                />
                <span
                  className="crew-role-dot"
                  data-role={roleEntry.role}
                  style={{ backgroundColor: roleColor.bg }}
                  aria-hidden
                />
                <div className="crew-role-meta">
                  <input
                    type="text"
                    className="crew-role-name-input"
                    aria-label={`Role name for ${roleLabel}`}
                    value={roleEntry.name}
                    onChange={(event) => onUpdateRole(roleEntry.id, { name: event.target.value })}
                  />
                  {!isCore ? (
                    <NativeSelect
                      className="crew-role-type-select"
                      ariaLabel={`Role type for ${roleLabel}`}
                      options={
                        roleEntry.role === "chief"
                          ? [{ value: "chief", label: "Chief of Staff" }, ...CUSTOM_BOT_ROLE_OPTIONS]
                          : CUSTOM_BOT_ROLE_OPTIONS
                      }
                      value={roleEntry.role}
                      onChange={(value) =>
                        onUpdateRole(
                          roleEntry.id,
                          roleTypeUpdatePatch(roleEntry, value as CustomBotRole),
                        )
                      }
                    />
                  ) : null}
                </div>
              </div>
            </div>

            <div className="crew-template-cell" role="cell" data-label="Model">
              <CrewModelPicker
                provider={roleEntry.provider}
                model={roleEntry.model}
                providerOptions={providerOptions}
                liveModelsFor={liveModelsFor}
                ariaLabel={`Model for ${roleLabel}`}
                roleType={roleEntry.role}
                wrapperClassName="crew-model-combo"
                compact
                onSelect={(nextProvider, nextModel) => {
                  const nextEntry = byEngine[toWireProvider(nextProvider)];
                  const nextEffort = defaultEffortForModel(
                    nextProvider,
                    nextModel,
                    roleEntry.effort,
                    nextEntry,
                  );
                  onUpdateRole(roleEntry.id, {
                    provider: nextProvider,
                    model: nextModel,
                    effort: nextEffort,
                  });
                }}
              />
              {providerBlocked ? <p className="field-error" role="alert">{providerBlocked}</p> : null}
            </div>

            <div className="crew-template-cell" role="cell" data-label="Effort">
              <CrewEffortSelect
                role={roleEntry}
                view={selectionViews?.[roleEntry.id]}
                overrides={selectionEfforts}
                byEngine={byEngine}
                liveModelsFor={liveModelsFor}
                className="crew-table-select"
                ariaLabel={`Effort for ${roleLabel}`}
                onUpdateRole={onUpdateRole}
                onEffortChange={onEffortChange}
                selectionEnabled={selectionViews !== undefined}
              />
            </div>

            <div className="crew-template-cell" role="cell" data-align="center" data-label="Isolated worktree">
              {canIsolate ? (
                <ToggleSwitch
                  className="crew-table-toggle"
                  hideLabel
                  label={`Isolated worktree for ${roleLabel}`}
                  checked={roleEntry.isolatedWorktree}
                  onChange={(checked) =>
                    onUpdateRole(roleEntry.id, { isolatedWorktree: checked })
                  }
                />
              ) : (
                <span className="crew-role-readonly">Read-only</span>
              )}
            </div>

            <div className="crew-template-cell" role="cell" data-align="end" data-label="Enabled">
              <div className="crew-role-end-controls">
                {onEditRole ? (
                  <NativeButton
                    size="sm"
                    variant="ghost"
                    aria-label={`Edit ${roleLabel}`}
                    onClick={() => onEditRole(roleEntry.id)}
                  >
                    Edit
                  </NativeButton>
                ) : null}
                <ToggleSwitch
                  className="crew-table-toggle"
                  hideLabel
                  label={`Enable ${roleLabel}`}
                  checked={roleEntry.enabled}
                  onChange={(checked) =>
                    onUpdateRole(roleEntry.id, { enabled: checked })
                  }
                />
                {!isCore ? (
                  <NativeButton
                    size="sm"
                    variant="ghost"
                    aria-label={`Remove ${roleLabel}`}
                    onClick={() => {
                      const fallbackId = roles[index + 1]?.id ?? roles[index - 1]?.id ?? null;
                      pendingRemoveFocusRef.current = { removedId: roleEntry.id, fallbackId };
                      onRemoveRole(roleEntry.id);
                    }}
                  >
                    Remove
                  </NativeButton>
                ) : null}
              </div>
            </div>
          </div>
        );
      })}
    </div>
  );
}