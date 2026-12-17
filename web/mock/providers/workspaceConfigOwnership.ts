/** Round-22 B2 Codex config-ownership fixtures and lock refusal, split out to keep workspaceConfig.ts under the cap. */
import type { ProviderConfigView } from "../../src/generated/ProviderConfigView.ts";
import { err, type MockResponse } from "../api/types.ts";

export type OwnershipConfigView = ProviderConfigView & {
  shared?: boolean;
  shared_warning?: string | null;
  read_only?: boolean;
  read_only_reason?: string | null;
  locks_unknown?: boolean;
};
export type Wanted = { key: string; value: string | null }[];

export const OWNERSHIP_SHARED = "This is the shared Codex config used by Codex connections without their own isolated home. Edits here can change those other connections.";
export const OWNERSHIP_FALLBACK = "This connection's own Codex home could not be isolated; this is the shared Codex config, so Orbyn will not edit it here to avoid changing other Codex connections.";
const OWNERSHIP_ISOLATED = "This connection has its own isolated Codex home; edits here do not change the shared Codex config or other Codex connections.";
const OWNERSHIP_UNREADABLE = "Codex admin requirements exist but could not be read, so Orbyn cannot tell whether they lock these values. Edits are refused until they can be read.";
export const OWNERSHIP_NO_LOCAL = "No local Codex admin requirements lock these values. Cloud-managed or macOS MDM requirements are not read by this service.";
export const OWNERSHIP_CLOUD = "Cloud-managed or macOS MDM requirements are not read by this service.";
const OWNERSHIP_MANAGED = "Codex admin requirements set new-thread defaults: model `gpt-6-astra`, reasoning effort `high`; explicit profile values override them, so these keys stay editable.";
const OWNERSHIP_LOCK = "Codex admin requirements";
const BASE_NOTES = [
  "The active profile `work` overrides base values; an edit goes to whichever sets the key.",
  "Comments and unknown fields are preserved. Other Codex configuration, including environment variables, is not shown.",
];

function baseCodex(id = "codex"): ProviderConfigView {
  return {
    engine: id, supported: true, shared: false, read_only: false, format: "toml", path: "~/.codex/config.toml",
    exists: true, generation: "sha256:codex-7f3a", active_profile: "work",
    managed_keys: [
      { key: "model", label: "Model", allowed: [], editable: true },
      { key: "model_reasoning_effort", label: "Reasoning effort", allowed: [], editable: true },
    ],
    values: [
      { key: "model", effective: "gpt-6-mini", effective_source: "harness_profile_named", orbyn_default: "gpt-6-astra", profile: "gpt-6-mini", profile_base: "gpt-6-astra", overridden: [{ value: "gpt-6-astra", source: "harness_profile" }] },
      { key: "model_reasoning_effort", effective: "medium", effective_source: "harness_profile", orbyn_default: "medium", profile: "medium", profile_base: "medium" },
    ],
    preserved_fields: 2, applies: "restart",
  } as ProviderConfigView;
}

export function lockedCodexConfig(): OwnershipConfigView {
  const base = baseCodex();
  return {
    ...base,
    shared: true, shared_warning: OWNERSHIP_SHARED, read_only: false, locks_unknown: false,
    managed_keys: base.managed_keys.map((entry) => ({ ...entry, editable: entry.key !== "model" })),
    values: base.values.map((value) => value.key === "model" ? { ...value, locked_value: "gpt-6-mini", locked_by: OWNERSHIP_LOCK } : value),
    notes: [...BASE_NOTES, OWNERSHIP_MANAGED, OWNERSHIP_CLOUD],
  };
}

export function ownershipReadonlyConfig(): OwnershipConfigView {
  const base = baseCodex();
  return {
    ...base,
    shared: true, shared_warning: OWNERSHIP_SHARED, read_only: true, locks_unknown: true, read_only_reason: OWNERSHIP_UNREADABLE,
    managed_keys: base.managed_keys.map((entry) => ({ ...entry, editable: false })),
    notes: [...BASE_NOTES, OWNERSHIP_UNREADABLE, OWNERSHIP_CLOUD],
  };
}

export function ownershipFallbackConfig(): OwnershipConfigView {
  const base = baseCodex();
  return {
    ...base,
    shared: true, shared_warning: OWNERSHIP_FALLBACK, read_only: true, locks_unknown: false, read_only_reason: OWNERSHIP_FALLBACK,
    managed_keys: base.managed_keys.map((entry) => ({ ...entry, editable: false })),
    notes: [...BASE_NOTES],
  };
}

export function ownershipIsolatedConfig(): OwnershipConfigView {
  const base = baseCodex();
  return {
    ...base,
    connection: "codex-work", path: "~/.codex-work/config.toml", generation: "sha256:codex-work-7f3a",
    shared: false, shared_warning: null, read_only: false, locks_unknown: false, read_only_reason: null,
    notes: [...BASE_NOTES, OWNERSHIP_NO_LOCAL, OWNERSHIP_ISOLATED],
  };
}

/** Refuses edits a lock, unknown locks, a read-only view or shared fallback forbids; old Claude messages stay for old views. */
export function lockedEdit(view: ProviderConfigView, wanted: Wanted): MockResponse | null {
  const own = view as OwnershipConfigView;
  if (own.read_only === true) {
    return err(409, own.locks_unknown ? "config_locks_unknown" : "config_read_only", own.read_only_reason ?? "This profile is read-only; nothing was written.");
  }
  if (view.locks_unknown && wanted.length > 0) {
    return err(409, "config_locks_unknown", "Claude managed policy settings exist but could not be read, so Orbyn cannot tell whether they lock these values. Nothing was changed.");
  }
  for (const edit of wanted) {
    const lockedValue = own.read_only === undefined ? undefined : view.values.find((value) => value.key === edit.key && value.locked_by !== undefined);
    if (lockedValue?.locked_by) {
      return err(409, "config_locked", `${lockedValue.locked_by} lock ${edit.key}. Orbyn cannot change it here.`, { key: edit.key, locked_by: lockedValue.locked_by });
    }
    const managed = view.managed_keys.find((entry) => entry.key === edit.key && !entry.editable);
    const locked = view.values.find((value) => value.key === edit.key && value.locked_value !== undefined);
    if (managed || locked) {
      return err(409, "config_locked", `Claude managed policy settings lock ${edit.key}. Orbyn cannot change it here.`, { key: edit.key, locked_by: "Claude managed policy settings" });
    }
  }
  return null;
}
