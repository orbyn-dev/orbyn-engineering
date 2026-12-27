import { useEffect, useMemo, useState } from "react";
import {
  getEffectiveHarnessModel,
  listHarnessProfiles,
  type EffectiveModelSelection,
  type ManagedProviderProfile,
  type VerificationState,
} from "../../../api/endpoints/harness";
import type { EngineStatus, Thread } from "../../../api/types";
import {
  harnessModelProof,
  isOrbynHarnessEngine,
  ORBYN_HARNESS_ENGINE_ID,
  splitHarnessModelRef,
} from "../../../product/engines/harnessModel";
import { useModelStore } from "../../../product/state/modelStore";
import { useThreadLogs } from "../../../product/state/threadLogs";
import { useWorkspace } from "../../../product/state/workspace";
import type { StatusPillTone } from "../../../ui/native";

export { isOrbynHarnessEngine, ORBYN_HARNESS_ENGINE_ID };

export const HARNESS_VERIFICATION_BADGES: Record<
  VerificationState,
  { label: string; tone: StatusPillTone }
> = {
  configured: { label: "Needs verification", tone: "waiting" },
  reachable: { label: "Needs verification", tone: "waiting" },
  text_verified: { label: "Text-only", tone: "waiting" },
  tools_verified: { label: "Verified", tone: "done" },
  restricted: { label: "Restricted", tone: "failed" },
};

export type RouteLocality = "local" | "remote" | "unknown";

export interface HarnessChatStatus {
  disabled: boolean;
  unconfigured: boolean;
  rebindNeeded: boolean;
  missingProfile: boolean;
  statusUnavailable: boolean;
  codingModeEnabled: boolean;
  profileName: string;
  modelId: string | null;
  routeLocality: RouteLocality;
  verification: VerificationState;
  toolsPermitted: boolean;
  credentialRevoked: boolean;
  badge: { label: string; tone: StatusPillTone };
  actionLabel: string;
  capabilitySummary: string;
  limitationNotice: string;
}

export function isLoopbackRoute(route: string | null | undefined): boolean {
  if (!route) return false;
  try {
    const parsed = new URL(route);
    const host = parsed.hostname.toLowerCase();
    return host === "localhost" || /^127\./.test(host) || host === "::1" || host === "[::1]";
  } catch {
    return false;
  }
}

const REBIND_ERROR_RE = /rebind(?:_required)?|binding[\s_-]?mismatch|(?:http|status)\s*409\b|endpoint changed/i;
const OLLAMA_TAG_RE = /^(?:latest|cloud|preview|fp16|fp32|bf16|q\d[\w.-]*|\d+(?:\.\d+)?[bm](?:-[\w.-]+)?)$/i;
const PROFILE_ID_PREFIX_RE = /^[a-z0-9][a-z0-9._-]*$/i;

export function isRebindError(text: string | null | undefined): boolean {
  return Boolean(text && REBIND_ERROR_RE.test(text));
}

function detectMissingPinnedProfile(
  rawModel: string | null | undefined,
  profiles: readonly ManagedProviderProfile[],
  effective: EffectiveModelSelection | null,
): { profileId: string; modelId: string } | null {
  const trimmed = rawModel?.trim() ?? "";
  const colon = trimmed.indexOf(":");
  if (colon <= 0 || colon >= trimmed.length - 1) return null;
  if (effective?.model_id?.trim() === trimmed) return null;
  if (profiles.some((p) => p.model_id.trim() === trimmed || p.allowed_models.some((m) => m.trim() === trimmed))) {
    return null;
  }
  const candidateProfileId = trimmed.slice(0, colon);
  const candidateModelId = trimmed.slice(colon + 1);
  if (!PROFILE_ID_PREFIX_RE.test(candidateProfileId)) return null;
  if (effective?.profile_id === candidateProfileId) return null;
  if (!candidateModelId.includes(":") && OLLAMA_TAG_RE.test(candidateModelId)) return null;
  return { profileId: candidateProfileId, modelId: candidateModelId };
}

function engineSupportsCodingMode(engine: EngineStatus | null): boolean {
  if (!engine) return false;
  if (engine.version === "read-only") return false;
  return engine.capabilities.managed === true && engine.capabilities.approvals === true;
}

export interface ResolveHarnessStatusInput {
  thread: Pick<Thread, "engine" | "model">;
  engine: EngineStatus | null;
  enginesLoaded: boolean;
  effective: EffectiveModelSelection | null;
  profiles: readonly ManagedProviderProfile[];
  profilesLoaded?: boolean;
  profilesFailed?: boolean;
  runError?: string | null;
}

