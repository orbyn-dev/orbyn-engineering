/**
 * mock-fixture: W10 provider config ownership and connection binding/test/endpoint/rebind routes.
 * Mirrors the Core contract: supported profiles are codex (TOML) and claude (JSON); every other
 * provider reports unsupported with a native-reopen hint. Nothing here is shipped.
 */
import type { ConfigChange } from "../../src/generated/ConfigChange.ts";
import type { ConfigEdit } from "../../src/generated/ConfigEdit.ts";
import type { ConfigManagedKey } from "../../src/generated/ConfigManagedKey.ts";
import type { ConfigValue } from "../../src/generated/ConfigValue.ts";
import type { ConnectionTestResult } from "../../src/generated/ConnectionTestResult.ts";
import type { ProviderConfigPreview } from "../../src/generated/ProviderConfigPreview.ts";
import type { ProviderConfigView } from "../../src/generated/ProviderConfigView.ts";
import type { ProviderInstanceBinding } from "../../src/generated/ProviderInstanceBinding.ts";
import type { ProviderInstanceBindingResult } from "../../src/generated/ProviderInstanceBindingResult.ts";
import type { JsonValue } from "../../src/api/types.ts";
import { instanceSecretKeyNames } from "../api/routesSettings.ts";
import type { MockContext } from "../api/state.ts";
import { err, type MockResponse, type Scenario } from "../api/types.ts";
import { scopedPreferences, writePreferences } from "../api/workspaceHelpers.ts";
import { WORKSPACE_BINDING_SECRETS } from "./providerWorkspace.ts";
import { OWNERSHIP_FALLBACK, lockedCodexConfig, lockedEdit, ownershipFallbackConfig, ownershipIsolatedConfig, ownershipReadonlyConfig, policyEmptyCodexConfig, policyInvalidCodexConfig, policyLockedCodexConfig, policyMissingCodexConfig, mcpStructuredCodexConfig, policyStructuredCodexConfig, type OwnershipConfigView, type Wanted } from "./workspaceConfigOwnership.ts";
import { policyValidationRefusal, wantedFor } from "./workspaceConfigPolicy.ts";
import { codexConfig, priorCodexConfig } from "./workspaceConfigCodex.ts";
import { mcpEditResult, mcpRestoreChanges, type ConfigMcpEdit, type McpCapableView } from "./workspaceConfigMcp.ts";
import {
  restoreResult, seedSnapshot, SNAPSHOT_SHA, snapshotAfterWrite, withPrevious,
  type RestoreMode, type StoredSnapshot,
} from "./workspaceConfigSnapshots.ts";

interface StoredBinding {
  endpoint: string | null;
  host: string | undefined;
  aliases: string[];
  boundAt: string;
}

interface ProviderStateMock {
  scenario: Scenario;
  configs: Map<string, ProviderConfigView>;
  serial: number;
  /** providers-config-conflict: the first preview sees a file that changes before the write. */
  conflictArmed: boolean;
  bindings: Map<string, StoredBinding>;
  /** One in-memory prior-version snapshot per profile, captured after a successful write/reset. */
  snapshots: Map<string, StoredSnapshot>;
  /** Restore refusal scenario for the next POST config/restore. */
  restoreMode: RestoreMode;
  /** providers-codex-ownership-stale: the first PUT is refused as read-only and the view becomes read-only. */
  staleReadOnly: boolean;
}

const SEEDED_SNAPSHOT_TIME = "2026-12-16T11:31:00Z";

function restoreModeFor(scenario: Scenario): RestoreMode {
  if (scenario === "providers-config-restore-conflict") return "conflict";
  if (scenario === "providers-config-restore-missing") return "missing";
  if (scenario === "providers-config-restore-unreadable") return "unreadable";
  if (scenario === "providers-config-restore-locked") return "locked";
  if (scenario === "providers-config-restore-locks-unknown") return "locks_unknown";
  return "ok";
}

const states = new WeakMap<MockContext, ProviderStateMock>();

function stateFor(ctx: MockContext): ProviderStateMock {
  let state = states.get(ctx);
  if (!state) {
    state = { scenario: ctx.scenario, configs: new Map(), serial: 0, conflictArmed: false, bindings: new Map(), snapshots: new Map(), restoreMode: "ok", staleReadOnly: false };
    states.set(ctx, state);
  }
  return state;
}

