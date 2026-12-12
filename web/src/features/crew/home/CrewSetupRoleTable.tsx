import type { JSX } from "react";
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
} from "./botRole";
import { roleTypeUpdatePatch, toWireProvider } from "./crewProfileCodec";
import {
  DEFAULT_CREW_MODEL,
  defaultEffortForModel,
  effortOptionsForModel,
  isDefaultCrewModel,
  modelOptionsForProvider,
  type CrewEffort,
  type CrewRoleConfig,
} from "./crewProfileStore";

export interface CrewSetupRoleTableProps {
  roles: readonly CrewRoleConfig[];
  providerOptions: readonly string[];
  byEngine: Record<string, EngineModels>;
  animated: boolean;
  liveModelsFor: (provider: string) => readonly ModelInfo[] | undefined;
  onProviderChange: (role: CrewRoleConfig, provider: string) => void;
  onUpdateRole: (id: string, patch: Partial<CrewRoleConfig>) => void;
  onRemoveRole: (id: string) => void;
}

export function CrewSetupRoleTable({
  roles,
  providerOptions,
  byEngine,
  animated,
  liveModelsFor,
  onProviderChange,
  onUpdateRole,
  onRemoveRole,
}: CrewSetupRoleTableProps): JSX.Element {
  const hasRemovableRole = roles.some((role) => !isCoreRoleId(role.id));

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
        {roles.map((role) => {
          const roleLabel = role.name || role.role;
          const isCore = isCoreRoleId(role.id);
          const canIsolate = isWriterBotRole(role.role);
          const engineEntry = byEngine[toWireProvider(role.provider)];
          const modelOptions = modelOptionsForProvider(
            role.provider,
            role.model,
            liveModelsFor(role.provider),
          );
          const selectedModel = isDefaultCrewModel(role.model)
            ? DEFAULT_CREW_MODEL
            : role.model.trim();
          const effortOptions = effortOptionsForModel(
            role.provider,
            selectedModel,
            role.effort,
            engineEntry,
          );

          return (
            <tr key={role.id}>
              <td>
                <div className="ch-role-cell">
                  <BotFace
                    role={toCanonicalBotRole(role.role)}
                    state="idle"
                    size={28}
                    halo
                    animated={animated}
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
                      <select
                        className="ch-role-type-select"
                        aria-label={`Role type for ${roleLabel}`}
                        value={role.role}
                        onChange={(event) =>
                          onUpdateRole(
                            role.id,
                            roleTypeUpdatePatch(role, event.target.value as CustomBotRole),
                          )
                        }
                      >
                        {role.role === "chief" ? (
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
              </td>
              <td>{role.responsibility}</td>
              <td>
                <div className="ch-model-combo">
                  <span className="ch-provider-picker">
                    <ProviderLogo provider={role.provider} size={14} decorative />
                    <select
                      aria-label={`${roleLabel} provider`}
                      title={`Provider: ${role.provider}`}
                      className="ch-provider-overlay"
                      value={role.provider}
                      onChange={(event) => onProviderChange(role, event.target.value)}
                    >
                      {providerOptions.map((provider) => (
                        <option key={provider} value={provider}>
                          {provider}
                        </option>
                      ))}
                    </select>
                  </span>
                  <select
                    aria-label={`${roleLabel} model`}
                    className="ch-model-inline-select"
                    value={selectedModel}
                    onChange={(event) => {
                      const nextModel = event.target.value;
                      const nextEffort = defaultEffortForModel(
                        role.provider,
                        nextModel,
                        role.effort,
                        engineEntry,
                      );
                      onUpdateRole(role.id, { model: nextModel, effort: nextEffort });
                    }}
                  >
                    {modelOptions.map((opt) => (
                      <option key={opt.value} value={opt.value}>
                        {opt.label}
                      </option>
                    ))}
                  </select>
                </div>
              </td>
              <td>
                <select
                  aria-label={`${roleLabel} effort`}
                  className="ch-role-select"
                  value={role.effort}
                  title={
                    effortOptions.length === 1 && role.effort === "Default"
                      ? "Uses the model's default reasoning effort"
                      : undefined
                  }
                  onChange={(event) =>
                    onUpdateRole(role.id, {
                      effort: event.target.value as CrewEffort,
                    })
                  }
                >
                  {effortOptions.map((opt) => (
                    <option key={opt.value} value={opt.value}>
                      {opt.label}
                    </option>
                  ))}
                </select>
              </td>
              <td data-align="center">
                {canIsolate ? (
                  <input
                    type="checkbox"
                    role="switch"
                    aria-label={`Isolated worktree for ${roleLabel}`}
                    checked={role.isolatedWorktree}
                    onChange={(event) =>
                      onUpdateRole(role.id, { isolatedWorktree: event.target.checked })
                    }
                  />
                ) : (
                  <span className="ch-role-readonly">Read-only</span>
                )}
              </td>
              <td data-align="end">
                <div className="ch-role-end-controls">
                  <input
                    type="checkbox"
                    role="switch"
                    aria-label={`Enable ${roleLabel}`}
                    checked={role.enabled}
                    onChange={(event) =>
                      onUpdateRole(role.id, { enabled: event.target.checked })
                    }
                  />
                  {!isCore ? (
                    <Button
                      small
                      tone="quiet"
                      aria-label={`Remove ${roleLabel}`}
                      onClick={() => onRemoveRole(role.id)}
                    >
                      Remove
                    </Button>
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
