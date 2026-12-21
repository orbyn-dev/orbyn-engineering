import { useEffect, useMemo, useRef, useState } from "react";
import {
  getEffectiveHarnessModel,
  listHarnessProfiles,
  type EffectiveModelSelection,
  type ManagedProviderProfile,
  type VerificationState,
} from "../../../api/endpoints/harness";
import type { EngineStatus, Thread } from "../../../api/types";
import { useWorkspace } from "../../../product/state/workspace";
import type { StatusPillTone } from "../../../ui/native";

export const ORBYN_HARNESS_ENGINE_ID = "orbyn-harness";

export function isOrbynHarnessEngine(engineId: string | null | undefined): boolean {
  return engineId === ORBYN_HARNESS_ENGINE_ID;
}

export const HARNESS_VERIFICATION_BADGES: Record<
  VerificationState,
  { label: string; tone: StatusPillTone }
> = {
  configured: { label: "Configured", tone: "idle" },
  reachable: { label: "Reachable", tone: "preview" },
  text_verified: { label: "Text verified", tone: "waiting" },
  tools_verified: { label: "Tools verified", tone: "done" },
  restricted: { label: "Restricted", tone: "failed" },
};

export type RouteLocality = "local" | "remote" | "unknown";

export interface HarnessChatStatus {
  disabled: boolean;
  profileName: string;
  modelId: string | null;
  routeLocality: RouteLocality;
  verification: VerificationState;
  toolsPermitted: boolean;
  credentialRevoked: boolean;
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

export interface ResolveHarnessStatusInput {
  thread: Pick<Thread, "engine" | "model">;
  engine: EngineStatus | null;
  enginesLoaded: boolean;
  effective: EffectiveModelSelection | null;
  profiles: readonly ManagedProviderProfile[];
}

export function resolveHarnessStatus({
  thread,
  engine,
  enginesLoaded,
  effective,
  profiles,
}: ResolveHarnessStatusInput): HarnessChatStatus {
  const disabled = enginesLoaded && (!engine || !engine.installed);
  const matchedProfile =
    (effective ? profiles.find((p) => p.profile_id === effective.profile_id) : undefined) ??
    profiles.find((p) => p.profile_id === ORBYN_HARNESS_ENGINE_ID) ??
    (profiles.length === 1 ? profiles[0] : undefined) ??
    null;

  const profileName =
    effective?.profile_name ??
    matchedProfile?.name ??
    engine?.name ??
    "Orbyn Harness (Read-only Beta)";

  const modelId =
    thread.model?.trim() ||
    effective?.model_id?.trim() ||
    matchedProfile?.model_id?.trim() ||
    null;

  const route = effective?.normalized_route ?? matchedProfile?.normalized_route ?? null;
  const routeLocality: RouteLocality =
    matchedProfile !== null
      ? matchedProfile.is_local_loopback
        ? "local"
        : "remote"
      : route
        ? isLoopbackRoute(route)
          ? "local"
          : "remote"
        : "unknown";

  const verification: VerificationState =
    effective?.verification ?? matchedProfile?.verification ?? "configured";
  const toolsPermitted = effective?.tools_permitted ?? matchedProfile?.tools_permitted ?? false;
  const credentialRevoked = matchedProfile?.credential_revoked ?? false;

  if (disabled) {
    return {
      disabled: true,
      profileName,
      modelId,
      routeLocality,
      verification,
      toolsPermitted: false,
      credentialRevoked,
      capabilitySummary: "Engine disabled · history read-only",
      limitationNotice:
        "Orbyn Harness is disabled. Existing conversation history remains readable without converting this thread, but new turns cannot be sent until it is re-enabled or you switch engines.",
    };
  }

  if (credentialRevoked) {
    return {
      disabled: false,
      profileName,
      modelId,
      routeLocality,
      verification: "restricted",
      toolsPermitted: false,
      credentialRevoked: true,
      capabilitySummary: "Credential revoked · tools blocked",
      limitationNotice:
        "The credential for this direct harness profile was revoked. Update or re-verify the connection in Settings → Providers before sending new turns.",
    };
  }

  if (verification === "restricted") {
    return {
      disabled: false,
      profileName,
      modelId,
      routeLocality,
      verification,
      toolsPermitted: false,
      credentialRevoked: false,
      capabilitySummary: "Restricted endpoint · tools blocked",
      limitationNotice:
        "This endpoint is restricted. File edits and tool calls are blocked until the endpoint is verified in Settings → Providers.",
    };
  }

  if (verification === "tools_verified" && toolsPermitted) {
    return {
      disabled: false,
      profileName,
      modelId,
      routeLocality,
      verification,
      toolsPermitted: true,
      credentialRevoked: false,
      capabilitySummary: "Read-only mode · scoped read tools verified",
      limitationNotice:
        "Read-only mode: file edits, patches, and shell commands are blocked. Only scoped read-only tools (such as read_file) can run.",
    };
  }

  if (verification === "text_verified") {
    return {
      disabled: false,
      profileName,
      modelId,
      routeLocality,
      verification,
      toolsPermitted: false,
      credentialRevoked: false,
      capabilitySummary: "Text-only endpoint · tools blocked",
      limitationNotice:
        "Text-only endpoint: tool calls (including read_file) and file edits are blocked because tool calling is not verified on this endpoint.",
    };
  }

  return {
    disabled: false,
    profileName,
    modelId,
    routeLocality,
    verification,
    toolsPermitted: false,
    credentialRevoked: false,
    capabilitySummary: "Read-only mode · tools unverified",
    limitationNotice:
      "Read-only mode: file edits are blocked, and tool calls stay unavailable until this endpoint is verified in Settings → Providers.",
  };
}

export interface HarnessChatStatusResult {
  status: HarnessChatStatus;
  loading: boolean;
}

/**
 * Loads active direct harness profile and verification metadata only when the thread
 * uses `orbyn-harness`. Returns `null` for all other engines so zero extra requests run.
 */
export function useHarnessChatStatus(
  thread: Pick<Thread, "engine" | "model" | "project_id">,
  engine: EngineStatus | null,
): HarnessChatStatusResult | null {
  const isHarness = isOrbynHarnessEngine(thread.engine);
  const enginesLoaded = useWorkspace((state) => state.engines.data !== null);
  const [effective, setEffective] = useState<EffectiveModelSelection | null>(null);
  const [profiles, setProfiles] = useState<ManagedProviderProfile[]>([]);
  const [loading, setLoading] = useState(false);
  const mountedRef = useRef(true);

  useEffect(() => {
    mountedRef.current = true;
    return () => {
      mountedRef.current = false;
    };
  }, []);

  useEffect(() => {
    if (!isHarness) {
      setEffective(null);
      setProfiles([]);
      setLoading(false);
      return;
    }

    const controller = new AbortController();
    setLoading(true);

    const effectivePromise = getEffectiveHarnessModel(
      thread.project_id ? { project_id: thread.project_id } : {},
      controller.signal,
    ).catch(() => null);

    const profilesPromise = listHarnessProfiles(controller.signal).catch(() => null);

    void Promise.all([effectivePromise, profilesPromise]).then(([effectiveRes, profilesRes]) => {
      if (controller.signal.aborted || !mountedRef.current) return;
      setEffective(effectiveRes?.effective ?? null);
      setProfiles(profilesRes?.profiles ?? []);
      setLoading(false);
    });

    return () => controller.abort();
  }, [isHarness, thread.project_id]);

  const status = useMemo(
    () =>
      isHarness
        ? resolveHarnessStatus({
            thread,
            engine,
            enginesLoaded,
            effective,
            profiles,
          })
        : null,
    [isHarness, thread, engine, enginesLoaded, effective, profiles],
  );

  if (!isHarness || !status) return null;
  return { status, loading };
}