export function resetProviderWorkspaceState(ctx: MockContext, scenario: Scenario): void {
  const state: ProviderStateMock = { scenario, configs: new Map(), serial: 0, conflictArmed: scenario === "providers-config-conflict", bindings: new Map(), snapshots: new Map(), restoreMode: restoreModeFor(scenario), staleReadOnly: scenario === "providers-codex-ownership-stale" };
  if (scenario === "providers-binding") {
    for (const seed of WORKSPACE_BINDING_SECRETS) {
      state.bindings.set(seed.instance, { endpoint: "https://api.example.com/v1", host: "api.example.com", aliases: [...seed.keys].sort(), boundAt: ctx.now() });
    }
  }
  seedConfigScenario(state, scenario);
  states.set(ctx, state);
}

// ---------------------------------------------------------------- config ownership

const unsupported = (id: string, reason: string, reopen: boolean, hint?: string): OwnershipConfigView => ({
  engine: id,
  supported: false,
  shared: false,
  read_only: false,
  exists: true,
  managed_keys: [],
  values: [],
  preserved_fields: 0,
  unsupported: { reason, reopen_native: reopen, ...(hint === undefined ? {} : { reopen_hint: hint }) },
  applies: "restart",
});

const claudeKeys: ConfigManagedKey[] = [{ key: "model", label: "Model", allowed: [], editable: true }];

/** Round-22 B2 Codex config-ownership fixtures (copy mirrors W10 codex_admin.rs; UI renders W10 fields verbatim). */
/** Scenarios that start with a restorable previous version (or an expired/absent one). */
function seedConfigScenario(state: ProviderStateMock, scenario: Scenario): void {
  if (scenario === "providers-codex-policy-locked") { state.configs.set("codex", policyLockedCodexConfig()); return; }
  if (scenario === "providers-codex-policy-unknown") { state.configs.set("codex", ownershipReadonlyConfig()); return; }
  if (scenario === "providers-codex-policy-fallback") { state.configs.set("codex", ownershipFallbackConfig()); return; }
  if (scenario === "providers-codex-policy-isolated") { state.configs.set("codex", ownershipIsolatedConfig()); return; }
  if (scenario === "providers-codex-policy-structured") { state.configs.set("codex", policyStructuredCodexConfig()); return; }
  if (scenario === "providers-codex-policy-empty") { state.configs.set("codex", policyEmptyCodexConfig()); return; }
  if (scenario === "providers-codex-policy-missing") { state.configs.set("codex", policyMissingCodexConfig()); return; }
  if (scenario === "providers-codex-policy-invalid") { state.configs.set("codex", policyInvalidCodexConfig()); return; }
  if (scenario === "providers-codex-policy" || scenario === "providers-codex-policy-validation" || scenario === "providers-codex-policy-previous") { state.configs.set("codex", codexConfig("codex")); if (scenario === "providers-codex-policy-previous") { const seeded = seedSnapshot(codexConfig("codex"), priorCodexConfig("codex"), "sha256:codex-9e4b", SEEDED_SNAPSHOT_TIME, SNAPSHOT_SHA); state.snapshots.set("codex", seeded.snapshot); state.configs.set("codex", seeded.view); } return; }
  if (scenario === "providers-codex-ownership" || scenario === "providers-codex-ownership-stale") { state.configs.set("codex", lockedCodexConfig()); return; }
  if (scenario === "providers-codex-ownership-readonly") { state.configs.set("codex", ownershipReadonlyConfig()); return; }
  if (scenario === "providers-codex-ownership-fallback") { state.configs.set("codex", ownershipFallbackConfig()); return; }
  if (scenario === "providers-codex-ownership-isolated") { state.configs.set("codex", ownershipIsolatedConfig()); return; }
  if (scenario === "providers-codex-mcp" || scenario === "providers-codex-mcp-add" || scenario === "providers-codex-mcp-preview" || scenario === "providers-codex-mcp-applied" || scenario === "providers-codex-mcp-validation" || scenario === "providers-codex-mcp-narrow") { state.configs.set("codex", codexConfig("codex")); return; }
  if (scenario === "providers-codex-mcp-previous") { const seeded = seedSnapshot(codexConfig("codex"), priorCodexConfig("codex"), "sha256:codex-9e4b", SEEDED_SNAPSHOT_TIME, SNAPSHOT_SHA); state.snapshots.set("codex", seeded.snapshot); state.configs.set("codex", seeded.view); return; }
  if (scenario === "providers-codex-mcp-locked") { state.configs.set("codex", policyLockedCodexConfig()); return; }
  if (scenario === "providers-codex-mcp-unknown") { state.configs.set("codex", ownershipReadonlyConfig()); return; }
  if (scenario === "providers-codex-mcp-fallback") { state.configs.set("codex", ownershipFallbackConfig()); return; }
  if (scenario === "providers-codex-mcp-structured") { state.configs.set("codex", mcpStructuredCodexConfig()); return; }
  if (scenario === "providers-codex-mcp-empty") { state.configs.set("codex", policyEmptyCodexConfig()); return; }
  if (scenario === "providers-codex-mcp-missing") { state.configs.set("codex", policyMissingCodexConfig()); return; }
  const withSnapshot = scenario === "providers-config-previous"
    || scenario === "providers-config-restore-conflict"
    || scenario === "providers-config-restore-missing"
    || scenario === "providers-config-restore-unreadable"
    || scenario === "providers-config-restore-locked"
    || scenario === "providers-config-restore-locks-unknown";
  if (scenario === "providers-config-restore-expired") {
    // The snapshot expired before the read, so the view offers no previous version at all.
    state.configs.set("codex", codexConfig("codex"));
    return;
  }
  if (!withSnapshot) return;
  const seeded = seedSnapshot(codexConfig("codex"), priorCodexConfig("codex"), "sha256:codex-9e4b", SEEDED_SNAPSHOT_TIME, SNAPSHOT_SHA);
  state.snapshots.set("codex", seeded.snapshot);
  state.configs.set("codex", seeded.view);
}

