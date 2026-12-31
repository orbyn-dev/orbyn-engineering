/** Shared pieces for the Config area: config value formatting, draft edits and the conflict comparison. */
import type { ConfigEdit } from "../../../../../generated/ConfigEdit";
import type { ConfigValue } from "../../../../../generated/ConfigValue";
import type { ProviderConfigView } from "../../../../../generated/ProviderConfigView";
import { Callout } from "../providerReadinessUi";
import type { ConfigMcpEdit } from "./mcp/providerConfigMcpUi";

export const SOURCE_LABEL: Record<ConfigValue["effective_source"], string> = {
  managed_policy: "Managed policy",
  orbyn_default: "Orbyn default",
  harness_profile_named: "Active profile",
  harness_profile: "Profile file",
  provider_default: "Provider default",
};

/** A write goes to the layer that currently sets the key: the active named profile, else the base. */
export const initialFor = (value: ConfigValue): string => value.profile ?? value.profile_base ?? "";
export const fileValue = (value: ConfigValue): string | null => value.profile ?? value.profile_base ?? null;

export const editsFor = (view: ProviderConfigView, drafts: Record<string, string>): ConfigEdit[] => {
  const edits: ConfigEdit[] = [];
  for (const value of view.values) {
    const raw = drafts[value.key];
    if (raw === undefined) continue;
    const initial = initialFor(value);
    if (raw.trim() === initial.trim()) continue;
    edits.push({ key: value.key, value: raw.trim() === "" ? null : raw.trim() });
  }
  return edits;
};

/** Round-27: closed managed keys (`allowed` non-empty) must hold one of their allowed values; a non-empty unknown value blocks preview. */
export function closedKeyErrors(view: ProviderConfigView, drafts: Record<string, string>, isCodex: boolean): Record<string, string> {
  const errors: Record<string, string> = {};
  for (const entry of view.managed_keys) {
    if (!entry.allowed || entry.allowed.length === 0 || entry.editable === false) continue;
    const value = view.values.find((candidate) => candidate.key === entry.key);
    const raw = drafts[entry.key] ?? (value ? initialFor(value) : "");
    if (raw.trim() !== "" && !entry.allowed.includes(raw.trim())) {
      errors[entry.key] = `${isCodex ? "Codex " : ""}${entry.key} must be one of: ${entry.allowed.join(", ")}.`;
    }
  }
  return errors;
}

export const sourceSummary = (view: ProviderConfigView): string => {
  if (!view.supported) return "Native configuration (not edited by Orbyn)";
  const hasProfile = view.values.some((value) => value.profile !== undefined || value.profile_base !== undefined);
  const hasOrbyn = view.values.some((value) => value.orbyn_default !== undefined);
  const parts = [hasOrbyn ? "Orbyn defaults" : null, hasProfile ? (view.active_profile ? `profile ${view.active_profile}` : "profile file") : null].filter(Boolean);
  return parts.length > 0 ? parts.join(" + ") : "Provider defaults";
};

export interface ConfigConflict {
  message: string;
  current?: string;
  expected?: string;
  disk: ProviderConfigView | null;
  pending: ConfigEdit[];
  reset: boolean;
  mcpEdits?: ConfigMcpEdit[];
}

export const ANTIGRAVITY_CONFIG: ConfigOwnershipView = {
  engine: "antigravity",
  supported: false,
  shared: false,
  read_only: false,
  exists: true,
  managed_keys: [],
  values: [],
  preserved_fields: 0,
  unsupported: {
    reason: "Antigravity keeps its own configuration and sign-in settings in Antigravity. Orbyn does not edit an Antigravity profile; its setup stays with the provider.",
    reopen_native: true,
    reopen_hint: "Antigravity's own settings or configuration",
  },
  applies: "restart",
};

export interface ConfigNotice {
  tone: "ok" | "warn" | "alert";
  title: string;
  text: string;
  placement?: "top" | "inline";
}

export const changeText = (value: string | null): string => (value === null ? "(removed)" : value === "" ? "(empty)" : value);
const formatValue = (value: string | null): string => (value === null ? "(not set)" : JSON.stringify(value));
const profileLine = (key: string, value: string | null): string => `${key} = ${formatValue(value)}`;

