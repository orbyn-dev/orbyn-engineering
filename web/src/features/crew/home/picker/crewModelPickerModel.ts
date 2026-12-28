import type { EngineModels, EngineStatus } from "../../../../api/types";
import { isOrbynHarnessEngine } from "../../../../product/engines/harnessModel";
import type { HomeBotRole } from "../botRole";
import { toWireProvider } from "../crewProfileCodec";

export const providerDisplayName = (name: string) => (name === "Claude SDK" ? "Claude Code" : name);

export function canUseReviewerOnlyProvider(roleType: HomeBotRole | undefined): boolean {
  return roleType === undefined || roleType === "review";
}

export function engineForProvider(engines: readonly EngineStatus[] | null, provider: string): EngineStatus | undefined {
  if (!engines) return undefined;
  const wire = toWireProvider(provider);
  const lower = provider.trim().toLowerCase();
  const direct =
    engines.find((entry) => !entry.instance_of && (entry.id.toLowerCase() === wire || entry.name.toLowerCase() === lower))
    ?? engines.find((entry) => entry.id.toLowerCase() === wire || entry.name.toLowerCase() === lower);
  if (!direct?.instance_of || direct.crew_role) return direct;
  const parent = engines.find((entry) => !entry.instance_of && entry.id.toLowerCase() === direct.instance_of!.toLowerCase());
  return parent?.crew_role
    ? { ...direct, crew_role: parent.crew_role, crew_role_reason: direct.crew_role_reason ?? parent.crew_role_reason }
    : direct;
}

export function reviewerOnlyNote(reason: string | null | undefined, restricted: boolean): string | null {
  if (!restricted) return null;
  const clean = reason?.trim().replace(/\.+$/, "");
  return clean
    ? `Reviewer only — ${clean}. Choose a writer-capable provider for this role.`
    : "Reviewer only — Orbyn cannot ask before it acts. Choose a writer-capable provider for this role.";
}

export function reviewerOnlyBlockedReason(
  engines: readonly EngineStatus[] | null,
  provider: string,
  roleType: HomeBotRole | undefined,
): string | null {
  if (canUseReviewerOnlyProvider(roleType)) return null;
  const status = engineForProvider(engines, provider);
  return status?.crew_role === "reviewer_only" ? reviewerOnlyNote(status.crew_role_reason, true) : null;
}

export function firstEnabledIndex(rows: readonly { disabled?: boolean }[]): number {
  return rows.findIndex((row) => !row.disabled);
}

export function nextEnabledIndex(rows: readonly { disabled?: boolean }[], current: number, step: 1 | -1): number {
  if (rows.length === 0) return -1;
  let index = current < 0 ? (step > 0 ? -1 : 0) : current;
  for (let tried = 0; tried < rows.length; tried += 1) {
    index = (index + step + rows.length) % rows.length;
    if (!rows[index]?.disabled) return index;
  }
  return -1;
}

export function fallbackNoteForProvider(
  provider: string,
  loading: boolean,
  entry: EngineModels | undefined,
  storeError: string | null | undefined,
  hasCustomModel: boolean,
): string {
  const label = providerDisplayName(provider);
  if (loading) return `Loading live models from ${label}…`;
  if (entry?.error || storeError) {
    return hasCustomModel
      ? "Live model list unavailable — keeping your selected model or provider default."
      : `Live model list unavailable — ${label} will use its default model.`;
  }
  if (entry?.source === "documented" || entry?.fallback) {
    return hasCustomModel
      ? "Live model list not reported — keeping your selected model or provider default."
      : `Live model list not reported — ${label} will use its default model.`;
  }
  if (isOrbynHarnessEngine(toWireProvider(provider))) {
    return hasCustomModel
      ? "No connected API providers reported — keeping your selected model or default."
      : "No API providers connected yet — connect one in Orbyn Harness.";
  }
  return hasCustomModel
    ? `Only your selected model and provider default are available until ${label} reports live models.`
    : `Only provider default is available until ${label} reports live models.`;
}