export function resolveHarnessStatus({
  thread,
  engine,
  enginesLoaded,
  effective,
  profiles,
  profilesLoaded = true,
  profilesFailed = false,
  runError = null,
}: ResolveHarnessStatusInput): HarnessChatStatus {
  const disabled = enginesLoaded && (!engine || !engine.installed);
  const codingModeEnabled = engineSupportsCodingMode(engine);
  const threadRef = splitHarnessModelRef(thread.model, profiles.map((p) => p.profile_id));
  const missingPinnedProfile =
    profilesLoaded && !profilesFailed && !threadRef.profileId
      ? detectMissingPinnedProfile(thread.model, profiles, effective)
      : null;

  const matchedProfile = missingPinnedProfile
    ? null
    : (threadRef.profileId ? profiles.find((p) => p.profile_id === threadRef.profileId) : undefined) ??
      (effective ? profiles.find((p) => p.profile_id === effective.profile_id) : undefined) ??
      profiles.find((p) => p.profile_id === ORBYN_HARNESS_ENGINE_ID) ??
      (profiles.length === 1 ? profiles[0] : undefined) ??
      null;

  const profileName = missingPinnedProfile
    ? missingPinnedProfile.profileId
    : matchedProfile?.name ??
      effective?.profile_name ??
      "Orbyn Harness";

  const modelId = missingPinnedProfile
    ? missingPinnedProfile.modelId
    : threadRef.modelId ||
      effective?.model_id?.trim() ||
      matchedProfile?.model_id?.trim() ||
      null;

  const route = missingPinnedProfile ? null : (matchedProfile?.normalized_route ?? effective?.normalized_route ?? null);
  const routeLocality: RouteLocality =
    missingPinnedProfile
      ? "unknown"
      : matchedProfile !== null
        ? matchedProfile.is_local_loopback
          ? "local"
          : "remote"
        : route
          ? isLoopbackRoute(route)
            ? "local"
            : "remote"
          : "unknown";

  const proof = matchedProfile && modelId ? harnessModelProof(matchedProfile, modelId) : null;
  const exact = effective?.model_id === modelId && !missingPinnedProfile &&
    (!threadRef.profileId || threadRef.profileId === effective.profile_id) ? effective : null;
  const verification = proof?.verification ?? exact?.verification ?? "configured";
  const toolsPermitted = proof?.tools ?? exact?.tools_permitted ?? false;
  const credentialRevoked = matchedProfile?.credential_revoked ?? false;
  const missingBoundKey =
    matchedProfile !== null &&
    matchedProfile.auth_mode !== "none_local_trusted" &&
    matchedProfile.has_credential === false &&
    !credentialRevoked;
  const rebindNeeded = isRebindError(runError) || missingBoundKey;
  const statusUnavailable =
    !disabled &&
    profilesFailed &&
    !matchedProfile &&
    !effective;
  const unconfigured =
    !disabled &&
    !profilesFailed &&
    !missingPinnedProfile &&
    !matchedProfile &&
    !effective &&
    profiles.length === 0 &&
    (profilesLoaded || engine?.auth === "logged_out");

  const base = {
    profileName,
    modelId,
    routeLocality,
    codingModeEnabled,
    missingProfile: false,
    statusUnavailable: false,
  };

  if (disabled) {
    return {
      ...base,
      disabled: true,
      unconfigured: false,
      rebindNeeded: false,
      verification,
      toolsPermitted: false,
      credentialRevoked,
      badge: { label: "Disabled", tone: "failed" },
      actionLabel: "Settings › Providers & Models",
      capabilitySummary: "Engine disabled · history read-only",
      limitationNotice:
        "Orbyn Harness is disabled. History stays readable without converting this thread; re-enable it or switch engines to send new turns.",
    };
  }

  if (rebindNeeded) {
    return {
      ...base,
      disabled: false,
      unconfigured: false,
      rebindNeeded: true,
      verification: "restricted",
      toolsPermitted: false,
      credentialRevoked,
      badge: { label: "Rebind needed", tone: "failed" },
      actionLabel: "Rebind in Orbyn Harness",
      capabilitySummary: "Endpoint or key binding changed",
      limitationNotice:
        "This profile’s endpoint or credential binding changed (409). Re-save or verify the connection in Settings › Providers & Models before sending new turns.",
    };
  }

  if (credentialRevoked) {
    return {
      ...base,
      disabled: false,
      unconfigured: false,
      rebindNeeded: false,
      verification: "restricted",
      toolsPermitted: false,
      credentialRevoked: true,
      badge: { label: "Revoked", tone: "failed" },
      actionLabel: "Update API key",
      capabilitySummary: "Credential revoked · tools blocked",
      limitationNotice:
        "Credential revoked for this harness profile. Replace or re-verify the API key in Settings › Providers & Models to send turns.",
    };
  }

  if (missingPinnedProfile) {
    return {
      ...base,
      disabled: false,
      unconfigured: false,
      rebindNeeded: false,
      missingProfile: true,
      verification: "restricted",
      toolsPermitted: false,
      credentialRevoked: false,
      badge: { label: "Profile missing", tone: "failed" },
      actionLabel: "Open Orbyn Harness",
      capabilitySummary: "Pinned profile missing or removed",
      limitationNotice:
        `Profile “${missingPinnedProfile.profileId}” is no longer configured. Reconfigure or pick another model in Settings › Providers & Models before sending new turns.`,
    };
  }

  if (statusUnavailable) {
    return {
      ...base,
      disabled: false,
      unconfigured: false,
      rebindNeeded: false,
      statusUnavailable: true,
      verification: "configured",
      toolsPermitted: false,
      credentialRevoked: false,
      badge: { label: "Status unavailable", tone: "waiting" },
      actionLabel: "Open Orbyn Harness",
      capabilitySummary: "Could not check harness status",
      limitationNotice:
        "Couldn’t load Orbyn Harness profile status from the server. Check your connection or inspect profiles in Settings › Providers & Models.",
    };
  }

  if (unconfigured) {
    return {
      ...base,
      disabled: false,
      unconfigured: true,
      rebindNeeded: false,
      verification: "configured",
      toolsPermitted: false,
      credentialRevoked: false,
      badge: { label: "Not configured", tone: "waiting" },
      actionLabel: "Set up API key",
      capabilitySummary: "No API provider configured",
      limitationNotice:
        "Connect an API key or local model server in Settings › Providers & Models to run turns with Orbyn’s built-in coding agent.",
    };
  }

  if (verification === "restricted") {
    return {
      ...base,
      disabled: false,
      unconfigured: false,
      rebindNeeded: false,
      verification,
      toolsPermitted: false,
      credentialRevoked: false,
      badge: HARNESS_VERIFICATION_BADGES.restricted,
      actionLabel: "Verify in Orbyn Harness",
      capabilitySummary: "Restricted endpoint · tools blocked",
      limitationNotice:
        "This endpoint is restricted. File edits and tool calls are blocked until the endpoint is verified in Settings › Providers & Models.",
    };
  }

  if (verification === "tools_verified" && toolsPermitted) {
    if (codingModeEnabled) {
      return {
        ...base,
        disabled: false,
        unconfigured: false,
        rebindNeeded: false,
        verification,
        toolsPermitted: true,
        credentialRevoked: false,
        badge: { label: "Verified", tone: "done" },
        actionLabel: "Settings › Providers & Models",
        capabilitySummary: "Coding tools verified",
        limitationNotice:
          "File edits, verification checks, and tool calls are enabled for this model.",
      };
    }
    return {
      ...base,
      disabled: false,
      unconfigured: false,
      rebindNeeded: false,
      verification,
      toolsPermitted: true,
      credentialRevoked: false,
      badge: { label: "Read-only", tone: "preview" },
      actionLabel: "Settings › Providers & Models",
      capabilitySummary: "Read-only mode · scoped read tools verified",
      limitationNotice:
        "Read-only mode: file edits, patches, and shell commands are blocked. Only scoped read-only tools (such as read_file) can run.",
    };
  }

  if (verification === "text_verified") {
    return {
      ...base,
      disabled: false,
      unconfigured: false,
      rebindNeeded: false,
      verification,
      toolsPermitted: false,
      credentialRevoked: false,
      badge: { label: "Text-only", tone: "waiting" },
      actionLabel: "Verify coding tools",
      capabilitySummary: "Text-only · coding tools paused",
      limitationNotice:
        "Text-only endpoint: tool calls and file edits are paused until tool calling is verified in Settings › Providers & Models.",
    };
  }

  return {
    ...base,
    disabled: false,
    unconfigured: false,
    rebindNeeded: false,
    verification,
    toolsPermitted: false,
    credentialRevoked: false,
    badge: { label: "Needs verification", tone: "waiting" },
    actionLabel: "Verify coding tools",
    capabilitySummary: "Text-only · tools unverified",
    limitationNotice:
      "File edits and tool calls stay unavailable until this endpoint is verified in Settings › Providers & Models.",
  };
}

