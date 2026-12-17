/** Round-22 B2 Codex config-ownership fixtures and lock refusal, split out to keep workspaceConfig.ts under the cap. */
import type { ProviderConfigView } from "../../src/generated/ProviderConfigView.ts";
import { err, type MockResponse } from "../api/types.ts";
import type { ConfigMcpView } from "./workspaceConfigMcp.ts";

export type OwnershipConfigView = ProviderConfigView & {
  mcp?: ConfigMcpView;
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

function baseCodex(id = "codex"): OwnershipConfigView {
  return {
    engine: id, supported: true, shared: false, read_only: false, format: "toml", path: "~/.codex/config.toml",
    exists: true, generation: "sha256:codex-7f3a", active_profile: "work",
    managed_keys: [
      { key: "model", label: "Model", allowed: [], editable: true },
      { key: "model_reasoning_effort", label: "Reasoning effort", allowed: [], editable: true },
      { key: "approval_policy", label: "Approval policy", allowed: ["untrusted", "on-request", "never"], editable: true },
      { key: "sandbox_mode", label: "Sandbox mode", allowed: ["read-only", "workspace-write", "danger-full-access"], editable: true },
    ],
    values: [
      { key: "model", effective: "gpt-6-mini", effective_source: "harness_profile_named", orbyn_default: "gpt-6-astra", profile: "gpt-6-mini", profile_base: "gpt-6-astra", overridden: [{ value: "gpt-6-astra", source: "harness_profile" }] },
      { key: "model_reasoning_effort", effective: "medium", effective_source: "harness_profile", orbyn_default: "medium", profile: "medium", profile_base: "medium" },
      { key: "approval_policy", effective: "on-request", effective_source: "harness_profile_named", profile: "on-request", profile_base: "untrusted", overridden: [{ value: "untrusted", source: "harness_profile" }] },
      { key: "sandbox_mode", effective: "workspace-write", effective_source: "harness_profile_named", profile: "workspace-write", profile_base: "read-only", overridden: [{ value: "read-only", source: "harness_profile" }] },
    ],
    mcp: { servers: [{ name: "filesystem", transport: "stdio" }, { name: "linear", transport: "stdio" }, { name: "notion", transport: "http" }], server_count: 3, editable: true, structured: false },
    preserved_fields: 2, applies: "restart",
  };
}

export function lockedCodexConfig(): OwnershipConfigView {
  const base = baseCodex();
  return {
    ...base,
    shared: true, shared_warning: OWNERSHIP_SHARED, read_only: false, locks_unknown: false,
    managed_keys: base.managed_keys.map((entry) => ({ ...entry, editable: entry.key === "model_reasoning_effort" })),
    values: base.values.map((value) => value.key === "model"
      ? { ...value, locked_value: "gpt-6-mini", locked_by: OWNERSHIP_LOCK }
      : value.key === "approval_policy"
        ? { ...value, effective: "never", effective_source: "managed_policy", profile: undefined, profile_base: undefined, overridden: undefined, locked_value: "never", locked_by: OWNERSHIP_LOCK }
        : value.key === "sandbox_mode"
          ? { ...value, effective: "read-only", effective_source: "managed_policy", profile: undefined, profile_base: undefined, overridden: undefined, locked_value: "read-only", locked_by: OWNERSHIP_LOCK }
          : value),
    mcp: { servers: base.mcp?.servers ?? [], server_count: base.mcp?.server_count ?? 0, editable: false, locked_by: OWNERSHIP_LOCK, structured: false },
    notes: [...BASE_NOTES, OWNERSHIP_MANAGED, OWNERSHIP_CLOUD, "Codex admin requirements lock approval_policy and sandbox_mode; model and reasoning effort keep their own lock rules."],
  };
}

export function ownershipReadonlyConfig(): OwnershipConfigView {
  const base = baseCodex();
  return {
    ...base,
    shared: true, shared_warning: OWNERSHIP_SHARED, read_only: true, locks_unknown: true, read_only_reason: OWNERSHIP_UNREADABLE,
    managed_keys: base.managed_keys.map((entry) => ({ ...entry, editable: false })),
    mcp: { servers: base.mcp?.servers ?? [], server_count: base.mcp?.server_count ?? 0, editable: false, structured: false },
    notes: [...BASE_NOTES, OWNERSHIP_UNREADABLE, OWNERSHIP_CLOUD],
  };
}

export function ownershipFallbackConfig(): OwnershipConfigView {
  const base = baseCodex();
  return {
    ...base,
    shared: true, shared_warning: OWNERSHIP_FALLBACK, read_only: true, locks_unknown: false, read_only_reason: OWNERSHIP_FALLBACK,
    managed_keys: base.managed_keys.map((entry) => ({ ...entry, editable: false })),
    mcp: { servers: base.mcp?.servers ?? [], server_count: base.mcp?.server_count ?? 0, editable: false, structured: false },
    notes: [...BASE_NOTES],
  };
}

export function ownershipIsolatedConfig(): OwnershipConfigView {
  const base = baseCodex();
  return {
    ...base,
    connection: "codex-work", path: "~/.codex-work/config.toml", generation: "sha256:codex-work-7f3a",
    shared: false, shared_warning: null, read_only: false, locks_unknown: false, read_only_reason: null,
    mcp: base.mcp,
    notes: [...BASE_NOTES, OWNERSHIP_NO_LOCAL, OWNERSHIP_ISOLATED],
  };
}

/** Round-27: admin requirements lock both permission keys; model/effort keep their own editable rules. */
export function policyLockedCodexConfig(): OwnershipConfigView {
  const base = baseCodex();
  return {
    ...base,
    shared: true, shared_warning: OWNERSHIP_SHARED, read_only: false, locks_unknown: false,
    managed_keys: base.managed_keys.map((entry) => ({ ...entry, editable: entry.key !== "approval_policy" && entry.key !== "sandbox_mode" })),
    values: base.values.map((value) => value.key === "approval_policy"
      ? { ...value, effective: "never", effective_source: "managed_policy", profile: undefined, profile_base: undefined, overridden: undefined, locked_value: "never", locked_by: OWNERSHIP_LOCK }
      : value.key === "sandbox_mode"
        ? { ...value, effective: "read-only", effective_source: "managed_policy", profile: undefined, profile_base: undefined, overridden: undefined, locked_value: "read-only", locked_by: OWNERSHIP_LOCK }
        : value),
    mcp: { servers: base.mcp?.servers ?? [], server_count: base.mcp?.server_count ?? 0, editable: false, locked_by: OWNERSHIP_LOCK, structured: false },
    notes: [...BASE_NOTES, OWNERSHIP_CLOUD, "Codex admin requirements lock approval_policy and sandbox_mode; model and reasoning effort stay editable."],
  };
}

/** Round-27: a structured approval_policy in Codex config.toml is preserved untouched and not editable; sandbox stays editable. */
export function policyStructuredCodexConfig(): OwnershipConfigView {
  const base = baseCodex();
  return {
    ...base,
    managed_keys: base.managed_keys.map((entry) => ({ ...entry, editable: entry.key !== "approval_policy" })),
    values: base.values.map((value) => value.key === "approval_policy"
      ? { key: "approval_policy", effective_source: "provider_default", locked_by: "Codex config.toml", locked_value: "Structured value", overridden: [] }
      : value),
    mcp: base.mcp,
    notes: [...BASE_NOTES, "Codex config.toml sets approval_policy to a structured value; Orbyn preserves it untouched and cannot edit it."],
  };
}

const policyKeys = (): ProviderConfigView["managed_keys"] => [
  { key: "model", label: "Model", allowed: [], editable: true },
  { key: "model_reasoning_effort", label: "Reasoning effort", allowed: [], editable: true },
  { key: "approval_policy", label: "Approval policy", allowed: ["untrusted", "on-request", "never"], editable: true },
  { key: "sandbox_mode", label: "Sandbox mode", allowed: ["read-only", "workspace-write", "danger-full-access"], editable: true },
];
const unsetValues = (): ProviderConfigView["values"] => policyKeys().map((entry) => ({ key: entry.key, effective_source: "provider_default" as const }));

/** Round-27: readable empty Codex config — all four managed keys editable and unset; saving sets a value. */
export function policyEmptyCodexConfig(): OwnershipConfigView {
  return {
    engine: "codex", supported: true, shared: false, shared_warning: null, read_only: false, locks_unknown: false, format: "toml", path: "~/.codex/config.toml",
    exists: true, generation: "sha256:codex-empty", managed_keys: policyKeys(), values: unsetValues(), preserved_fields: 0, applies: "restart",
    mcp: { servers: [], server_count: 0, editable: true, structured: false },
    notes: [...BASE_NOTES],
  };
}

/** Round-27: missing Codex config — editable; saving with expected_generation "absent" creates the file. */
export function policyMissingCodexConfig(): OwnershipConfigView {
  return {
    ...policyEmptyCodexConfig(),
    exists: false, generation: "absent", path: "~/.codex/config.toml",
    notes: ["The profile does not exist yet; saving a value creates it.", ...BASE_NOTES],
  };
}

/** Round-27: an existing non-allowed approval_policy value is surfaced by the select and blocks preview client-side. */
export function policyInvalidCodexConfig(): OwnershipConfigView {
  const base = baseCodex();
  return {
    ...base,
    values: base.values.map((value) => value.key === "approval_policy"
      ? { ...value, effective: "sometimes", effective_source: "harness_profile_named", profile: "sometimes", profile_base: "sometimes", overridden: [] }
      : value),
  };
}

/** Round-28: a structured `mcp_servers` shape is read-only for MCP while scalar keys stay editable; reset preserves it. */
export function mcpStructuredCodexConfig(): OwnershipConfigView {
  const base = baseCodex();
  return {
    ...base,
    mcp: { servers: [{ name: "broken", transport: "unknown" }], server_count: 1, editable: false, structured: true },
    notes: [...BASE_NOTES],
  };
}

/** Refuses edits a lock, unknown locks, a read-only view or shared fallback forbids; old Claude messages stay for old views. */
export function lockedEdit(view: ProviderConfigView, wanted: Wanted): MockResponse | null {
  const own = view as OwnershipConfigView;
  if (own.read_only === true) {
    const reason = own.read_only_reason ?? "This profile is read-only; nothing was written.";
    return err(409, own.locks_unknown ? "config_locks_unknown" : "config_read_only", reason.endsWith("Nothing was changed.") ? reason : `${reason} Nothing was changed.`);
  }
  if (view.locks_unknown && wanted.length > 0) {
    return err(409, "config_locks_unknown", "Claude managed policy settings exist but could not be read, so Orbyn cannot tell whether they lock these values. Nothing was changed.");
  }
  for (const edit of wanted) {
    const structured = view.values.find((value) => value.key === edit.key && value.locked_by === "Codex config.toml" && value.locked_value === "Structured value");
    if (structured) {
      return err(409, "config_structured_value", `The Codex profile sets \`${edit.key}\` to a structured value Orbyn cannot edit. Edit it in the provider's own configuration.`, { key: edit.key });
    }
    const lockedValue = own.read_only === undefined ? undefined : view.values.find((value) => value.key === edit.key && value.locked_by !== undefined);
    if (lockedValue?.locked_by) {
      return err(409, "config_locked", `${lockedValue.locked_by} lock \`${edit.key}\`. Orbyn cannot change it here.`, { key: edit.key, locked_by: lockedValue.locked_by });
    }
    const managed = view.managed_keys.find((entry) => entry.key === edit.key && !entry.editable);
    const locked = view.values.find((value) => value.key === edit.key && value.locked_value !== undefined);
    if (managed || locked) {
      return err(409, "config_locked", `Claude managed policy settings lock ${edit.key}. Orbyn cannot change it here.`, { key: edit.key, locked_by: "Claude managed policy settings" });
    }
  }
  return null;
}