/** On disk beside the kept preview: only managed keys are compared, since unknown fields are never echoed. */
export function ComparePanels({ conflict, view }: { conflict: ConfigConflict; view: ProviderConfigView }) {
  const keys = conflict.reset ? view.managed_keys.map((entry) => entry.key) : conflict.pending.map((edit) => edit.key);
  const afterFor = (key: string): string | null => (conflict.reset ? null : conflict.pending.find((entry) => entry.key === key)?.value ?? null);
  const diskFor = (key: string): string | null => {
    const value = conflict.disk?.values.find((entry) => entry.key === key) ?? view.values.find((entry) => entry.key === key);
    return value ? fileValue(value) : null;
  };
  return (
    <div className="pw-config-compare">
      <div className="pw-config-side">
        <b>On disk{conflict.current ? ` · ${conflict.current}` : ""}</b>
        <small>{conflict.disk ? "Read again after the conflict" : "Could not be read again"}</small>
        <pre>{keys.map((key) => profileLine(key, diskFor(key))).join("\n")}</pre>
      </div>
      <div className="pw-config-side">
        <b>Your preview · not written</b>
        <small>{conflict.reset ? "Every managed key removed" : "Kept beside the disk version"}</small>
        <pre>{keys.map((key) => profileLine(key, afterFor(key))).join("\n")}</pre>
        {conflict.mcpEdits && conflict.mcpEdits.length > 0 ? <p className="pw-muted" data-mcp-conflict-pending>MCP servers pending: {conflict.mcpEdits.map((edit) => `${edit.action} ${edit.name}${edit.rename_to ? ` → ${edit.rename_to}` : ""}`).join(", ")}</p> : null}
      </div>
    </div>
  );
}

/** Concise summary of how Orbyn writes supported profile files safely. */
export function ConfigRulesCallouts() {
  return (
    <Callout title="Safe profile edits">
      <p>
        Edits validate, write atomically, preserve comments and unknown fields, and stop for side-by-side comparison if the file changed externally.
      </p>
    </Callout>
  );
}

/** Round-22 B2: Codex config ownership copy (W10 `ProviderConfigView` shared/read-only fields) and classification. */
export const OWNERSHIP_COPY = {
  SHARED_BASE: "This is the shared Codex config used by Codex connections without their own isolated home. Edits here can change those other connections.",
  SHARED_FALLBACK: "This connection's own Codex home could not be isolated; this is the shared Codex config, so Orbyn will not edit it here to avoid changing other Codex connections.",
  ISOLATED: "This connection has its own isolated Codex home; edits here do not change the shared Codex config or other Codex connections.",
  UNREADABLE: "Codex admin requirements exist but could not be read, so Orbyn cannot tell whether they lock these values. Edits are refused until they can be read.",
  LOCK_SOURCE: "Codex admin requirements",
} as const;

export type ConfigOwnershipView = ProviderConfigView & {
  shared?: boolean;
  shared_warning?: string | null;
  read_only?: boolean;
  read_only_reason?: string | null;
  locks_unknown?: boolean;
};

export interface OwnershipLockedKey {
  key: string;
  label: string;
  lockedBy: string;
  lockedValue: string | null;
  reason: string;
}

export interface ConfigOwnershipCopy {
  /** True only when a Codex view carries B2 fields or ownership notes; legacy Codex views keep the old editor. */
  relevant: boolean;
  state: "shared" | "readonly" | "fallback" | "isolated" | null;
  shared: boolean | undefined;
  sharedWarning: string | null;
  sharedFallback: boolean;
  readOnly: boolean;
  readOnlyReason: string | null;
  locksUnknown: boolean;
  lockedKeys: OwnershipLockedKey[];
  managedDefaultsNotes: string[];
  noLocalNotes: string[];
  cloudNotes: string[];
  isolatedNote: string | null;
  otherNotes: string[];
}

