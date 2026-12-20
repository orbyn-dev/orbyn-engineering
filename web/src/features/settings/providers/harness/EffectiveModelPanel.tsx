import { useCallback, useEffect, useId, useRef, useState } from "react";
import {
  getEffectiveHarnessModel,
  setEffectiveHarnessModel,
  type EffectiveModelSelection,
  type HarnessScopeQuery,
  type ManagedProviderProfile,
} from "../../../../api/endpoints/harness";
import { NativeButton, NativeSelect, StatusPill } from "../../../../ui/native";
import { PROTOCOL_LABELS, VERIFICATION_BADGES, formatEffectiveScope, formatHarnessError } from "./harnessPresets";

type ScopeKind = "global" | "project" | "scheduled_task" | "crew_worker";

const SCOPE_OPTIONS = [
  { value: "global", label: "Global" },
  { value: "project", label: "Project" },
  { value: "scheduled_task", label: "Scheduled task" },
  { value: "crew_worker", label: "Crew worker" },
] as const;

const INHERIT_VALUE = "__inherit__";

export interface EffectiveModelPanelProps {
  profiles: readonly ManagedProviderProfile[];
  offline?: boolean;
}

export function EffectiveModelPanel({ profiles, offline = false }: EffectiveModelPanelProps) {
  const idPrefix = useId();
  const [scopeKind, setScopeKind] = useState<ScopeKind>("global");
  const [projectId, setProjectId] = useState("default-project");
  const [scheduleId, setScheduleId] = useState("nightly-check");
  const [workerPreset, setWorkerPreset] = useState("engineer");

  const [effective, setEffective] = useState<EffectiveModelSelection | null>(null);
  const [loading, setLoading] = useState(false);
  const [saving, setSaving] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [savedNotice, setSavedNotice] = useState<string | null>(null);

  const [selectedProfileId, setSelectedProfileId] = useState<string>(INHERIT_VALUE);
  const [modelOverride, setModelOverride] = useState("");
  const dirtyRef = useRef(false);

  const buildQuery = useCallback((): HarnessScopeQuery | null => {
    if (scopeKind === "global") return {};
    const pid = projectId.trim();
    if (!pid) return null;
    if (scopeKind === "project") return { project_id: pid };
    if (scopeKind === "scheduled_task") {
      const sid = scheduleId.trim();
      return sid ? { project_id: pid, schedule_id: sid } : null;
    }
    const preset = workerPreset.trim();
    return preset ? { project_id: pid, worker_preset: preset } : null;
  }, [scopeKind, projectId, scheduleId, workerPreset]);

  useEffect(() => {
    const query = buildQuery();
    dirtyRef.current = false;
    if (!query) {
      setEffective(null);
      return;
    }
    const controller = new AbortController();
    setLoading(true);
    setError(null);
    setSavedNotice(null);
    getEffectiveHarnessModel(query, controller.signal)
      .then((res) => {
        if (controller.signal.aborted) return;
        setEffective(res.effective);
        if (res.effective && res.effective.source_scope.kind === scopeKind) {
          setSelectedProfileId(res.effective.profile_id);
        } else {
          setSelectedProfileId(INHERIT_VALUE);
          setModelOverride("");
        }
      })
      .catch((failure: unknown) => {
        if (!controller.signal.aborted) setError(formatHarnessError(failure));
      })
      .finally(() => {
        if (!controller.signal.aborted) setLoading(false);
      });
    return () => controller.abort();
  }, [buildQuery, scopeKind]);

  useEffect(() => {
    if (dirtyRef.current || !effective || effective.source_scope.kind !== scopeKind) return;
    const matched = profiles.find((p) => p.profile_id === effective.profile_id);
    if (matched) {
      setModelOverride(effective.model_id !== matched.model_id ? effective.model_id : "");
    }
  }, [effective, profiles, scopeKind]);

  const profileOptions = [
    { value: INHERIT_VALUE, label: scopeKind === "global" ? "None (clear global default)" : "Inherit from parent scope" },
    ...profiles.map((p) => ({ value: p.profile_id, label: `${p.name} (${p.model_id})` })),
  ];

  const handleSave = async () => {
    const query = buildQuery();
    if (!query) return setError("Fill in the required scope identifiers before saving.");
    setSaving(true);
    setError(null);
    setSavedNotice(null);
    try {
      const profileId = selectedProfileId === INHERIT_VALUE ? null : selectedProfileId;
      const trimmedOverride = modelOverride.trim();
      const res = await setEffectiveHarnessModel({
        ...query,
        profile_id: profileId,
        model_override: profileId && trimmedOverride ? trimmedOverride : null,
      });
      setEffective(res.effective);
      dirtyRef.current = false;
      setSavedNotice("Effective model selection saved.");
    } catch (failure) {
      setError(formatHarnessError(failure));
    } finally {
      setSaving(false);
    }
  };

  return (
    <section className="harness-effective" aria-labelledby={`${idPrefix}-heading`}>
      <div className="harness-header-copy">
        <h4 id={`${idPrefix}-heading`} className="harness-title">Effective inherited model</h4>
        <p className="harness-subtitle">
          Inspect and override which direct harness profile resolves for Global, Project, Scheduled task, or Crew worker scopes.
        </p>
      </div>

      <div className="harness-form-grid">
        <div className="harness-field">
          <label className="harness-field-label" htmlFor={`${idPrefix}-scope`}>Scope</label>
          <NativeSelect
            id={`${idPrefix}-scope`}
            ariaLabel="Effective model scope"
            options={SCOPE_OPTIONS}
            value={scopeKind}
            onChange={(next) => setScopeKind(next as ScopeKind)}
          />
        </div>

        {scopeKind !== "global" ? (
          <div className="harness-field">
            <label className="harness-field-label" htmlFor={`${idPrefix}-project`}>Project ID</label>
            <input id={`${idPrefix}-project`} className="harness-input harness-input-mono" type="text" value={projectId} onChange={(e) => setProjectId(e.target.value)} />
          </div>
        ) : null}

        {scopeKind === "scheduled_task" ? (
          <div className="harness-field">
            <label className="harness-field-label" htmlFor={`${idPrefix}-schedule`}>Schedule ID</label>
            <input id={`${idPrefix}-schedule`} className="harness-input harness-input-mono" type="text" value={scheduleId} onChange={(e) => setScheduleId(e.target.value)} />
          </div>
        ) : null}

        {scopeKind === "crew_worker" ? (
          <div className="harness-field">
            <label className="harness-field-label" htmlFor={`${idPrefix}-worker`}>Worker preset</label>
            <input id={`${idPrefix}-worker`} className="harness-input harness-input-mono" type="text" value={workerPreset} onChange={(e) => setWorkerPreset(e.target.value)} />
          </div>
        ) : null}
      </div>

      {error ? <p className="field-error" role="alert">{error}</p> : null}

      {loading ? (
        <p className="harness-subtitle" role="status">Resolving effective model…</p>
      ) : effective ? (
        <div className="harness-effective-summary" aria-label="Resolved effective model">
          <div className="harness-effective-fact">
            <span className="harness-cap-label">Profile</span>
            <span className="harness-cap-value">{effective.profile_name}</span>
          </div>
          <div className="harness-effective-fact">
            <span className="harness-cap-label">Model</span>
            <code className="harness-code">{effective.model_id}</code>
          </div>
          <div className="harness-effective-fact">
            <span className="harness-cap-label">Protocol</span>
            <span className="harness-cap-value">{PROTOCOL_LABELS[effective.protocol]}</span>
          </div>
          <div className="harness-effective-fact">
            <span className="harness-cap-label">Route</span>
            <code className="harness-code">{effective.normalized_route}</code>
          </div>
          <div className="harness-effective-fact">
            <span className="harness-cap-label">Inherited from</span>
            <span className="harness-cap-value">{formatEffectiveScope(effective.source_scope)}</span>
          </div>
          <div className="harness-effective-fact">
            <span className="harness-cap-label">Coding tools</span>
            <span className="harness-cap-value">
              <StatusPill
                tone={VERIFICATION_BADGES[effective.verification].tone}
                label={effective.tools_permitted ? "Tools permitted" : "Text only (tools disabled)"}
              />
            </span>
          </div>
        </div>
      ) : (
        <p className="harness-subtitle">No direct harness model is configured for this scope.</p>
      )}

      <div className="harness-effective-controls">
        <div className="harness-field">
          <label className="harness-field-label" htmlFor={`${idPrefix}-profile-select`}>Assigned profile</label>
          <NativeSelect
            id={`${idPrefix}-profile-select`}
            ariaLabel="Assigned harness profile"
            options={profileOptions}
            value={selectedProfileId}
            onChange={(next) => {
              dirtyRef.current = true;
              setSelectedProfileId(next);
            }}
          />
        </div>
        <div className="harness-field">
          <label className="harness-field-label" htmlFor={`${idPrefix}-model-override`}>Model override (optional)</label>
          <input
            id={`${idPrefix}-model-override`}
            className="harness-input harness-input-mono"
            type="text"
            value={modelOverride}
            onChange={(event) => {
              dirtyRef.current = true;
              setModelOverride(event.target.value);
            }}
            placeholder="Use profile default model"
            disabled={selectedProfileId === INHERIT_VALUE}
          />
        </div>
      </div>

      <div className="harness-form-footer">
        {savedNotice ? <span className="harness-subtitle" role="status">{savedNotice}</span> : null}
        <NativeButton size="sm" variant="primary" type="button" busy={saving} disabled={offline} onClick={() => void handleSave()}>
          Save effective model
        </NativeButton>
      </div>
    </section>
  );
}