function claudeConfig(id: string): OwnershipConfigView {
  return {
    engine: id,
    supported: true,
    shared: false,
    read_only: false,
    format: "json",
    path: "~/.claude/settings.json",
    exists: true,
    generation: "sha256:claude-4c1d",
    managed_keys: claudeKeys,
    values: [{ key: "model", effective: "sonnet-4.6", effective_source: "harness_profile", orbyn_default: "sonnet-4.6", profile: "sonnet-4.6" }],
    preserved_fields: 2,
    applies: "restart",
  };
}

function configFor(ctx: MockContext, state: ProviderStateMock, id: string): ProviderConfigView {
  const kept = state.configs.get(id);
  if (kept) {
    const snapshot = state.snapshots.get(id);
    // A snapshot only describes the current generation; an external change (or an expired one) drops it from the view.
    if (snapshot && snapshot.generationAfter !== kept.generation) state.snapshots.delete(id);
    const current = withPrevious(kept, state.snapshots.get(id));
    state.configs.set(id, current);
    return current;
  }
  const instance = currentInstances(ctx).find((entry) => entry.id === id);
  const family = instance?.driver ?? id;
  let view: ProviderConfigView;
  if (family === "codex") view = { ...codexConfig(id), ...(instance ? { connection: instance.id, path: "~/.codex-work/config.toml" } : {}) };
  else if (family === "claude") view = { ...claudeConfig(id), ...(instance ? { connection: instance.id, path: "~/.claude-work/settings.json" } : {}) };
  else if (family === "deepseek") view = unsupported(id, "DeepSeek Harness runs from Orbyn's bundled runtime and keeps an Orbyn-owned profile. Orbyn does not edit it as a native configuration file.", false);
  else if (family === "opencode") view = unsupported(id, "OpenCode keeps its configuration in its own JSON profile. Orbyn does not edit it; reopen OpenCode's configuration instead.", true, "~/.config/opencode/opencode.json");
  else view = unsupported(id, `Orbyn does not edit ${instance?.name ?? id}'s configuration yet. Use the provider's own configuration instead.`, true, "Open the provider's own settings or configuration file, then recheck.");
  view = { ...view, ...(instance ? { connection: instance.id } : {}) };
  const snapshot = state.snapshots.get(id);
  if (snapshot && snapshot.generationAfter !== view.generation) state.snapshots.delete(id);
  const current = withPrevious(view, state.snapshots.get(id));
  state.configs.set(id, current);
  return current;
}

const SOURCE: Record<ConfigValue["effective_source"], string> = {
  managed_policy: "Managed policy",
  orbyn_default: "Orbyn default",
  harness_profile_named: "Active profile",
  harness_profile: "Profile file",
  provider_default: "Provider default",
};
export const configSourceLabel = (source: ConfigValue["effective_source"]): string => SOURCE[source] ?? source;

/** The profile-file value of a managed key, as a change's before/after. */
const fileValue = (value: ConfigValue): string | null => value.profile ?? value.profile_base ?? null;