const nonEmpty = (value: unknown): string | null => (typeof value === "string" && value.trim() ? value.trim() : null);
/** W10 keeps markdown backticks in backend strings; the UI renders plain text (W10/W6 agreement). */
export const stripBackticks = (value: string): string => value.replace(/`/g, "");
const plain = (value: string | null): string | null => (value === null ? null : stripBackticks(value));

/** Codex structured values are preserved untouched by Reset, so they do not block a scalar reset. */
export const isStructuredConfigValue = (value: ConfigValue | undefined): boolean =>
  value?.locked_by === "Codex config.toml" && value?.locked_value === "Structured value";

/** Returns a user-facing reason when scalar managed-key locks prevent a full reset, or null if reset is allowed. */
export function resetBlockedReasonOf(view: ProviderConfigView): string | null {
  if (view.locks_unknown) {
    return "Reset is unavailable while managed policy locks cannot be read.";
  }
  const blocked = view.managed_keys.flatMap((entry) => {
    const value = view.values.find((candidate) => candidate.key === entry.key);
    if (isStructuredConfigValue(value)) return [];
    const locked = !entry.editable || value?.locked_value !== undefined || value?.locked_by !== undefined;
    if (!locked) return [];
    const source = nonEmpty(value?.locked_by);
    return [{ key: entry.key, lockedBy: source ? stripBackticks(source) : null }];
  });
  if (blocked.length === 0) return null;
  const blockedKeys = new Set(blocked.map((entry) => entry.key));
  const source = blocked.find((entry) => entry.lockedBy)?.lockedBy ?? "Managed key locks";
  const keys = blocked.map((entry) => entry.key).join(", ");
  const hasEditable = view.managed_keys.some((entry) => entry.editable && !blockedKeys.has(entry.key));
  return hasEditable
    ? `Reset is unavailable because ${source} lock ${keys}. Edit unlocked keys individually instead.`
    : `Reset is unavailable because ${source} lock ${keys}; no managed keys can be edited here.`;
}

/** Honest Codex ownership state from W10 fields; older payloads without B2 fields keep the existing editor unchanged. */
export function configOwnershipOf(view: ProviderConfigView, isCodex: boolean): ConfigOwnershipCopy {
  const raw = view as ConfigOwnershipView;
  const shared = typeof raw.shared === "boolean" ? raw.shared : undefined;
  const locksUnknown = raw.locks_unknown === true;
  // Only Codex B2 fields make the view read-only; Claude's existing locks_unknown editor behaviour stays unchanged.
  const readOnly = isCodex && (raw.read_only === true || locksUnknown);
  const notes = Array.isArray(view.notes) ? view.notes.filter((note): note is string => typeof note === "string" && note.trim() !== "") : [];
  const unreadable = plain(nonEmpty(raw.read_only_reason));
  const warningRaw = plain(nonEmpty(raw.shared_warning));
  const sharedFallback = isCodex && readOnly && shared === true && !locksUnknown
    && (unreadable === null || unreadable === OWNERSHIP_COPY.SHARED_FALLBACK || warningRaw === OWNERSHIP_COPY.SHARED_FALLBACK);
  const readOnlyReason = readOnly
    ? unreadable ?? (locksUnknown ? OWNERSHIP_COPY.UNREADABLE : sharedFallback ? OWNERSHIP_COPY.SHARED_FALLBACK : null)
    : null;
  const sharedWarning = isCodex
    ? warningRaw ?? (shared === true ? (sharedFallback ? OWNERSHIP_COPY.SHARED_FALLBACK : OWNERSHIP_COPY.SHARED_BASE) : null)
    : null;
  const lockedByFallback = notes.find((note) => /^Codex admin requirements lock /.test(note)) ? OWNERSHIP_COPY.LOCK_SOURCE : null;
  const lockedKeys: OwnershipLockedKey[] = readOnly || !isCodex ? [] : view.managed_keys.flatMap((entry) => {
    const value = view.values.find((candidate) => candidate.key === entry.key);
    if (entry.editable && value?.locked_value === undefined && value?.locked_by === undefined) return [];
    const lockedBy = stripBackticks(nonEmpty(value?.locked_by) ?? lockedByFallback ?? OWNERSHIP_COPY.LOCK_SOURCE);
    return [{
      key: entry.key,
      label: entry.label,
      lockedBy,
      lockedValue: value?.locked_value ?? null,
      reason: `${lockedBy} lock ${entry.key}. Orbyn cannot change it here.`,
    }];
  });
  const managedDefaultsNotes: string[] = [];
  const noLocalNotes: string[] = [];
  const cloudNotes: string[] = [];
  const otherNotes: string[] = [];
  let isolatedNote: string | null = null;
  for (const rawNote of notes) {
    const note = stripBackticks(rawNote);
    if (/new-thread defaults:|managed defaults:/.test(note)) managedDefaultsNotes.push(note);
    else if (/No local Codex admin requirements/.test(note)) noLocalNotes.push(note);
    else if (/Cloud-managed or macOS MDM/.test(note)) cloudNotes.push(note);
    else if (/own isolated Codex home/.test(note)) isolatedNote = note;
    else if (note === readOnlyReason || (locksUnknown && /could not be read/.test(note))) continue;
    else otherNotes.push(note);
  }
  const relevant = isCodex && (shared === true || raw.read_only === true || locksUnknown || warningRaw !== null || unreadable !== null
    || lockedKeys.length > 0 || managedDefaultsNotes.length > 0 || noLocalNotes.length > 0 || cloudNotes.length > 0 || isolatedNote !== null);
  const state = !relevant ? null : sharedFallback ? "fallback" : readOnly ? "readonly" : shared === true ? "shared" : shared === false ? "isolated" : null;
  return { relevant, state, shared, sharedWarning, sharedFallback, readOnly, readOnlyReason, locksUnknown, lockedKeys, managedDefaultsNotes, noLocalNotes, cloudNotes, isolatedNote, otherNotes };
}
