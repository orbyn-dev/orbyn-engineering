import type { EngineModels, ModelInfo } from "../../../api/types";
import { ProviderLogo } from "../../../product/ui/ProviderLogo";
import { Button } from "../../../ui/controls";
import { BotFace } from "../bot-faces";
import {
  CUSTOM_BOT_ROLE_OPTIONS,
  isCoreRoleId,
  isWriterBotRole,
  toCanonicalBotRole,
  type CustomBotRole,
} from "../home/botRole";
import { roleTypeUpdatePatch, toWireProvider } from "../home/crewProfileCodec";
import {
  DEFAULT_CREW_MODEL,
  defaultEffortForModel,
  defaultModelForProvider,
  effortOptionsForModel,
  isDefaultCrewModel,
  modelOptionsForProvider,
  type CrewEffort,
  type CrewRoleConfig,
} from "../home/crewProfileStore";

export interface CrewTemplateTableProps {
  roles: readonly CrewRoleConfig[];
  providerChoices: readonly string[];
  byEngine: Record<string, EngineModels>;
  liveModelsFor: (provider: string) => readonly ModelInfo[] | undefined;
  onUpdateRole: (id: string, patch: Partial<CrewRoleConfig>) => void;
  onRemoveRole: (id: string) => void;
}

export function CrewTemplateTable({
  roles,
  providerChoices,
  byEngine,
  liveModelsFor,
  onUpdateRole,
  onRemoveRole,
}: CrewTemplateTableProps) {
  const hasRemovableRole = roles.some((role) => !isCoreRoleId(role.id));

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

      {roles.map((roleEntry) => {
        const roleLabel = roleEntry.name || roleEntry.role;
        const isCore = isCoreRoleId(roleEntry.id);
        const canIsolate = isWriterBotRole(roleEntry.role);
        const providerOptions = providerChoices.includes(roleEntry.provider)
          ? providerChoices
          : [roleEntry.provider, ...providerChoices];
        const engineEntry = byEngine[toWireProvider(roleEntry.provider)];
        const modelOptions = modelOptionsForProvider(
          roleEntry.provider,
          roleEntry.model,
          liveModelsFor(roleEntry.provider),
        );
        const selectedModel = isDefaultCrewModel(roleEntry.model)
          ? DEFAULT_CREW_MODEL
          : roleEntry.model.trim();
        const effortOptions = effortOptionsForModel(
          roleEntry.provider,
          selectedModel,
          roleEntry.effort,
          engineEntry,
        );

        return (
          <div key={roleEntry.id} className="crew-template-row" role="row">
            <div className="crew-template-cell" role="cell" data-label="Role">
              <div className="crew-role-cell">
                <BotFace role={toCanonicalBotRole(roleEntry.role)} size={24} halo animated={false} />
                <span className="crew-role-dot" data-role={roleEntry.role} aria-hidden />
                <div className="crew-role-meta">
                  <input
                    type="text"
                    className="crew-role-name-input"
                    aria-label={`Role name for ${roleLabel}`}
                    value={roleEntry.name}
                    onChange={(event) => onUpdateRole(roleEntry.id, { name: event.target.value })}
                  />
                  {!isCore ? (
                    <select
                      className="crew-role-type-select"
                      aria-label={`Role type for ${roleLabel}`}
                      value={roleEntry.role}
                      onChange={(event) =>
                        onUpdateRole(
                          roleEntry.id,
                          roleTypeUpdatePatch(roleEntry, event.target.value as CustomBotRole),
                        )
                      }
                    >
                      {roleEntry.role === "chief" ? (
                        <option value="chief">Chief of Staff</option>
                      ) : null}
                      {CUSTOM_BOT_ROLE_OPTIONS.map((opt) => (
                        <option key={opt.value} value={opt.value}>
                          {opt.label}
                        </option>
                      ))}
                    </select>
                  ) : null}
                </div>
              </div>
            </div>

            <div className="crew-template-cell" role="cell" data-label="Model">
              <div className="crew-model-combo">
                <span className="crew-provider-picker">
                  <ProviderLogo provider={roleEntry.provider} size={14} decorative />
                  <select
                    className="crew-provider-overlay"
                    aria-label={`Provider for ${roleLabel}`}
                    title={`Provider: ${roleEntry.provider}`}
                    value={roleEntry.provider}
                    onChange={(event) => {
                      const nextProvider = event.target.value;
                      const nextModel = defaultModelForProvider(liveModelsFor(nextProvider));
                      const nextEffort = defaultEffortForModel(
                        nextProvider,
                        nextModel,
                        roleEntry.effort,
                        byEngine[toWireProvider(nextProvider)],
                      );
                      onUpdateRole(roleEntry.id, {
                        provider: nextProvider,
                        model: nextModel,
                        effort: nextEffort,
                      });
                    }}
                  >
                    {providerOptions.map((provider) => (
                      <option key={provider} value={provider}>
                        {provider}
                      </option>
                    ))}
                  </select>
                </span>
                <select
                  className="crew-model-inline-select"
                  aria-label={`Model for ${roleLabel}`}
                  value={selectedModel}
                  onChange={(event) => {
                    const nextModel = event.target.value;
                    const nextEffort = defaultEffortForModel(
                      roleEntry.provider,
                      nextModel,
                      roleEntry.effort,
                      engineEntry,
                    );
                    onUpdateRole(roleEntry.id, { model: nextModel, effort: nextEffort });
                  }}
                >
                  {modelOptions.map((opt) => (
                    <option key={opt.value} value={opt.value}>
                      {opt.label}
                    </option>
                  ))}
                </select>
              </div>
            </div>

            <div className="crew-template-cell" role="cell" data-label="Effort">
              <select
                className="crew-table-select"
                aria-label={`Effort for ${roleLabel}`}
                value={roleEntry.effort}
                title={
                  effortOptions.length === 1 && roleEntry.effort === "Default"
                    ? "Uses the model's default reasoning effort"
                    : undefined
                }
                onChange={(event) =>
                  onUpdateRole(roleEntry.id, { effort: event.target.value as CrewEffort })
                }
              >
                {effortOptions.map((opt) => (
                  <option key={opt.value} value={opt.value}>
                    {opt.label}
                  </option>
                ))}
              </select>
            </div>

            <div className="crew-template-cell" role="cell" data-align="center" data-label="Isolated worktree">
              {canIsolate ? (
                <input
                  type="checkbox"
                  role="switch"
                  aria-label={`Isolated worktree for ${roleLabel}`}
                  checked={roleEntry.isolatedWorktree}
                  onChange={(event) =>
                    onUpdateRole(roleEntry.id, { isolatedWorktree: event.target.checked })
                  }
                />
              ) : (
                <span className="crew-role-readonly">Read-only</span>
              )}
            </div>

            <div className="crew-template-cell" role="cell" data-align="end" data-label="Enabled">
              <div className="crew-role-end-controls">
                <input
                  type="checkbox"
                  role="switch"
                  aria-label={`Enable ${roleLabel}`}
                  checked={roleEntry.enabled}
                  onChange={(event) =>
                    onUpdateRole(roleEntry.id, { enabled: event.target.checked })
                  }
                />
                {!isCore ? (
                  <Button
                    small
                    tone="quiet"
                    aria-label={`Remove ${roleLabel}`}
                    onClick={() => onRemoveRole(roleEntry.id)}
                  >
                    Remove
                  </Button>
                ) : null}
              </div>
            </div>
          </div>
        );
      })}
    </div>
  );
}