function nextGeneration(state: ProviderStateMock, id: string): string {
  state.serial += 1;
  return `sha256:${id.replace(/[^a-z0-9]/gi, "")}-${state.serial + 1}b`;
}


/** The changes and next effective values an edit would make; pure, so a preview never writes. */
function computeChanges(view: ProviderConfigView, wanted: Wanted): { changes: ConfigChange[]; nextValues: ConfigValue[] } {
  const changes: ConfigChange[] = [];
  const nextValues = view.values.map((value) => ({ ...value }));
  for (const edit of wanted) {
    const value = nextValues.find((entry) => entry.key === edit.key);
    if (!value) continue;
    const before = fileValue(value);
    const after = edit.value;
    if (before === after) continue;
    const afterEffective = after ?? value.orbyn_default ?? null;
    const afterSource: ConfigValue["effective_source"] = after !== null
      ? (view.active_profile ? "harness_profile_named" : "harness_profile")
      : value.orbyn_default !== undefined ? "orbyn_default" : "provider_default";
    changes.push({ key: edit.key, before, after, effective_before: value.effective ?? null, effective_after: afterEffective });
    if (after === null) {
      delete value.profile;
      delete value.profile_base;
      delete value.overridden;
      if (afterEffective !== null) value.effective = afterEffective; else delete value.effective;
      value.effective_source = afterSource;
    } else {
      value.profile = after;
      value.effective = after;
      value.effective_source = afterSource;
      if (value.profile_base === after) delete value.profile_base;
      if (value.profile_base !== undefined) value.overridden = [{ value: value.profile_base, source: "harness_profile" }];
      else delete value.overridden;
    }
  }
  return { changes, nextValues };
}

function conflictError(current: string | undefined, expected: string): MockResponse {
  return err(409, "config_conflict", "The profile file changed since it was read. Nothing was written; re-read it and try again.", {
    current_generation: current,
    expected_generation: expected,
  });
}


