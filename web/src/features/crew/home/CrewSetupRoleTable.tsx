import type { JSX } from "react";
import type { EngineModels, ModelInfo } from "../../../api/types";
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
  type CrewEffort,
  type CrewRoleConfig,
} from "./crewProfileStore";
import { CrewModelPicker } from "./picker/CrewModelPicker";

export interface CrewSetupRoleTableProps {
  roles: readonly CrewRoleConfig[];
  providerOptions: readonly string[];
  byEngine: Record<string, EngineModels>;
  animated: boolean;
  liveModelsFor: (provider: string) => readonly ModelInfo[] | undefined;
  onUpdateRole: (id: string, patch: Partial<CrewRoleConfig>) => void;
  onRemoveRole: (id: string) => void;
}

export function CrewSetupRoleTable({
  roles,
  providerOptions,
  byEngine,
  animated,
  liveModelsFor,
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
                <CrewModelPicker
                  provider={role.provider}
                  model={role.model}
                  providerOptions={providerOptions}
                  liveModelsFor={liveModelsFor}
                  ariaLabel={`${roleLabel} model`}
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
