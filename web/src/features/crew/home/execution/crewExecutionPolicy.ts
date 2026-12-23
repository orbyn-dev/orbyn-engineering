import type { CrewExecutionPolicy } from "../../../../generated/CrewExecutionPolicy";

export const EXECUTION_POLICY_VERSION = 1;
export const DEFAULT_CHIEF_WAKE_CEILING = 20;

export function continuousExecutionPolicy(): CrewExecutionPolicy {
  return { version: EXECUTION_POLICY_VERSION, mode: "continuous" };
}

/** Only version 1 continuous is supported on save; legacy `"finite"` upgrades to continuous. */
export function isSupportedExecutionPolicy(
  policy: CrewExecutionPolicy | null | undefined,
): policy is CrewExecutionPolicy {
  return (
    policy != null
    && policy.version === EXECUTION_POLICY_VERSION
    && (policy.mode === "continuous" || policy.mode === "finite")
  );
}

export function isUnsupportedExecutionPolicy(policy: CrewExecutionPolicy | null | undefined): boolean {
  return policy != null && !isSupportedExecutionPolicy(policy);
}

/** Execution is always continuous. */
export function effectiveExecutionMode(_policy?: CrewExecutionPolicy | null): "continuous" {
  return "continuous";
}

/** Positive saved ceiling, else the saved turn limit (or the supplied fallback), else 20. */
export function effectiveChiefWakeCeiling(
  profile: { chiefWakeCeiling?: number | null; turnLimit?: number } | null | undefined,
  fallbackTurnLimit?: number,
  fallback = DEFAULT_CHIEF_WAKE_CEILING,
): number {
  const pinned = profile?.chiefWakeCeiling;
  if (typeof pinned === "number" && Number.isFinite(pinned) && pinned >= 1) return Math.max(1, Math.round(pinned));
  const budget = profile?.turnLimit ?? fallbackTurnLimit;
  if (typeof budget === "number" && Number.isFinite(budget) && budget > 0) return Math.max(1, Math.round(budget));
  return fallback;
}

/** Keeps unknown versions/modes verbatim; upgrades legacy `"finite"` to `"continuous"`. */
export function sanitizeExecutionPolicy(raw: unknown): CrewExecutionPolicy | undefined {
  if (typeof raw === "string") {
    return raw === "continuous" || raw === "finite" ? continuousExecutionPolicy() : undefined;
  }
  if (typeof raw !== "object" || raw === null || Array.isArray(raw)) return undefined;
  const record = raw as Record<string, unknown>;
  if (
    typeof record.version !== "number"
    || !Number.isFinite(record.version)
    || !Number.isInteger(record.version)
    || typeof record.mode !== "string"
    || record.mode.length === 0
  ) {
    return undefined;
  }
  if (record.version === EXECUTION_POLICY_VERSION && record.mode === "finite") {
    return continuousExecutionPolicy();
  }
  return { version: record.version, mode: record.mode as CrewExecutionPolicy["mode"] };
}

export function sanitizeChiefWakeCeiling(raw: unknown): number | undefined {
  return typeof raw === "number" && Number.isFinite(raw) && raw >= 1 ? Math.max(1, Math.round(raw)) : undefined;
}

/** The read-only view of one project's wake ceiling state for the Settings page. */
export function projectPolicyView(
  profile: { executionPolicy?: CrewExecutionPolicy | null; chiefWakeCeiling?: number | null; turnLimit?: number } | null | undefined,
  fallbackTurnLimit?: number,
) {
  return {
    mode: "continuous" as const,
    legacyCeiling: profile?.chiefWakeCeiling == null,
    wakeCeiling: effectiveChiefWakeCeiling(profile, fallbackTurnLimit),
  };
}

// Local storage/profile reads and the wire codec share these fields' semantics.
export type { CrewExecutionPolicy };