function handleConfig(ctx: MockContext, method: string, seg: string[], data: Record<string, unknown>): MockResponse | null {
  const id = seg[2];
  if (!id || seg[1] !== "engines") return null;
  const state = stateFor(ctx);
  const tail = seg.slice(3);
  if (method === "GET" && tail.length === 1 && tail[0] === "config") {
    return { status: 200, body: configFor(ctx, state, id) };
  }
  if (method === "POST" && tail.length === 2 && tail[0] === "config" && tail[1] === "preview") {
    const view = configFor(ctx, state, id);
    if (!view.supported) return err(422, "unsupported", "This provider's configuration is not editable.");
    const edits = Array.isArray(data.edits) ? (data.edits as ConfigEdit[]) : [];
    const mcpEdits = Array.isArray(data.mcp_edits) ? (data.mcp_edits as ConfigMcpEdit[]) : [];
    const reset = data.reset === true;
    if (reset && edits.length > 0) return err(400, "invalid_input", "Send either edits or reset, not both.");
    if (reset && mcpEdits.length > 0) return err(400, "invalid_input", "Send either reset or MCP edits, not both.");
    const validationRefusal = policyValidationRefusal(ctx.scenario, edits);
    if (validationRefusal) return validationRefusal;
    const wanted = wantedFor(view, edits, reset);
    if (typeof wanted === "string") return err(400, "invalid_input", wanted);
    const locked = lockedEdit(view, wanted);
    if (locked) return locked;
    const mcpResult = mcpEditResult(view as McpCapableView, mcpEdits, ctx.scenario);
    if (mcpResult.error) return mcpResult.error;
    const mcpChanges = mcpResult.changes ?? [];
    const { changes } = computeChanges(view, wanted);
    const preview = {
      config: view,
      changes,
      mcp_changes: mcpChanges,
      unchanged: changes.length === 0 && mcpChanges.length === 0,
      preserves_comments: view.format === "toml",
      preserves_unknown_fields: true,
    } as unknown as ProviderConfigPreview;
    // providers-config-conflict: another Orbyn window writes after the first preview, capturing a snapshot of the
    // bytes this view read; the disk generation and effort move on, so this preview's generation is stale.
    if (state.conflictArmed) {
      state.conflictArmed = false;
      const diskValues = view.values.map((value) => value.key === "model_reasoning_effort"
        ? { ...value, effective: "high", profile: "high", profile_base: "high", effective_source: "harness_profile" as const }
        : { ...value });
      const { previous: _viewPrevious, ...plainView } = view;
      const disk: ProviderConfigView = { ...plainView, generation: `sha256:${id}-disk`, values: diskValues };
      const { snapshot, next } = snapshotAfterWrite(view, disk, ctx.now());
      state.snapshots.set(id, snapshot);
      state.configs.set(id, next);
    }
    return { status: 200, body: preview };
  }
  if (method === "PUT" && tail.length === 1 && tail[0] === "config") {
    const view = configFor(ctx, state, id);
    if (!view.supported) return err(422, "unsupported", "This provider's configuration is not editable.");
    if (state.staleReadOnly) {
      // A stale editable view reaches the service after the file became read-only: refuse, write nothing, and re-read as fallback.
      state.staleReadOnly = false;
      state.configs.set(id, ownershipFallbackConfig());
      return err(409, "config_read_only", OWNERSHIP_FALLBACK, null);
    }
    const edits = Array.isArray(data.edits) ? (data.edits as ConfigEdit[]) : [];
    const mcpEdits = Array.isArray(data.mcp_edits) ? (data.mcp_edits as ConfigMcpEdit[]) : [];
    const expected = typeof data.expected_generation === "string" ? data.expected_generation : "";
    if (expected !== view.generation) return conflictError(view.generation, expected);
    const validationRefusal = policyValidationRefusal(ctx.scenario, edits);
    if (validationRefusal) return validationRefusal;
    const wanted = wantedFor(view, edits, false);
    if (typeof wanted === "string") return err(400, "invalid_input", wanted);
    const locked = lockedEdit(view, wanted);
    if (locked) return locked;
    const mcpResult = mcpEditResult(view as McpCapableView, mcpEdits, ctx.scenario);
    if (mcpResult.error) return mcpResult.error;
    const mcpChanges = mcpResult.changes ?? [];
    const { changes, nextValues } = computeChanges(view, wanted);
    if (changes.length === 0 && mcpChanges.length === 0) return { status: 200, body: { config: view, changes: [], mcp_changes: [], unchanged: true } };
    const createdNote = view.exists === false;
    const nextMcp = (mcpResult.next ?? (view as McpCapableView).mcp);
    const baseNext: ProviderConfigView = { ...view, ...(nextMcp ? { mcp: nextMcp } : {}), exists: true, generation: nextGeneration(state, id), values: nextValues, ...(createdNote ? { notes: (view.notes ?? []).filter((note) => !/does not exist yet/.test(note)) } : {}) } as ProviderConfigView;
    const { snapshot, next } = snapshotAfterWrite(view, baseNext, ctx.now());
    state.snapshots.set(id, snapshot);
    state.configs.set(id, next);
    return { status: 200, body: { config: next, changes, mcp_changes: mcpChanges, unchanged: false, prior_generation: view.generation } };
  }
  if (method === "POST" && tail.length === 2 && tail[0] === "config" && tail[1] === "restore") {
    const view = configFor(ctx, state, id);
    if (!view.supported) return err(422, "unsupported", "This provider's configuration is not editable.");
    const expected = typeof data.expected_generation === "string" ? data.expected_generation : "";
    if (!expected) return err(422, "invalid", "expected_generation is required.");
    if (state.restoreMode === "conflict") {
      // The file changed externally before the restore landed: the snapshot no longer matches and is pruned.
      state.snapshots.delete(id);
      const { previous: _previous, ...plain } = view;
      const disk: ProviderConfigView = { ...plain, generation: `sha256:${id}-disk` };
      state.configs.set(id, disk);
      return err(409, "config_conflict", "The profile file changed since it was read. Nothing was written; re-read it and try again.", {
        current_generation: disk.generation,
        expected_generation: expected,
      });
    }
    if (state.restoreMode === "missing") {
      state.snapshots.delete(id);
      const { previous: _previous, ...plain } = view;
      state.configs.set(id, plain);
      return err(404, "no_previous_version", "No previous version is kept for this profile. It may have expired, been consumed, or the profile changed outside Orbyn.");
    }
    if (state.restoreMode === "unreadable") {
      state.snapshots.delete(id);
      const { previous: _previous, ...plain } = view;
      state.configs.set(id, plain);
      return err(422, "previous_unreadable", "The previous version snapshot could not be read, so nothing was restored. It has been removed; the profile is unchanged.");
    }
    if (state.restoreMode === "locked") {
      return err(409, "config_locked", "Claude managed policy settings lock model. Orbyn cannot change it here.", { key: "model", locked_by: "Claude managed policy settings" });
    }
    if (state.restoreMode === "locks_unknown") {
      return err(409, "config_locks_unknown", "Claude managed policy settings exist but could not be read, so Orbyn cannot tell whether they lock these values. Nothing was changed.");
    }
    if (expected !== view.generation) return conflictError(view.generation, expected);
    const snapshot = state.snapshots.get(id);
    if (!snapshot || snapshot.generationAfter !== view.generation) {
      state.snapshots.delete(id);
      const { previous: _previous, ...plain } = view;
      state.configs.set(id, plain);
      return err(404, "no_previous_version", "No previous version is kept for this profile. It may have expired, been consumed, or the profile changed outside Orbyn.");
    }
    const currentMcp = (view as McpCapableView).mcp;
    const priorMcp = (snapshot.prior as McpCapableView).mcp;
    const mcpChanges = mcpRestoreChanges(currentMcp, priorMcp);
    if (currentMcp?.locked_by && mcpChanges.length > 0) {
      return err(409, "config_locked", "Codex admin requirements lock `mcp_servers`. Orbyn cannot restore a different value for it here.");
    }
    const result = restoreResult(view, snapshot);
    state.snapshots.delete(id);
    state.configs.set(id, result.config);
    return { status: 200, body: { ...result, mcp_changes: mcpChanges } };
  }
  if (method === "POST" && tail.length === 2 && tail[0] === "config" && tail[1] === "reset") {
    const view = configFor(ctx, state, id);
    if (!view.supported) return err(422, "unsupported", "This provider's configuration is not editable.");
    const resetMcpEdits = Array.isArray(data.mcp_edits) ? (data.mcp_edits as ConfigMcpEdit[]) : [];
    if (resetMcpEdits.length > 0) return err(400, "invalid_input", "Send either reset or MCP edits, not both.");
    const expected = typeof data.expected_generation === "string" ? data.expected_generation : "";
    if (expected !== view.generation) return conflictError(view.generation, expected);
    const wanted = wantedFor(view, [], true);
    if (typeof wanted === "string") return err(400, "invalid_input", wanted);
    const locked = lockedEdit(view, wanted);
    if (locked) return locked;
    const { changes, nextValues } = computeChanges(view, wanted);
    if (changes.length === 0) return { status: 200, body: { config: view, changes: [], unchanged: true } };
    const baseNext: ProviderConfigView = { ...view, generation: nextGeneration(state, id), values: nextValues };
    const { snapshot, next } = snapshotAfterWrite(view, baseNext, ctx.now());
    state.snapshots.set(id, snapshot);
    state.configs.set(id, next);
    return { status: 200, body: { config: next, changes, unchanged: false, prior_generation: view.generation } };
  }
  return null;
}

