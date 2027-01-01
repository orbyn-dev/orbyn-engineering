import { useCallback, useEffect, useLayoutEffect, useRef, useState } from "react";
import { Plus, X } from "lucide-react";
import { ApiFailure } from "../../../api/client";
import {
  deleteHarnessProfile,
  getEffectiveHarnessModel,
  listHarnessProfiles,
  revokeHarnessProfile,
  setEffectiveHarnessModel,
  setHarnessProfileSecret,
  testHarnessProfile,
  upsertHarnessProfile,
  type EffectiveModelSelection,
  type HarnessSecretUpdate,
  type ManagedProviderProfile,
  type ProfileConnectionTestResult,
  type UpsertProfileSpec,
} from "../../../api/endpoints/harness";
import { ORBYN_HARNESS_ENGINE_ID } from "../../../product/engines/harnessModel";
import { refreshEngineReadiness } from "../../../product/engines/readiness";
import { useConnection } from "../../../product/state/connection";
import { useModelStore } from "../../../product/state/modelStore";
import { useWorkspace } from "../../../product/state/workspace";
import { ConfirmDialog } from "../../../ui/Dialog";
import { NativeButton } from "../../../ui/native";
import { SettingsBanner } from "../rows/SettingsBanner";
import { useSettingsScope } from "../rows/SettingsScopeContext";
import { HarnessPresetGrid } from "./HarnessPresetGrid";
import { HarnessProfileCard, type ProbeFeedback, type ProbeKind } from "./HarnessProfileCard";
import { HarnessSetupForm, type HarnessSetupDraft } from "./HarnessSetupForm";
import { HarnessStatusCard } from "./HarnessStatusCard";
import { VERIFICATION_STATUS, formatHarnessError, type HarnessPreset } from "./harnessPresets";
import "./orbynHarness.css";

const presetDraftKey = (presetId: string) => `preset:${presetId}`;
const profileDraftKey = (profileId: string) => `profile:${profileId}`;

function summarizeProbe(result: ProfileConnectionTestResult, kind: ProbeKind): ProbeFeedback {
  if (result.status === "cancelled") {
    return {
      tone: "info",
      summary: "Probe cancelled.",
    };
  }
  if (result.status === "failed" || result.status === "unsupported") {
    return {
      tone: "err",
      summary: result.status === "unsupported" ? "This model doesn’t support this test." : "Test failed. Check the selected model and destination.",
    };
  }
  const parts = [
    `Status: ${VERIFICATION_STATUS[result.verification].label}`,
    kind === "connection" ? "free reachability probe (0 tokens)" : "verification complete",
  ];
  if (result.discovered_models.length > 0) {
    const count = result.discovered_models.length;
    parts.push(`${count} ${count === 1 ? "model" : "models"} listed`);
  }
  return { tone: "ok", summary: parts.join(" · ") };
}

function resolveScopeProject(scope: ReturnType<typeof useSettingsScope>): { projectId: string | null; label: string } {
  const selection = scope?.query.selection;
  if (!selection || selection.kind === "all_projects") {
    return { projectId: null, label: "All projects" };
  }
  const groups = scope?.catalog?.groups ?? [];
  if (selection.kind === "checkout") {
    const group = groups.find((g) => g.key === selection.group_key);
    const member = group?.members.find((m) => m.project_id === selection.project_id);
    return { projectId: selection.project_id, label: member?.name ?? selection.project_id };
  }
  if (selection.kind === "project_group") {
    const group = groups.find((g) => g.key === selection.group_key);
    const projectId = group?.members[0]?.project_id ?? null;
    return { projectId, label: group?.label ?? selection.group_key };
  }
  return { projectId: null, label: "All projects" };
}

