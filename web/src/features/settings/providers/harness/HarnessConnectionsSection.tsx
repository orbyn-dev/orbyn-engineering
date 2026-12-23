import { useCallback, useEffect, useId, useRef, useState } from "react";
import {
  deleteHarnessProfile,
  listHarnessProfiles,
  revokeHarnessProfile,
  testHarnessProfile,
  upsertHarnessProfile,
  type ManagedProviderProfile,
  type ProfileConnectionTestResult,
  type UpsertProfileSpec,
} from "../../../../api/endpoints/harness";
import { NativeButton, StatusPill } from "../../../../ui/native";
import { SettingsBanner } from "../../rows/SettingsBanner";
import { HarnessProfileForm } from "./HarnessProfileForm";
import {
  AUTH_MODE_LABELS,
  CAPABILITY_LABELS,
  PROTOCOL_LABELS,
  VERIFICATION_BADGES,
  formatHarnessError,
  matchesHarnessProfile,
} from "./harnessPresets";
import "./harnessConnections.css";

interface ProbeFeedback {
  tone: "ok" | "err";
  summary: string;
  detail?: string;
}

export interface HarnessConnectionsSectionProps {
  offline?: boolean;
  /** Compact framing when hosted inside a disclosure or Add provider. */
  embedded?: boolean;
  /** Preloaded profiles from a parent wrapper (skips duplicate initial read). */
  initialProfiles?: ManagedProviderProfile[];
  /** Skip self-fetching while a parent is loading profiles on our behalf. */
  skipInitialLoad?: boolean;
  /** Optional search text to filter displayed profile cards. */
  filterQuery?: string;
  /** Called after commit whenever the profile list changes so parent wrappers stay in sync. */
  onProfilesChange?(profiles: ManagedProviderProfile[]): void;
}

function summarizeProbeResult(result: ProfileConnectionTestResult): ProbeFeedback {
  if (result.status === "failed" || result.status === "unsupported") {
    return {
      tone: "err",
      summary: result.error ?? `Probe finished with status "${result.status}".`,
      detail: `Checked ${result.final_request_url}`,
    };
  }
  const parts = [
    `Status: ${VERIFICATION_BADGES[result.verification].label}`,
    result.metered_tokens_sent ? "metered text probe sent" : "non-generating probe (no tokens sent)",
  ];
  if (result.discovered_models.length > 0) parts.push(`${result.discovered_models.length} model(s) discovered`);
  else if (result.manual_model_fallback) parts.push("manual model ID fallback active");
  return { tone: "ok", summary: parts.join(" · "), detail: `Route: ${result.final_request_url}` };
}