// ---------------------------------------------------------------- connection binding, test, endpoint, rebind

interface StoredInstance {
  id: string;
  driver?: string;
  name?: string;
  base_url?: string;
  server_url?: string;
  [key: string]: unknown;
}

function currentInstances(ctx: MockContext): StoredInstance[] {
  const raw = ctx.preferenceValues.provider_instances;
  return Array.isArray(raw) ? (raw as unknown as StoredInstance[]) : [];
}

function endpointOf(instance: StoredInstance): string | null {
  const raw = instance.driver === "claude" ? instance.base_url : instance.server_url;
  return typeof raw === "string" && raw.trim() !== "" ? raw.trim() : null;
}

function hostOf(endpoint: string | null): string | undefined {
  if (endpoint === null) return undefined;
  try { return new URL(endpoint).host; } catch { return endpoint; }
}

function savedAliases(ctx: MockContext, instance: StoredInstance): string[] {
  return instanceSecretKeyNames(ctx, instance.id);
}

function bindingView(ctx: MockContext, state: ProviderStateMock, instance: StoredInstance): ProviderInstanceBinding {
  const endpoint = endpointOf(instance);
  const saved = savedAliases(ctx, instance);
  let record = state.bindings.get(instance.id);
  // Saving a credential binds it to the current endpoint; with none saved there is no binding.
  if (!record && saved.length > 0 && endpoint !== null) {
    if (state.scenario === "providers-binding" || ctx.scenario === "providers-binding") {
      record = { endpoint, host: hostOf(endpoint), aliases: saved, boundAt: ctx.now() };
    } else {
      record = { endpoint, host: hostOf(endpoint), aliases: saved, boundAt: ctx.now() };
    }
    state.bindings.set(instance.id, record);
  }
  if (record) {
    const aliases = record.aliases.filter((alias) => saved.includes(alias));
    if (saved.length === 0 || aliases.length === 0) {
      state.bindings.delete(instance.id);
      record = undefined;
    } else if (aliases.length !== record.aliases.length) {
      record = { ...record, aliases };
      state.bindings.set(instance.id, record);
    }
  }
  if (!record || saved.length === 0) {
    const host = hostOf(endpoint);
    return { instance_id: instance.id, ...(endpoint === null ? {} : { endpoint }), ...(host === undefined ? {} : { host }), credential_aliases: [], saved_credential_aliases: saved, bound: false };
  }
  const recordHost = record.host ?? hostOf(record.endpoint);
  return {
    instance_id: instance.id,
    ...(record.endpoint === null ? {} : { endpoint: record.endpoint }),
    ...(recordHost === undefined ? {} : { host: recordHost }),
    credential_aliases: record.aliases,
    saved_credential_aliases: saved,
    bound: true,
    bound_at: record.boundAt,
  };
}