export function OrbynHarnessPage({ embedded = false }: { embedded?: boolean } = {}) {
  const scope = useSettingsScope();
  const { projectId, label: scopeLabel } = resolveScopeProject(scope);
  const offline = useConnection((state) => state.offline || state.serviceDown);

  const [localStore, setLocalStore] = useState(false);
  const [profiles, setProfiles] = useState<ManagedProviderProfile[]>([]);
  const [effective, setEffective] = useState<EffectiveModelSelection | null>(null);
  const [loading, setLoading] = useState(true);
  const [loadError, setLoadError] = useState<string | null>(null);
  const [actionError, setActionError] = useState<string | null>(null);

  const [addingOpen, setAddingOpen] = useState(false);
  const [selectedPreset, setSelectedPreset] = useState<HarnessPreset | null>(null);
  const [editingId, setEditingId] = useState<string | null>(null);
  const [drafts, setDrafts] = useState<Record<string, HarnessSetupDraft>>({});
  const [saving, setSaving] = useState(false);
  const [savingScope, setSavingScope] = useState(false);
  const [busyId, setBusyId] = useState<string | null>(null);
  const [probingId, setProbingId] = useState<string | null>(null);
  const [probeFeedback, setProbeFeedback] = useState<Record<string, ProbeFeedback & { profile: ManagedProviderProfile; model: string }>>({});
  const [pendingDelete, setPendingDelete] = useState<ManagedProviderProfile | null>(null);

  const mountedRef = useRef(true);
  const probeControllerRef = useRef<AbortController | null>(null);
  const addProviderBtnRef = useRef<HTMLButtonElement | null>(null);
  const addFormOpenerRef = useRef<HTMLButtonElement | null>(null);
  const prevSelectedPresetRef = useRef<HarnessPreset | null>(null);
  const selectedPresetIdRef = useRef<string | null>(null);
  selectedPresetIdRef.current = selectedPreset?.id ?? null;
  const pendingAddFocusReturnRef = useRef(false);

  const updateDraft = useCallback((key: string, next: HarnessSetupDraft | null) => {
    setDrafts((prev) => {
      if (next === null) {
        if (!Object.hasOwn(prev, key)) return prev;
        const copy = { ...prev };
        delete copy[key];
        return copy;
      }
      if (prev[key] === next) return prev;
      return { ...prev, [key]: next };
    });
  }, []);

  useLayoutEffect(() => {
    const wasOpen = prevSelectedPresetRef.current !== null;
    prevSelectedPresetRef.current = selectedPreset;
    if (selectedPreset !== null || editingId !== null) {
      pendingAddFocusReturnRef.current = false;
      return;
    }
    if (wasOpen) pendingAddFocusReturnRef.current = true;
    if (!pendingAddFocusReturnRef.current) return;
    const active = document.activeElement;
    const droppedToBody = !active || active === document.body || active === document.documentElement;
    if (!droppedToBody) {
      pendingAddFocusReturnRef.current = false;
      addFormOpenerRef.current = null;
      return;
    }
    const opener = addFormOpenerRef.current;
    const target =
      opener && opener.isConnected && !opener.disabled
        ? opener
        : addProviderBtnRef.current && addProviderBtnRef.current.isConnected && !addProviderBtnRef.current.disabled
          ? addProviderBtnRef.current
          : null;
    if (target) {
      pendingAddFocusReturnRef.current = false;
      addFormOpenerRef.current = null;
      target.focus();
    }
  }, [selectedPreset, editingId, offline, saving]);

  useEffect(() => {
    mountedRef.current = true;
    return () => {
      mountedRef.current = false;
      probeControllerRef.current?.abort();
    };
  }, []);

  const effectiveVersion = useRef(0);
  const loadAll = useCallback(async (signal?: AbortSignal) => {
    probeControllerRef.current?.abort();
    const version = ++effectiveVersion.current;
    setLoading(true);
    setLoadError(null);
    try {
      const [listRes, effRes] = await Promise.all([
        listHarnessProfiles(signal),
        getEffectiveHarnessModel(projectId ? { project_id: projectId } : {}, signal),
      ]);
      if (signal?.aborted || !mountedRef.current) return;
      setProfiles(listRes.profiles);
      setLocalStore(listRes.local_credential_store === true);
      if (version === effectiveVersion.current) setEffective(effRes.effective);
    } catch (failure) {
      if (signal?.aborted || !mountedRef.current) return;
      setLoadError(formatHarnessError(failure));
    } finally {
      if (!signal?.aborted && mountedRef.current) setLoading(false);
    }
  }, [projectId]);

  useEffect(() => {
    const controller = new AbortController();
    void loadAll(controller.signal);
    return () => controller.abort();
  }, [loadAll]);

  const syncHarnessStores = useCallback(() => {
    void useModelStore.getState().reload(ORBYN_HARNESS_ENGINE_ID);
    void useWorkspace.getState().refreshEngines();
    void refreshEngineReadiness(ORBYN_HARNESS_ENGINE_ID);
  }, []);

  const refreshEffective = useCallback(async () => {
    const version = ++effectiveVersion.current;
    try {
      const effRes = await getEffectiveHarnessModel(projectId ? { project_id: projectId } : {});
      if (mountedRef.current && version === effectiveVersion.current) setEffective(effRes.effective);
    } catch {
      // Keep last known effective model; profile action already succeeded.
    }
  }, [projectId]);

  const recoverPartialWrite = async (failure: unknown): Promise<never> => {
    if (failure instanceof ApiFailure && failure.code === "local_credential_cleanup") {
      syncHarnessStores();
      setActionError(formatHarnessError(failure));
      await loadAll();
    }
    throw failure;
  };

  const handleSaveNew = async (spec: UpsertProfileSpec) => {
    const submittedPresetId = selectedPreset?.id ?? null;
    setSaving(true);
    setActionError(null);
    try {
      const saved = await upsertHarnessProfile(spec).catch(recoverPartialWrite);
      syncHarnessStores();
      if (!mountedRef.current) return;
      setProfiles((prev) =>
        prev.some((p) => p.profile_id === saved.profile_id)
          ? prev.map((p) => (p.profile_id === saved.profile_id ? saved : p))
          : [...prev, saved],
      );
      if (submittedPresetId) updateDraft(presetDraftKey(submittedPresetId), null);
      if (selectedPresetIdRef.current === submittedPresetId) {
        setSelectedPreset(null);
        setAddingOpen(false);
      }
      await refreshEffective();
    } finally {
      if (mountedRef.current) setSaving(false);
    }
  };

  const handleSaveEdit = async (spec: UpsertProfileSpec) => {
    const submittedId = spec.profile_id;
    setSaving(true);
    setActionError(null);
    try {
      const saved = await upsertHarnessProfile(spec).catch(recoverPartialWrite);
      syncHarnessStores();
      if (!mountedRef.current) return;
      setProfiles((prev) => prev.map((p) => (p.profile_id === saved.profile_id ? saved : p)));
      updateDraft(profileDraftKey(submittedId), null);
      setEditingId((cur) => (cur === submittedId ? null : cur));
      await refreshEffective();
    } finally {
      if (mountedRef.current) setSaving(false);
    }
  };

  const handleReplaceSecret = async (profileId: string, apiKey: HarnessSecretUpdate) => {
    const updated = await setHarnessProfileSecret(profileId, apiKey).catch(recoverPartialWrite);
    syncHarnessStores();
    if (!mountedRef.current) return;
    setProfiles((prev) => prev.map((p) => (p.profile_id === updated.profile_id ? updated : p)));
    await refreshEffective();
  };

  const runProbe = async (profile: ManagedProviderProfile, model: string, kind: ProbeKind) => {
    if (typeof profile.probe_generation !== "string") return;
    probeControllerRef.current?.abort();
    const controller = new AbortController();
    probeControllerRef.current = controller;
    setProbingId(profile.profile_id);
    setActionError(null);
    try {
      const result = await testHarnessProfile(
        profile.profile_id,
        {
          model_id: model,
          expected: {
            revision: profile.revision,
            probe_generation: profile.probe_generation,
            capability_version: profile.capabilities.version,
          },
          allow_metered_tool_probe: kind === "tools",
          allow_metered_text_probe: kind === "text",
        },
        controller.signal,
      );
      if (!mountedRef.current || controller.signal.aborted || probeControllerRef.current !== controller) return;
      if (result.profile.profile_id !== profile.profile_id || result.model_id !== model || result.profile.revision !== profile.revision || result.profile.probe_generation !== profile.probe_generation) {
        throw new Error("The model changed. Refresh and try again.");
      }
      if (result.status !== "cancelled") syncHarnessStores();
      setProfiles((prev) => prev.map((p) => (p === profile ? result.profile : p)));
      setProbeFeedback((prev) => ({ ...prev, [profile.profile_id]: { ...summarizeProbe(result, kind), profile: result.profile, model } }));
      await refreshEffective();
    } catch (failure) {
      if (!mountedRef.current || probeControllerRef.current !== controller) return;
      const cancelled = failure instanceof DOMException && failure.name === "AbortError";
      setProbeFeedback((prev) => ({
        ...prev,
        [profile.profile_id]: {
          profile, model,
          tone: cancelled ? "info" : "err",
          summary: formatHarnessError(failure),
        },
      }));
    } finally {
      if (probeControllerRef.current === controller) {
        probeControllerRef.current = null;
        if (mountedRef.current) setProbingId(null);
      }
    }
  };

  const revokeProfileKey = async (profile: ManagedProviderProfile) => {
    setBusyId(profile.profile_id);
    setActionError(null);
    try {
      const updated = await revokeHarnessProfile(profile.profile_id, localStore ? profile.revision : undefined).catch(recoverPartialWrite);
      syncHarnessStores();
      if (!mountedRef.current) return;
      setProfiles((prev) => prev.map((p) => (p.profile_id === updated.profile_id ? updated : p)));
      await refreshEffective();
    } finally {
      if (mountedRef.current) setBusyId(null);
    }
  };

  const handleConfirmDelete = async () => {
    const target = pendingDelete;
    if (!target) return;
    setBusyId(target.profile_id);
    setActionError(null);
    try {
      await deleteHarnessProfile(target.profile_id, localStore ? target.revision : undefined).catch(recoverPartialWrite);
      syncHarnessStores();
      if (!mountedRef.current) return;
      setProfiles((prev) => prev.filter((p) => p.profile_id !== target.profile_id));
      setProbeFeedback((prev) => {
        const next = { ...prev };
        delete next[target.profile_id];
        return next;
      });
      updateDraft(profileDraftKey(target.profile_id), null);
      setEditingId((cur) => (cur === target.profile_id ? null : cur));
      await refreshEffective();
    } catch (failure) {
      const message = formatHarnessError(failure);
      throw failure instanceof ApiFailure
        ? new ApiFailure(failure.code, message, failure.status, failure.detail)
        : new ApiFailure("unexpected", message, 0);
    } finally {
      if (mountedRef.current) setBusyId(null);
    }
  };

  const handleSelectDefaultModel = async (profileId: string, modelId: string) => {
    const version = ++effectiveVersion.current;
    setSavingScope(true);
    setActionError(null);
    try {
      const response = await setEffectiveHarnessModel({
        ...(projectId ? { project_id: projectId } : {}),
        profile_id: profileId,
        model_override: modelId,
      });
      syncHarnessStores();
      if (mountedRef.current && version === effectiveVersion.current) setEffective(response.effective);
    } catch (failure) {
      if (mountedRef.current) setActionError(formatHarnessError(failure));
    } finally {
      if (mountedRef.current) setSavingScope(false);
    }
  };

  const handleResetProjectOverride = async () => {
    if (!projectId) return;
    const version = ++effectiveVersion.current;
    setSavingScope(true);
    setActionError(null);
    try {
      const response = await setEffectiveHarnessModel({
        project_id: projectId,
        profile_id: null,
        model_override: null,
      });
      syncHarnessStores();
      if (mountedRef.current && version === effectiveVersion.current) setEffective(response.effective);
    } catch (failure) {
      if (mountedRef.current) setActionError(formatHarnessError(failure));
    } finally {
      if (mountedRef.current) setSavingScope(false);
    }
  };

  const existingIds = profiles.map((p) => p.profile_id);
  const showAddDrawer = !loading && !loadError && (profiles.length === 0 || addingOpen);

  return (
    <div className="oh-page" data-harness-embedded={embedded ? "true" : undefined}>
      {!embedded ? (
        <p className="oh-lead">
          Orbyn&apos;s built-in Rust coding agent. Connect API keys or local model servers directly — no external CLI needed.
        </p>
      ) : null}

      {loadError ? (
        <SettingsBanner
          tone="err"
          actions={<NativeButton size="sm" type="button" onClick={() => void loadAll()}>Retry</NativeButton>}
        >
          {loadError}
        </SettingsBanner>
      ) : null}

      {actionError ? <p className="field-error" role="alert">{actionError}</p> : null}

      <HarnessStatusCard
        profiles={profiles}
        effective={effective}
        projectId={projectId}
        scopeLabel={scopeLabel}
        loading={loading}
        savingScope={savingScope || probingId !== null}
        offline={offline}
        hideDefaultModel={embedded}
        onSelectDefaultModel={handleSelectDefaultModel}
        onResetProjectOverride={handleResetProjectOverride}
      />

      <section id="harness-providers" tabIndex={-1} className="oh-section" aria-label="Connected API providers">
        <div className="oh-section-head">
          <div className="oh-section-copy">
            <h2 className="oh-section-title">
              {profiles.length === 0 ? "Connect an API provider" : "Connected API providers"}
            </h2>
            <p className="oh-muted">
              {profiles.length === 0
                ? "Pick a provider preset to paste an API key or connect a local Ollama server in seconds."
                : "Manage API keys, enabled models, and coding tool verification for each provider."}
            </p>
          </div>
          {profiles.length > 0 ? (
            <NativeButton
              ref={addProviderBtnRef}
              size="sm"
              variant={addingOpen ? "ghost" : "primary"}
              type="button"
              disabled={offline || saving}
              icon={addingOpen ? <X size={14} aria-hidden /> : <Plus size={14} aria-hidden />}
              onClick={() => {
                if (saving) return;
                setAddingOpen((prev) => {
                  const next = !prev;
                  if (!next) setSelectedPreset(null);
                  return next;
                });
                setEditingId(null);
              }}
            >
              {addingOpen ? "Close" : "Add API provider"}
            </NativeButton>
          ) : null}
        </div>

        {showAddDrawer ? (
          <div className={profiles.length > 0 ? "oh-add-panel" : "oh-empty-connect"}>
            <HarnessPresetGrid
              selectedId={selectedPreset?.id ?? null}
              disabled={offline || saving}
              onSelect={(preset, trigger) => {
                if (saving) return;
                addFormOpenerRef.current = trigger ?? null;
                setSelectedPreset(preset);
                setEditingId(null);
                setActionError(null);
              }}
            />
            {selectedPreset ? (
              <HarnessSetupForm
                key={selectedPreset.id}
                localStore={localStore}
                preset={selectedPreset}
                draft={drafts[presetDraftKey(selectedPreset.id)]}
                existingProfileIds={existingIds}
                saving={saving}
                offline={offline}
                onDraftChange={(next) => updateDraft(presetDraftKey(selectedPreset.id), next)}
                onSubmit={handleSaveNew}
                onCancel={() => {
                  updateDraft(presetDraftKey(selectedPreset.id), null);
                  setSelectedPreset(null);
                  if (profiles.length > 0) setAddingOpen(false);
                }}
              />
            ) : null}
          </div>
        ) : null}

        {loading ? (
          <p className="oh-muted" role="status">Loading Orbyn Harness providers…</p>
        ) : profiles.length > 0 ? (
          <div className="oh-profile-list">
            {profiles.map((profile) => {
              const key = profileDraftKey(profile.profile_id);
              const rawDraft = drafts[key];
              const draft = rawDraft && rawDraft.baseRevision === profile.revision ? rawDraft : undefined;
              return (
                <HarnessProfileCard
                  key={profile.profile_id}
                  profile={profile}
                  localStore={localStore && !loadError}
                  existingProfileIds={existingIds}
                  draft={draft}
                  isEditing={editingId === profile.profile_id}
                  isProbing={probingId === profile.profile_id}
                  anyProbing={probingId !== null}
                  isBusy={busyId === profile.profile_id || savingScope}
                  saving={saving}
                  offline={offline}
                  feedback={probeFeedback[profile.profile_id]}
                  onDraftChange={(next) => updateDraft(key, next)}
                  onStartEdit={() => {
                    if (saving) return;
                    setEditingId(profile.profile_id);
                    setAddingOpen(false);
                    setSelectedPreset(null);
                  }}
                  onCancelEdit={() => {
                    updateDraft(key, null);
                    setEditingId((cur) => (cur === profile.profile_id ? null : cur));
                  }}
                  onSaveEdit={handleSaveEdit}
                  onReplaceSecret={handleReplaceSecret}
                  onProbe={runProbe}
                  onStopProbe={() => probeControllerRef.current?.abort()}
                  onRetry={() => void loadAll()}
                  onInlineRevokeKey={revokeProfileKey}
                  onRequestDelete={(target) => setPendingDelete(target)}
                />
              );
            })}
          </div>
        ) : null}
      </section>

      {pendingDelete ? (
        <ConfirmDialog
          title={`Delete ${pendingDelete.name}?`}
          confirmLabel="Delete provider"
          tone="danger"
          cancelFocus
          onConfirm={handleConfirmDelete}
          onClose={() => setPendingDelete(null)}
        >
          <p className="oh-dialog-copy">
            Removing this provider deletes its saved API key binding and clears any default model selection that uses it.
            {pendingDelete.legacy_key_possible && " A copy may remain in Keychain."}
          </p>
          <div className="set-dlg-card">
            <div className="set-dlg-kv">
              <span>Provider</span>
              <b>{pendingDelete.name}</b>
            </div>
            <div className="set-dlg-kv">
              <span>Endpoint</span>
              <b className="mono">{pendingDelete.normalized_route}</b>
            </div>
          </div>
        </ConfirmDialog>
      ) : null}
    </div>
  );
}