export interface HarnessChatStatusResult {
  status: HarnessChatStatus;
  inheritedModel: string | null;
  loading: boolean;
}

/**
 * Loads active direct harness profile and verification metadata only when the thread
 * uses `orbyn-harness`. Returns `null` for all other engines so zero extra requests run.
 */
export function useHarnessChatStatus(
  thread: Pick<Thread, "id" | "engine" | "model" | "project_id">,
  engine: EngineStatus | null,
  runError?: string | null,
): HarnessChatStatusResult | null {
  const isHarness = isOrbynHarnessEngine(thread.engine);
  const enginesLoaded = useWorkspace((state) => state.engines.data !== null);
  const logItems = useThreadLogs((state) => (isHarness ? state.logs[thread.id]?.items : undefined));
  const catalog = useModelStore((state) => isHarness ? state.byEngine[thread.engine] : undefined);
  const [resolved, setResolved] = useState<{ project: string; catalog: typeof catalog }>();
  const [effective, setEffective] = useState<EffectiveModelSelection | null>(null);
  const [profiles, setProfiles] = useState<ManagedProviderProfile[]>([]);
  const [profilesLoaded, setProfilesLoaded] = useState(false);
  const [profilesFailed, setProfilesFailed] = useState(false);
  const [loading, setLoading] = useState(false);

  useEffect(() => {
    if (!isHarness) {
      setEffective(null);
      setProfiles([]);
      setProfilesLoaded(false);
      setProfilesFailed(false);
      setLoading(false);
      return;
    }

    const controller = new AbortController();
    setLoading(true);
    setProfilesFailed(false);

    let effectiveOk = true;
    let profilesOk = true;
    const effectivePromise = getEffectiveHarnessModel(
      thread.project_id ? { project_id: thread.project_id } : {},
      controller.signal,
    ).catch(() => {
      effectiveOk = false;
      return null;
    });

    const profilesPromise = listHarnessProfiles(controller.signal).catch(() => {
      profilesOk = false;
      return null;
    });

    void Promise.all([effectivePromise, profilesPromise]).then(([effectiveRes, profilesRes]) => {
      if (controller.signal.aborted) return;
      setResolved({ project: thread.project_id, catalog });
      setEffective(effectiveRes?.effective ?? null);
      setProfiles(profilesRes?.profiles ?? []);
      setProfilesLoaded(profilesOk);
      setProfilesFailed(!profilesOk || (!effectiveOk && !profilesRes));
      setLoading(false);
    });

    return () => controller.abort();
  }, [isHarness, thread.project_id, catalog]);

  const latestLogError = useMemo(() => {
    if (!logItems || logItems.length === 0) return null;
    for (let i = logItems.length - 1; i >= 0; i -= 1) {
      const item = logItems[i];
      if (!item) continue;
      if (item.kind === "notice" && item.tone === "error") return `${item.code ?? ""} ${item.text}`;
      if (item.kind === "message" && item.role === "assistant") return null;
    }
    return null;
  }, [logItems]);

  const combinedError = runError ?? latestLogError;

  const status = useMemo(
    () =>
      isHarness
        ? resolveHarnessStatus({
            thread,
            engine,
            enginesLoaded,
            effective,
            profiles,
            profilesLoaded,
            profilesFailed,
            runError: combinedError,
          })
        : null,
    [isHarness, thread, engine, enginesLoaded, effective, profiles, profilesLoaded, profilesFailed, combinedError],
  );

  if (!isHarness || !status) return null;
  const inheritedModel = !loading && !profilesFailed && effective && resolved?.project === thread.project_id && resolved.catalog === catalog &&
    profiles.some((profile) => profile.profile_id === effective.profile_id && !profile.credential_revoked &&
      profile.revision === effective.revision && profile.normalized_route === effective.normalized_route &&
      (profile.model_id === effective.model_id || profile.allowed_models.includes(effective.model_id)))
    ? `${effective.profile_id}:${effective.model_id}` : null;
  return { status, loading, inheritedModel };
}