function bindingCovers(binding: ProviderInstanceBinding, instance: StoredInstance): boolean {
  const endpoint = endpointOf(instance);
  return binding.saved_credential_aliases.every((alias) => binding.credential_aliases.includes(alias))
    && binding.saved_credential_aliases.length === binding.credential_aliases.length
    && (binding.endpoint ?? null) === endpoint;
}

function bindingRequired(binding: ProviderInstanceBinding, instance: StoredInstance): MockResponse {
  return err(409, "endpoint_binding_required", "The endpoint changed or the saved credential is not bound to it. Rebind every saved credential before Orbyn uses it.", {
    endpoint: endpointOf(instance),
    required_aliases: binding.saved_credential_aliases,
    provided_aliases: binding.credential_aliases,
  });
}

function findInstance(ctx: MockContext, id: string): StoredInstance | undefined {
  return currentInstances(ctx).find((entry) => entry.id === id);
}

function issueBinding(ctx: MockContext, state: ProviderStateMock, instance: StoredInstance): ProviderInstanceBindingResult {
  const endpoint = endpointOf(instance);
  const saved = savedAliases(ctx, instance);
  if (saved.length === 0) state.bindings.delete(instance.id);
  else state.bindings.set(instance.id, { endpoint, host: hostOf(endpoint), aliases: [...saved].sort(), boundAt: ctx.now() });
  return { instance: instance as unknown as ProviderInstanceBindingResult["instance"], binding: bindingView(ctx, state, instance) };
}