export function HarnessConnectionsSection({
  offline = false,
  embedded = false,
  initialProfiles,
  skipInitialLoad = false,
  filterQuery = "",
  onProfilesChange,
}: HarnessConnectionsSectionProps) {
  const headingId = useId();
  const [profiles, setProfiles] = useState<ManagedProviderProfile[]>(() => initialProfiles ?? []);
  const [loading, setLoading] = useState(initialProfiles === undefined && !skipInitialLoad);
  const [loadError, setLoadError] = useState<string | null>(null);
  const [actionError, setActionError] = useState<string | null>(null);
  const [formState, setFormState] = useState<
    { mode: "closed" } | { mode: "create" } | { mode: "edit"; profile: ManagedProviderProfile }
  >({ mode: "closed" });
  const [saving, setSaving] = useState(false);
  const [meteredByProfile, setMeteredByProfile] = useState<Record<string, boolean>>({});
  const [probingId, setProbingId] = useState<string | null>(null);
  const [probeFeedback, setProbeFeedback] = useState<Record<string, ProbeFeedback>>({});
  const [busyId, setBusyId] = useState<string | null>(null);

  const probeControllerRef = useRef<AbortController | null>(null);
  const triggerRef = useRef<HTMLElement | null>(null);
  const mountedRef = useRef(true);

  useEffect(() => {
    mountedRef.current = true;
    return () => {
      mountedRef.current = false;
      probeControllerRef.current?.abort();
    };
  }, []);

  // Add is disabled until the closed form has committed, including after an async save.
  useEffect(() => {
    if (formState.mode !== "closed") return;
    const trigger = triggerRef.current;
    triggerRef.current = null;
    if (trigger?.isConnected) trigger.focus();
  }, [formState.mode]);

  const openForm = (trigger: HTMLElement, next: { mode: "create" } | { mode: "edit"; profile: ManagedProviderProfile }) => {
    triggerRef.current = trigger;
    setActionError(null);
    setFormState(next);
  };

  const closeForm = () => {
    setFormState({ mode: "closed" });
  };

  const onProfilesChangeRef = useRef(onProfilesChange);
  onProfilesChangeRef.current = onProfilesChange;
  const syncedProfilesRef = useRef<ManagedProviderProfile[] | undefined>(initialProfiles ?? profiles);

  useEffect(() => {
    if (initialProfiles === undefined || initialProfiles === syncedProfilesRef.current) return;
    syncedProfilesRef.current = initialProfiles;
    setProfiles(initialProfiles);
    setLoading(false);
    setLoadError(null);
  }, [initialProfiles]);

  useEffect(() => {
    if (profiles === syncedProfilesRef.current) return;
    syncedProfilesRef.current = profiles;
    onProfilesChangeRef.current?.(profiles);
  }, [profiles]);

  const loadProfiles = useCallback(async (signal?: AbortSignal) => {
    setLoading(true);
    setLoadError(null);
    try {
      const response = await listHarnessProfiles(signal);
      if (!signal?.aborted && mountedRef.current) setProfiles(response.profiles);
    } catch (failure) {
      if (!signal?.aborted && mountedRef.current) setLoadError(formatHarnessError(failure));
    } finally {
      if (!signal?.aborted && mountedRef.current) setLoading(false);
    }
  }, []);

  useEffect(() => {
    if (initialProfiles !== undefined || skipInitialLoad) return;
    const controller = new AbortController();
    void loadProfiles(controller.signal);
    return () => controller.abort();
  }, [loadProfiles, initialProfiles, skipInitialLoad]);

  const handleSaveProfile = async (spec: UpsertProfileSpec) => {
    setSaving(true);
    setActionError(null);
    try {
      const saved = await upsertHarnessProfile(spec);
      if (!mountedRef.current) return;
      setProfiles((prev) =>
        prev.some((p) => p.profile_id === saved.profile_id)
          ? prev.map((p) => (p.profile_id === saved.profile_id ? saved : p))
          : [...prev, saved],
      );
      closeForm();
    } finally {
      if (mountedRef.current) setSaving(false);
    }
  };

  const handleDeleteProfile = async (profile: ManagedProviderProfile) => {
    setBusyId(profile.profile_id);
    setActionError(null);
    try {
      await deleteHarnessProfile(profile.profile_id);
      if (!mountedRef.current) return;
      setProfiles((prev) => prev.filter((p) => p.profile_id !== profile.profile_id));
      setProbeFeedback((prev) => {
        const next = { ...prev };
        delete next[profile.profile_id];
        return next;
      });
      if (formState.mode === "edit" && formState.profile.profile_id === profile.profile_id) {
        setFormState({ mode: "closed" });
      }
    } catch (failure) {
      if (mountedRef.current) setActionError(formatHarnessError(failure));
    } finally {
      if (mountedRef.current) setBusyId(null);
    }
  };

  const handleRevokeProfile = async (profile: ManagedProviderProfile) => {
    setBusyId(profile.profile_id);
    setActionError(null);
    try {
      const updated = await revokeHarnessProfile(profile.profile_id);
      if (!mountedRef.current) return;
      setProfiles((prev) => prev.map((p) => (p.profile_id === updated.profile_id ? updated : p)));
    } catch (failure) {
      if (mountedRef.current) setActionError(formatHarnessError(failure));
    } finally {
      if (mountedRef.current) setBusyId(null);
    }
  };

  const handleTestProfile = async (profile: ManagedProviderProfile) => {
    probeControllerRef.current?.abort();
    const controller = new AbortController();
    probeControllerRef.current = controller;
    setProbingId(profile.profile_id);
    setActionError(null);

    const allowMetered = Boolean(meteredByProfile[profile.profile_id]);
    try {
      const result = await testHarnessProfile(profile.profile_id, { allow_metered_text_probe: allowMetered }, controller.signal);
      if (!mountedRef.current) return;
      setProfiles((prev) => prev.map((p) => (p.profile_id === result.profile.profile_id ? result.profile : p)));
      setProbeFeedback((prev) => ({ ...prev, [profile.profile_id]: summarizeProbeResult(result) }));
    } catch (failure) {
      if (!mountedRef.current) return;
      setProbeFeedback((prev) => ({ ...prev, [profile.profile_id]: { tone: "err", summary: formatHarnessError(failure) } }));
    } finally {
      if (probeControllerRef.current === controller) {
        probeControllerRef.current = null;
        if (mountedRef.current) setProbingId(null);
      }
    }
  };

  const existingProfileIds = profiles.map((p) => p.profile_id);
  const filterNeedle = filterQuery.trim().toLowerCase();
  const visibleProfiles = filterNeedle ? profiles.filter((p) => matchesHarnessProfile(p, filterNeedle)) : profiles;

  return (
    <section className={embedded ? "harness-section harness-section-embedded" : "harness-section"} aria-labelledby={headingId}>
      <div className="harness-header">
        <div className="harness-header-copy">
          <h3 id={headingId} className="harness-title">Direct harness connections</h3>
          <p className="harness-subtitle">
            Named OpenAI, Anthropic, DeepSeek, local loopback, and custom endpoints with explicit verification and capability gates.
          </p>
        </div>
        <NativeButton
          size="sm"
          variant="primary"
          type="button"
          disabled={offline || formState.mode !== "closed"}
          onClick={(event) => openForm(event.currentTarget, { mode: "create" })}
        >
          Add connection
        </NativeButton>
      </div>

      {loadError ? (
        <SettingsBanner tone="err" actions={<NativeButton size="sm" type="button" onClick={() => void loadProfiles()}>Retry</NativeButton>}>
          {loadError}
        </SettingsBanner>
      ) : null}
      {actionError ? <p className="field-error" role="alert">{actionError}</p> : null}

      {formState.mode === "create" ? (
        <HarnessProfileForm
          existingProfileIds={existingProfileIds}
          saving={saving}
          offline={offline}
          onSubmit={handleSaveProfile}
          onCancel={closeForm}
        />
      ) : null}

      {formState.mode === "edit" ? (
        <HarnessProfileForm
          key={formState.profile.profile_id}
          initial={formState.profile}
          existingProfileIds={existingProfileIds}
          saving={saving}
          offline={offline}
          onSubmit={handleSaveProfile}
          onCancel={closeForm}
        />
      ) : null}

      {loading || skipInitialLoad ? (
        <p className="harness-subtitle" role="status">Loading direct harness connections…</p>
      ) : profiles.length === 0 ? (
        <p className="harness-subtitle">
          No direct harness connections yet. Add a named or custom endpoint to configure models and verify capabilities.
        </p>
      ) : visibleProfiles.length === 0 ? (
        <p className="harness-subtitle">
          No saved direct connections match “{filterQuery.trim()}”.
        </p>
      ) : (
        <div className="harness-list" role="list" aria-label="Direct harness connection profiles">
          {visibleProfiles.map((profile) => {
            const verification = VERIFICATION_BADGES[profile.verification];
            const isProbing = probingId === profile.profile_id;
            const isBusy = busyId === profile.profile_id;
            const feedback = probeFeedback[profile.profile_id];
            const contextLimit = profile.capabilities.max_context_tokens !== null
              ? `${profile.capabilities.max_context_tokens.toLocaleString()} tokens`
              : "Unknown";

            return (
              <article key={profile.profile_id} className="harness-card" role="listitem" aria-label={`Harness profile ${profile.name}`}>
                <div className="harness-card-head">
                  <div className="harness-card-identity">
                    <div className="harness-card-title-row">
                      <h4 className="harness-card-name">{profile.name}</h4>
                      <span className="harness-badge">{PROTOCOL_LABELS[profile.protocol]}</span>
                      <span className="harness-badge">{profile.is_local_loopback ? "Local loopback" : "Remote"}</span>
                      <span className="harness-badge">Rev {profile.revision}</span>
                    </div>
                    <div className="harness-route-row">
                      <span>Route:</span>
                      <code className="harness-code">{profile.normalized_route}</code>
                      <span>Model:</span>
                      <code className="harness-code">{profile.model_id}</code>
                      <span>Auth: {AUTH_MODE_LABELS[profile.auth_mode]}</span>
                      {profile.credential_ref ? (
                        <>
                          <span>Key ref:</span>
                          <code className="harness-code">{profile.credential_ref}</code>
                        </>
                      ) : null}
                    </div>
                  </div>
                  <StatusPill tone={verification.tone} label={verification.label} />
                </div>

                <div className="harness-caps-grid" aria-label={`Capabilities for ${profile.name}`}>
                  <div className="harness-cap-item">
                    <span className="harness-cap-label">Streaming</span>
                    <span className="harness-cap-value">{CAPABILITY_LABELS[profile.endpoint_capabilities.streaming]}</span>
                  </div>
                  <div className="harness-cap-item">
                    <span className="harness-cap-label">Coding tools</span>
                    <span className="harness-cap-value">
                      {profile.tools_permitted ? "Verified — coding tools permitted" : CAPABILITY_LABELS[profile.endpoint_capabilities.tools]}
                    </span>
                  </div>
                  <div className="harness-cap-item">
                    <span className="harness-cap-label">Model listing</span>
                    <span className="harness-cap-value">{CAPABILITY_LABELS[profile.endpoint_capabilities.model_listing]}</span>
                  </div>
                  <div className="harness-cap-item">
                    <span className="harness-cap-label">Context limit</span>
                    <span className="harness-cap-value">{contextLimit}</span>
                  </div>
                </div>

                {!profile.tools_permitted ? (
                  <p className="harness-tools-note" role="note">
                    {profile.credential_revoked || profile.verification === "restricted"
                      ? "Restricted: credential is revoked. Coding tools and runs are blocked until credentials are updated and re-verified."
                      : "Text-only endpoint: coding tools cannot run on this connection until tool calling is independently verified."}
                  </p>
                ) : null}

                {feedback ? (
                  <div className="harness-probe-result" data-tone={feedback.tone} role={feedback.tone === "err" ? "alert" : "status"}>
                    <span>{feedback.summary}</span>
                    {feedback.detail ? <code className="harness-code">{feedback.detail}</code> : null}
                  </div>
                ) : null}

                <div className="harness-card-actions">
                  <div className="harness-probe-controls">
                    <label className="harness-checkbox-label">
                      <input
                        type="checkbox"
                        checked={Boolean(meteredByProfile[profile.profile_id])}
                        disabled={isProbing || offline}
                        onChange={(e) => setMeteredByProfile((prev) => ({ ...prev, [profile.profile_id]: e.target.checked }))}
                      />
                      <span>Allow metered text probe</span>
                    </label>
                    {isProbing ? (
                      <NativeButton size="sm" type="button" onClick={() => probeControllerRef.current?.abort()}>Stop probe</NativeButton>
                    ) : (
                      <NativeButton size="sm" type="button" disabled={offline || isBusy || probingId !== null} onClick={() => void handleTestProfile(profile)}>
                        Test connection
                      </NativeButton>
                    )}
                  </div>

                  <div className="harness-action-group">
                    <NativeButton size="sm" type="button" disabled={offline || isBusy || isProbing} onClick={(event) => openForm(event.currentTarget, { mode: "edit", profile })}>Edit</NativeButton>
                    <NativeButton
                      size="sm"
                      type="button"
                      disabled={offline || isBusy || isProbing || profile.credential_revoked || profile.auth_mode === "none_local_trusted"}
                      onClick={() => void handleRevokeProfile(profile)}
                    >
                      Revoke credential
                    </NativeButton>
                    <NativeButton size="sm" variant="danger" type="button" disabled={offline || isBusy || isProbing} onClick={() => void handleDeleteProfile(profile)}>
                      Delete
                    </NativeButton>
                  </div>
                </div>
              </article>
            );
          })}
        </div>
      )}
    </section>
  );
}
