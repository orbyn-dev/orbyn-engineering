import { useId } from "react";
import { RotateCcw, Wrench, Bot } from "lucide-react";
import type { EffectiveModelSelection, ManagedProviderProfile } from "../../../api/endpoints/harness";
import { NativeButton, StatusPill, type StatusPillTone } from "../../../ui/native";
import { getProfileModels, isProfileUsable, modelProof } from "./harnessPresets";

export interface HarnessStatusCardProps {
  profiles: readonly ManagedProviderProfile[];
  effective: EffectiveModelSelection | null;
  projectId: string | null;
  scopeLabel: string;
  loading: boolean;
  savingScope: boolean;
  offline: boolean;
  /** When embedded inside Providers & Models, the canonical Default model control lives at the top of the page. */
  hideDefaultModel?: boolean;
  onSelectDefaultModel(profileId: string, modelId: string): Promise<void>;
  onResetProjectOverride(): Promise<void>;
}

interface ReadinessSummary {
  tone: StatusPillTone;
  label: string;
  detail: string;
  toolsLabel: string;
  crewLabel: string;
}

function summarizeReadiness(
  profiles: readonly ManagedProviderProfile[],
  effective: EffectiveModelSelection | null,
): ReadinessSummary {
  const usable = profiles.filter(isProfileUsable);
  if (usable.length === 0) {
    return {
      tone: "idle",
      label: "Not configured",
      detail: "Connect an API key or local model server below to start coding with Orbyn Harness.",
      toolsLabel: "Not configured",
      crewLabel: "Connect a provider to enable",
    };
  }

  const activeProfile = effective ? usable.find((p) => p.profile_id === effective.profile_id) : undefined;
  if (effective !== null && !activeProfile) {
    return {
      tone: "waiting",
      label: "Select an active default model",
      detail: "The selected default provider is unavailable or revoked. Choose an active default model below.",
      toolsLabel: "Needs active default",
      crewLabel: "Waiting for active default",
    };
  }

  const target = activeProfile ?? usable[0]!;
  const toolsReady = modelProof(target, effective?.model_id ?? target.model_id).tools && (effective?.tools_permitted ?? true);

  if (toolsReady) {
    return {
      tone: "done",
      label: "Ready · Coding tools enabled",
      detail: `${usable.length} ${usable.length === 1 ? "provider" : "providers"} connected. File edits, shell commands, and Crew workers can run directly.`,
      toolsLabel: "Verified & enabled",
      crewLabel: "Ready for built-in worker runs",
    };
  }

  return {
    tone: "waiting",
    label: "Text-only · Verify coding tools",
    detail: "A provider is connected, but coding tools stay paused until one quick tool-call verification succeeds.",
    toolsLabel: "Needs verification",
    crewLabel: "Text-only until coding tools verified",
  };
}

export function HarnessStatusCard({
  profiles,
  effective,
  projectId,
  scopeLabel,
  loading,
  savingScope,
  offline,
  hideDefaultModel = false,
  onSelectDefaultModel,
  onResetProjectOverride,
}: HarnessStatusCardProps) {
  const selectId = useId();
  const usableProfiles = profiles.filter(isProfileUsable);
  const readiness = summarizeReadiness(profiles, effective);
  const isProjectOverridden = Boolean(projectId && effective?.source_scope.kind === "project");

  const activeProfile = effective ? usableProfiles.find((p) => p.profile_id === effective.profile_id) : undefined;
  const needsRecovery = effective !== null && !activeProfile;
  const showDefaultSelector = !hideDefaultModel || needsRecovery;
  const activeModels = activeProfile ? getProfileModels(activeProfile) : [];
  const selectedValue =
    activeProfile && effective
      ? `${activeProfile.profile_id}:${activeModels.includes(effective.model_id) ? effective.model_id : activeProfile.model_id}`
      : "";

  const handleModelChange = (raw: string) => {
    if (!raw) return;
    const sep = raw.indexOf(":");
    if (sep <= 0) return;
    const profileId = raw.slice(0, sep);
    const modelId = raw.slice(sep + 1);
    if (profileId && modelId) void onSelectDefaultModel(profileId, modelId);
  };

  return (
    <section
      id="harness-default-model"
      tabIndex={-1}
      className="oh-card oh-status-card"
      aria-label="Orbyn Harness status and default model"
    >
      <div className="oh-status-head">
        <div className="oh-status-copy">
          <h2 className="oh-card-title">Harness status</h2>
          <p className="oh-muted">{readiness.detail}</p>
        </div>
        <StatusPill tone={readiness.tone} label={readiness.label} />
      </div>

      {showDefaultSelector ? (
      <div className="oh-default-row">
        <div className="oh-default-label-col">
          <label className="oh-field-label" htmlFor={selectId}>
            Default model for {projectId ? scopeLabel : "All projects"}
          </label>
          <span className="oh-field-hint">
            {projectId
              ? isProjectOverridden
                ? `Overridden for ${scopeLabel}.`
                : "Inheriting from All projects."
              : "Applies to all projects unless a project sets its own override."}
          </span>
        </div>

        <div className="oh-default-control-col">
          <select
            id={selectId}
            className="oh-select"
            aria-label="Default model for this scope"
            value={selectedValue}
            disabled={loading || savingScope || offline || usableProfiles.length === 0}
            onChange={(event) => handleModelChange(event.target.value)}
          >
            {usableProfiles.length === 0 ? (
              <option value="">No connected models yet</option>
            ) : (
              <>
                {!selectedValue ? <option value="">Select a default model…</option> : null}
                {usableProfiles.map((profile) => (
                  <optgroup key={profile.profile_id} label={profile.name}>
                    {getProfileModels(profile).map((modelId) => (
                      <option key={`${profile.profile_id}:${modelId}`} value={`${profile.profile_id}:${modelId}`}>
                        {profile.name} · {modelId}
                      </option>
                    ))}
                  </optgroup>
                ))}
              </>
            )}
          </select>

          {isProjectOverridden ? (
            <NativeButton
              size="sm"
              variant="ghost"
              type="button"
              disabled={savingScope || offline}
              icon={<RotateCcw size={13} aria-hidden />}
              onClick={() => void onResetProjectOverride()}
            >
              Reset to All projects
            </NativeButton>
          ) : null}
        </div>
      </div>
      ) : null}

      <div
        id="harness-coding-tools"
        tabIndex={-1}
        className="oh-cap-strip"
        aria-label="Coding tools and Crew worker readiness"
      >
        <div className="oh-cap-cell">
          <Wrench size={14} className="oh-cap-icon" aria-hidden />
          <span className="oh-cap-name">Coding tools</span>
          <span className="oh-cap-val">{readiness.toolsLabel}</span>
        </div>
        <div className="oh-cap-cell">
          <Bot size={14} className="oh-cap-icon" aria-hidden />
          <span className="oh-cap-name">Crew workers</span>
          <span className="oh-cap-val">{readiness.crewLabel}</span>
        </div>
      </div>
    </section>
  );
}