function handleConnections(ctx: MockContext, method: string, seg: string[], data: Record<string, unknown>): MockResponse | null {
  if (seg[1] !== "settings" || seg[2] !== "provider-instances" || !seg[3]) return null;
  const id = seg[3];
  const tail = seg.slice(4);
  const state = stateFor(ctx);
  const instance = findInstance(ctx, id);
  if (!instance) return err(404, "not_found", `Provider instance ${id} was not found.`);
  if (method === "GET" && tail.length === 1 && tail[0] === "binding") {
    return { status: 200, body: bindingView(ctx, state, instance) };
  }
  if (method === "POST" && tail.length === 1 && tail[0] === "test") {
    const binding = bindingView(ctx, state, instance);
    if (binding.saved_credential_aliases.length > 0 && !bindingCovers(binding, instance)) return bindingRequired(binding, instance);
    const baseId = instance.driver ?? instance.id;
    const engine = ctx.engines.find((entry) => entry.id === baseId || entry.id === instance.id);
    const checkedAt = ctx.now();
    const result = (ok: boolean, stage: ConnectionTestResult["stage"], message: string, extra: Partial<ConnectionTestResult> = {}): MockResponse => ({
      status: 200,
      body: { ok, stage, message, checked_at: checkedAt, sends_no_paid_traffic: true, ...extra } satisfies ConnectionTestResult,
    });
    if (!engine || !engine.installed) return result(false, "reachable", `${engine?.name ?? baseId} was not found.`);
    if (engine.auth === "logged_out" || engine.start_issue?.kind === "signed_out") return result(false, "authenticated", engine.start_issue?.message ?? "The engine is signed out.");
    if (binding.saved_credential_aliases.length > 0) return result(true, "models", "Signed in and models are listed. Endpoint answered with one empty GET; session start is not confirmed by this probe.");
    return result(false, "authenticated", "The endpoint answered, but no credential or sign-in is recorded for this connection.");
  }
  if (method === "PUT" && tail.length === 1 && tail[0] === "endpoint") {
    const row = scopedPreferences(ctx, {}, ["provider_instances"]).rows[0];
    const expected = typeof data.expected_revision === "string" ? data.expected_revision : undefined;
    if (expected !== undefined && expected !== row?.revision) return err(409, "settings_conflict", "Settings changed. Reload before saving.");
    const rawEndpoint = typeof data.endpoint === "string" ? data.endpoint.trim() : "";
    if (rawEndpoint.length > 2048 || /\s/.test(rawEndpoint)) return err(422, "invalid_endpoint", "Use one http:// or https:// URL with no spaces or control characters.");
    if (rawEndpoint !== "") {
      let url: URL;
      try { url = new URL(rawEndpoint); } catch { return err(422, "invalid_endpoint", "That is not a valid endpoint URL."); }
      if (url.username !== "" || url.password !== "") return err(422, "invalid_endpoint", "An endpoint URL cannot contain a user name or password.");
      const claude = instance.driver === "claude";
      const allowed = url.protocol === "https:" || (url.protocol === "http:" && (!claude || ["localhost", "127.0.0.1", "[::1]", "::1"].includes(url.hostname)));
      if (!allowed) return err(422, "invalid_endpoint", claude ? "Use an https:// URL, or http:// on this computer (localhost or loopback)." : "Use an http:// or https:// URL.");
    }
    const requested = Array.isArray(data.credential_aliases) ? (data.credential_aliases as string[]) : [];
    const saved = savedAliases(ctx, instance);
    const missing = requested.find((alias) => !saved.includes(alias));
    if (missing) return err(404, "credential_not_found", `No saved credential is named ${missing}.`, { alias: missing });
    if (saved.some((alias) => !requested.includes(alias))) {
      return err(409, "endpoint_binding_required", "The endpoint changed or the saved credential is not bound to it. Rebind every saved credential before Orbyn uses it.", { endpoint: rawEndpoint === "" ? null : rawEndpoint, required_aliases: saved, provided_aliases: requested });
    }
    const updated: StoredInstance = { ...instance, ...(instance.driver === "claude" ? { base_url: rawEndpoint === "" ? undefined : rawEndpoint } : { server_url: rawEndpoint === "" ? undefined : rawEndpoint }) };
    const list = currentInstances(ctx).map((entry) => (entry.id === id ? updated : entry));
    writePreferences(ctx, null, { provider_instances: list as unknown as JsonValue[] });
    return { status: 200, body: issueBinding(ctx, state, updated) };
  }
  if (method === "POST" && tail.length === 1 && tail[0] === "rebind") {
    const row = scopedPreferences(ctx, {}, ["provider_instances"]).rows[0];
    const expected = typeof data.expected_revision === "string" ? data.expected_revision : undefined;
    if (expected !== undefined && expected !== row?.revision) return err(409, "settings_conflict", "Settings changed. Reload before saving.");
    const requested = Array.isArray(data.credential_aliases) ? (data.credential_aliases as string[]) : [];
    const saved = savedAliases(ctx, instance);
    const missing = requested.find((alias) => !saved.includes(alias));
    if (missing) return err(404, "credential_not_found", `No saved credential is named ${missing}.`, { alias: missing });
    if (saved.some((alias) => !requested.includes(alias))) {
      return err(409, "endpoint_binding_required", "The endpoint changed or the saved credential is not bound to it. Rebind every saved credential before Orbyn uses it.", { endpoint: endpointOf(instance), required_aliases: saved, provided_aliases: requested });
    }
    return { status: 200, body: issueBinding(ctx, state, instance) };
  }
  return null;
}

/** Handles the W10 config-ownership and connection-binding routes for the dev mock and tests. */
export function handleProviderWorkspaceStateRoutes(ctx: MockContext, method: string, seg: string[], _query: URLSearchParams, data: Record<string, unknown>): MockResponse | null {
  // `/api/engines/antigravity/config` is Antigravity's own setup route (PUT), not provider profile ownership.
  if (seg[1] === "engines" && seg[2] !== "antigravity") return handleConfig(ctx, method, seg, data);
  if (seg[1] === "settings" && seg[2] === "provider-instances") return handleConnections(ctx, method, seg, data);
  return null;
}
