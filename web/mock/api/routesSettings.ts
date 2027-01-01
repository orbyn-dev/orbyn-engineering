import type { JsonValue, Project, ScheduledTask, ServerSettings, ShellStatus } from "../../src/api/types.ts";
import type { KeybindingReset } from "../../src/generated/KeybindingReset.ts";
import type { KeybindingRule } from "../../src/generated/KeybindingRule.ts";
import type { ProjectScopesQuery } from "../../src/generated/ProjectScopesQuery.ts";
import type { ScopedPreferencesChange } from "../../src/generated/ScopedPreferencesChange.ts";
import type { TextGeneratorEngine } from "../../src/generated/TextGeneratorEngine.ts";
import type { TextGenerators } from "../../src/generated/TextGenerators.ts";
import * as fixtures from "../fixtures.ts";
import { acpRegistry, historyScan } from "../history.ts";
import { cleanupPreview, cleanupSummary, diagnostics, onlyKinds, storageHygieneReply } from "../maintenance.ts";
import { handleForgeIdentitySettings, handleProjectForgeIdentity } from "./forge/identities.ts";
import type { MockContext } from "./state.ts";
import { err, resolveTextModel, TEXT_GENERATOR_SAMPLES, type MockResponse } from "./types.ts";
import {
  activeRuns, applyAll, applyDisabledEngineEdit, finishStep, groupKeyOf,
  preferenceViews, refusedForProject, scopeCatalog, scopedPreferences,
  setup, updatesBody, workspaceBody, writePreferences,
} from "./workspaceHelpers.ts";

/** Write-only secret key names stored per provider instance; values are never retained or echoed. */
const instanceSecretKeys = new WeakMap<MockContext, Map<string, Set<string>>>();

function instanceSecretsFor(ctx: MockContext, id: string): Set<string> {
  let byInstance = instanceSecretKeys.get(ctx);
  if (!byInstance) {
    byInstance = new Map();
    instanceSecretKeys.set(ctx, byInstance);
  }
  let keys = byInstance.get(id);
  if (!keys) {
    keys = new Set();
    byInstance.set(id, keys);
  }
  return keys;
}

/** Dev-only: seed stored secret key names for a preview scenario. Values are never stored. */
export function seedInstanceSecret(ctx: MockContext, id: string, key: string): void {
  instanceSecretsFor(ctx, id).add(key);
}

/** The saved secret key names for one provider instance, for the binding mock. */
export function instanceSecretKeyNames(ctx: MockContext, id: string): string[] {
  return [...instanceSecretsFor(ctx, id)].sort();
}

const VALID_SECRET_KEY = /^[A-Z_][A-Z0-9_]{0,127}$/;

interface MockAcpAgentState {
  authenticated: boolean;
  secretKeys: Set<string>;
  providers: Map<string, { id: string; name: string; enabled: boolean; configured: boolean }>;
}

/** Write-only auth/provider state per ACP registry agent; secret values are never stored or echoed. */
const acpAgentStates = new WeakMap<MockContext, Map<string, MockAcpAgentState>>();

function acpAgentStateFor(ctx: MockContext, id: string): MockAcpAgentState {
  let byAgent = acpAgentStates.get(ctx);
  if (!byAgent) {
    byAgent = new Map();
    acpAgentStates.set(ctx, byAgent);
  }
  let state = byAgent.get(id);
  if (!state) {
    state = { authenticated: false, secretKeys: new Set(), providers: new Map() };
    byAgent.set(id, state);
  }
  return state;
}

function mockAcpAuthMethods(id: string) {
  const envKey = `${id.toUpperCase().replace(/[^A-Z0-9]+/g, "_")}_API_KEY`;
  return [
    {
      id: "env",
      name: "API key",
      description: "Stored write-only in your OS keychain.",
      kind: "env_var" as const,
      vars: [{ name: envKey, label: `${id} API key`, secret: true, optional: false }],
    },
    {
      id: "oauth",
      name: "Browser sign-in",
      description: "Sign in with your account in a browser window.",
      kind: "agent" as const,
    },
    {
      id: "cli",
      name: "Terminal sign-in",
      description: "Run this command in your terminal.",
      kind: "terminal" as const,
      args: ["auth", "login"],
    },
  ];
}

function mockAcpAuthStatus(id: string, state: MockAcpAgentState) {
  const keys = [...state.secretKeys].sort();
  return {
    agent_id: id,
    methods: mockAcpAuthMethods(id),
    can_logout: state.authenticated || keys.length > 0,
    can_configure_providers: true,
    saved_secret_keys: keys,
  };
}

export function handleSettingsRoutes(
  ctx: MockContext,
  key: string,
  seg: string[],
  query: URLSearchParams,
  body: unknown,
  data: Record<string, unknown>,
): MockResponse | null {
  switch (key) {
      case "GET /api/source-control":
        if (seg[2] === "repository-star") return { status: 200, body: { starred: true } };
        break;
      case "GET /api/updates":
        return { status: 200, body: updatesBody(ctx) };
      case "GET /api/tasks":
        if (seg.length === 4 && seg[3] === "deliveries") return { status: 200, body: fixtures.webhookDeliveries(seg[2] ?? "") };
        if (seg.length === 4 && seg[3] === "runs") return ctx.tasks.some((entry) => entry.id === seg[2]) ? { status: 200, body: fixtures.taskRuns(seg[2] ?? "") } : err(404, "not_found", "Task not found.");
        if (seg.length === 4 && seg[3] === "webhook") return { status: 200, body: { configured: ctx.hooks.has(seg[2] ?? ""), path_prefix: `/hooks/${seg[2]}/` } };
        if (seg.length !== 2) break;
        // Copy on read: callers hold this snapshot until their next reload.
        return { status: 200, body: structuredClone(ctx.tasks) };
      case "PUT /api/tasks": {
        const task = ctx.tasks.find((entry) => entry.id === seg[2]);
        if (!task || seg.length !== 3) return err(404, "not_found", "Task not found.");
        const edit = structuredClone(data) as Partial<ScheduledTask>;
        if (!edit.name?.trim() || !edit.prompt?.trim() || !edit.engine || !edit.project_id || !edit.schedule?.kind) {
          return err(400, "invalid_input", "Check the task and its schedule.");
        }
        // Copy editable fields only. Never store the supplied webhook secret or replace runtime history.
        const webhook = edit.schedule.kind === "webhook";
        Object.assign(task, {
          name: edit.name, prompt: edit.prompt, engine: edit.engine, project_id: edit.project_id,
          thread_id: edit.thread_id ?? null, schedule: edit.schedule,
          signature: webhook ? edit.signature ?? null : null,
          has_secret: webhook && (task.has_secret || Boolean(data.secret)),
          filters: webhook ? edit.filters ?? [] : [], dedupe: webhook ? edit.dedupe ?? null : null,
          max_age_seconds: webhook ? edit.max_age_seconds ?? null : null,
          timestamp_path: webhook ? edit.timestamp_path ?? null : null,
        });
        if (edit.model === undefined) delete task.model; else task.model = edit.model;
        if (edit.permission_mode === undefined) delete task.permission_mode; else task.permission_mode = edit.permission_mode;
        return { status: 200, body: structuredClone(task) };
      }
      case "POST /api/tasks": {
        const task = ctx.tasks.find((entry) => entry.id === seg[2]);
        if (!task) return err(404, "not_found", "Task not found.");
        if (seg[3] === "enabled") {
          task.enabled = data.enabled === true;
          task.next_run_at = task.enabled ? fixtures.iso(600) : null;
          return { status: 200, body: task };
        }
        if (seg[3] === "webhook") {
          const token = `tok${++ctx.idCounter}x9f`;
          ctx.hooks.add(task.id);
          return { status: 200, body: { path: `/hooks/${task.id}/${token}`, token } };
        }
        if (seg[3] === "run") {
          task.last_status = "started";
          task.last_run_at = ctx.now();
          return { status: 202 };
        }
        break;
      }
      case "DELETE /api/tasks":
        ctx.tasks = ctx.tasks.filter((entry) => entry.id !== seg[2]);
        return { status: 204 };
      case "POST /api/updates":
        if (seg[2] === "check") {
          ctx.updates = { ...ctx.updates, checked_at: new Date().toISOString() };
          return { status: 200, body: updatesBody(ctx) };
        }
        if (seg[2] === "apply-all") return applyAll(ctx);
        if (seg[2] === "app") {
          if (ctx.updates.app.release_id !== data.release_id || ctx.updates.app.operation !== data.operation) {
            return err(422, "update_unavailable", "The available update changed. Review the new version before downloading.");
          }
          if (activeRuns(ctx) > 0) return err(409, "runs_active", "Finish or stop active runs first.");
          if (seg[3] === "download" && ctx.updates.app.phase === "available") {
            // The deterministic fake models a verified download; consent never installs.
            ctx.updates = { ...ctx.updates, app: { ...ctx.updates.app, phase: "ready", operation: ctx.updates.app.operation + 1 } };
            return { status: 202 };
          }
          if (seg[3] === "apply" && ctx.updates.app.phase === "ready") {
            finishStep(ctx, "app");
            ctx.updates = { ...ctx.updates, app: { ...ctx.updates.app, phase: "idle" } };
            return { status: 202 };
          }
          return err(422, "update_unavailable", "No update is ready.");
        }
        break;
      case "GET /api/preferences": {
        const rawProjectId = query.get("project_id");
        const projectId = rawProjectId ? (ctx.projects.find((entry) => entry.id === rawProjectId || entry.name === rawProjectId)?.id ?? rawProjectId) : null;
        const scope: ProjectScopesQuery = projectId ? { selection: { kind: "checkout", group_key: groupKeyOf(ctx, projectId), project_id: projectId } } : {};
        if (scopedPreferences(ctx, scope, []).catalog.selection.kind === "unavailable") return err(404, "not_found", "Project not found.");
        const rows = preferenceViews(ctx, scope);
        // The credits setting on, for the read-only merge dialog frame (pr-detail-merge-dialog-credits-readonly-on).
        if (ctx.scenario === "pulls-credits-on") {
          return { status: 200, body: rows.map((view) => (view.key === "remove_agent_credits_on_merge" ? { ...view, value: true } : view)) };
        }
        return { status: 200, body: rows };
      }
      case "PUT /api/preferences": {
        writePreferences(ctx, null, (data.values ?? {}) as Record<string, JsonValue>);
        return { status: 200, body: preferenceViews(ctx, {}) };
      }
      case "GET /api/text-generators": {
        const projectId = query.get("project");
        if (projectId !== null && !ctx.projects.some((project) => project.id === projectId)) return err(404, "not_found", "Project not found.");
        const globalMap = (ctx.preferenceValues.text_generation_models ?? {}) as Record<string, JsonValue>;
        const projectMap = projectId === null ? {} : (ctx.preferenceOverrides[projectId]?.text_generation_models ?? {}) as Record<string, JsonValue>;
        const globalLegacy = ctx.preferenceValues.text_generation_model ?? "";
        const projectLegacy = projectId === null ? globalLegacy : ctx.preferenceOverrides[projectId]?.text_generation_model ?? globalLegacy;
        // Only the engines that are on for the project, as the service lists them.
        const disabled = (ctx.preferenceOverrides[projectId ?? ""]?.disabled_engines ?? ctx.preferenceValues.disabled_engines ?? ctx.preferenceDefaults.disabled_engines) as string[];
        const unsupportedTextGenerators = new Set(["fx", "kiro"]);
        type MockTextGeneratorEngine = TextGeneratorEngine & { supports_one_shot: boolean; supports_writing: boolean };
        const engines: MockTextGeneratorEngine[] = TEXT_GENERATOR_SAMPLES.filter((sample) => !disabled.includes(sample.engine)).map((sample) => {
          const global = resolveTextModel(sample.engine, sample.models, globalMap, globalLegacy);
          const supported = !unsupportedTextGenerators.has(sample.engine);
          return {
            engine: sample.engine, name: sample.name, models: structuredClone(sample.models),
            chosen: global.chosen, resolved: global.resolved, reason: global.reason,
            supports_one_shot: supported, supports_writing: supported,
            ...(projectId === null ? {} : {
              project: (() => {
                const choice = resolveTextModel(sample.engine, sample.models, { ...globalMap, ...projectMap }, projectLegacy);
                return { project_id: projectId, chosen: choice.chosen, own: Object.hasOwn(projectMap, sample.engine), resolved: choice.resolved, reason: choice.reason };
              })(),
            }),
          };
        });
        return { status: 200, body: { engines } satisfies TextGenerators };
      }
      case "PUT /api/projects": {
        if (seg[3] === "forge-identity" && seg.length === 4) {
          return handleProjectForgeIdentity(ctx, "PUT", seg[2] ?? "", query.get("repo_id"), data);
        }
        if (seg[3] !== "preferences") break;
        const projectId = seg[2] ?? "";
        if (!ctx.projects.some((project) => project.id === projectId)) return err(404, "not_found", "Project not found.");
        const values = (data.values ?? {}) as Record<string, JsonValue>;
        const refused = refusedForProject(ctx, Object.keys(values));
        if (refused) return err(400, "invalid_input", `${refused} is not set per project.`);
        writePreferences(ctx, projectId, values);
        return { status: 200, body: preferenceViews(ctx, { selection: { kind: "checkout", group_key: groupKeyOf(ctx, projectId), project_id: projectId } }) };
      }
      case "POST /api/settings":
        if (seg[2] === "project-scopes") return { status: 200, body: scopeCatalog(ctx, data as ProjectScopesQuery) };
        if (seg[2] === "projects" && seg[3] === "icon") {
          const expected = (data.expected_revisions ?? {}) as Record<string, string>;
          const ids = Object.keys(expected);
          for (const id of ids) {
            const project = ctx.projects.find((entry) => entry.id === id);
            if (!project) return err(404, "not_found", "Project not found.");
            if ((project.metadata_revision ?? "1") !== expected[id]) return err(409, "settings_conflict", "The project list changed. Read it again.");
          }
          const icon = (data.icon ?? null) as Project["project_icon"];
          ctx.projects = ctx.projects.map((project) => ids.includes(project.id)
            ? { ...project, project_icon: icon, metadata_revision: String(Number(project.metadata_revision ?? "1") + 1) }
            : project);
          return { status: 200, body: ctx.projects.filter((project) => ids.includes(project.id)) };
        }
        if (seg[2] === "preferences" && seg[3] === "query") {
          if (!data.scope) return err(400, "invalid_input", "Choose a settings scope.");
          const result = scopedPreferences(ctx, data.scope as ProjectScopesQuery, (data.keys ?? []) as string[]);
          return result.catalog.selection.kind === "unavailable"
            ? err(409, "settings_scope_unavailable", "Choose an available scope.")
            : { status: 200, body: result };
        }
        if (seg[2] === "reset-app") {
          if ((data as { confirm?: string }).confirm !== "RESET") {
            return err(400, "invalid_input", "Type RESET to confirm erasing local app data.");
          }
          ctx.projects = [];
          ctx.threads = [];
          ctx.approvals = [];
          ctx.logs = {};
          ctx.queued = [];
          ctx.settings = fixtures.serverSettings();
          return { status: 200, body: { reset: true, preserved_repos: false } };
        }
        break;
      case "GET /api/history": {
        // As the service reads them: a session whose folder was added since sits under that project (importable once it is trusted), and an imported one names its thread.
        const scan = historyScan(Date.now());
        return { status: 200, body: { ...scan, sessions: scan.sessions.map((session) => {
          const project = session.project_id === null ? ctx.projects.find((entry) => entry.path === session.cwd) : undefined;
          const placed = project ? { ...session, project_id: project.id, importable: project.trusted } : session;
          return { ...placed, thread_id: ctx.importedHistory.get(`${session.engine}:${session.session_id}`) ?? null };
        }) } };
      }
      case "POST /api/history": {
        const thread_id = ctx.nextId("t");
        ctx.importedHistory.set(`${String(data.engine)}:${String(data.session_id)}`, thread_id);
        return { status: 200, body: { thread_id, imported: true } };
      }
      case "GET /api/acp": {
        if (seg[2] === "registry" && seg[3] && seg.length === 5) {
          const entry = acpRegistry.find((item) => item.id === seg[3]);
          if (!entry) return err(404, "not_found", "That agent is not in the registry.");
          const state = acpAgentStateFor(ctx, entry.id);
          if (seg[4] === "auth") return { status: 200, body: mockAcpAuthStatus(entry.id, state) };
          if (seg[4] === "providers") return { status: 200, body: { providers: [...state.providers.values()] } };
          break;
        }
        return { status: 200, body: acpRegistry };
      }
      // Installing, updating, authenticating, or configuring providers for a registry agent.
      case "POST /api/acp": {
        const entry = seg[2] === "registry" ? acpRegistry.find((item) => item.id === seg[3]) : undefined;
        if (!entry) return err(404, "not_found", "That agent is not in the registry.");
        if (seg.length === 4) return { status: 204 };
        const state = acpAgentStateFor(ctx, entry.id);
        if (seg[4] === "update" && seg.length === 5) {
          return {
            status: 200,
            body: {
              id: entry.engine ?? `acp-${entry.id}`,
              name: entry.name,
              tier: "acp",
              target: entry.id,
              args: ["--acp"],
            },
          };
        }
        if (seg[4] === "auth" && seg[5] === "login" && seg.length === 6) {
          const loginType = data.type;
          if (loginType === "env_var") {
            const vars = data.vars;
            if (!vars || typeof vars !== "object" || Array.isArray(vars)) {
              return err(400, "invalid_input", "Provide environment variable values.");
            }
            for (const [secretKey, secretVal] of Object.entries(vars as Record<string, unknown>)) {
              if (!VALID_SECRET_KEY.test(secretKey)) return err(400, "invalid_key", "Invalid environment variable name.");
              if (typeof secretVal !== "string" || !secretVal || secretVal.includes("\0")) {
                return err(400, "invalid_value", "The secret value is empty, too long, or contains a NUL byte.");
              }
              state.secretKeys.add(secretKey);
            }
            const keys = [...state.secretKeys].sort();
            state.authenticated = keys.length > 0;
            return { status: 200, body: { agent_id: entry.id, status: "saved", saved_secret_keys: keys } };
          }
          if (loginType === "agent") {
            if (typeof data.method_id !== "string" || !data.method_id.trim()) {
              return err(400, "invalid_input", "Choose an authentication method.");
            }
            state.authenticated = true;
            return {
              status: 200,
              body: {
                agent_id: entry.id,
                status: "url_required",
                auth_url: `https://auth.example.test/acp/${encodeURIComponent(entry.id)}`,
                saved_secret_keys: [...state.secretKeys].sort(),
              },
            };
          }
          if (loginType === "terminal") {
            return {
              status: 200,
              body: {
                agent_id: entry.id,
                status: "terminal_command",
                command: entry.id,
                args: ["auth", "login"],
              },
            };
          }
          return err(400, "invalid_input", "Unsupported auth login type.");
        }
        if (seg[4] === "auth" && seg[5] === "logout" && seg.length === 6) {
          const cleared_keys = [...state.secretKeys].sort();
          state.secretKeys.clear();
          state.authenticated = false;
          return { status: 200, body: { agent_id: entry.id, logged_out: true, cleared_keys } };
        }
        if (seg[4] === "providers" && seg[5] === "set" && seg.length === 6) {
          const providerId = typeof data.provider_id === "string" ? data.provider_id.trim() : "";
          if (!providerId) return err(400, "invalid_input", "Choose a provider.");
          state.providers.set(providerId, { id: providerId, name: providerId, enabled: true, configured: true });
          return { status: 200, body: { providers: [...state.providers.values()] } };
        }
        if (seg[4] === "providers" && seg[5] === "disable" && seg.length === 6) {
          const providerId = typeof data.provider_id === "string" ? data.provider_id.trim() : "";
          if (!providerId) return err(400, "invalid_input", "Choose a provider.");
          const existing = state.providers.get(providerId);
          state.providers.set(providerId, { id: providerId, name: existing?.name ?? providerId, enabled: false, configured: existing?.configured ?? false });
          return { status: 200, body: { providers: [...state.providers.values()] } };
        }
        break;
      }
      case "GET /api/diagnostics":
        if (seg[2] === "storage-hygiene" && seg.length === 3) return storageHygieneReply(query.get("retention_days") ?? "30", true);
        return { status: 200, body: seg[2] === "trace" ? ctx.recentRequests : { ...diagnostics(Date.now()), ...ctx.diagnosticsPatch } };
      case "POST /api/diagnostics":
        if (seg[2] === "storage-hygiene" && seg[3] === "prune" && seg.length === 4) return storageHygieneReply(data.retention_days ?? 0, Boolean(data.dry_run));
        return seg[2] === "otlp" ? { status: 200, body: { ok: true, status: 200, message: null } } : { status: 204 };
      // No desktop app is attached to this service.
      case "GET /api/shell":
        return { status: 200, body: { attached: false, windows: 0, facts: { cli: null, permissions: [] }, background: { paused: false, rule: null, profile: "balanced" } } satisfies ShellStatus };
      case "GET /api/storage":
        if (seg[2] === "cleanup" && seg[3] === "preview") return { status: 200, body: onlyKinds(ctx.cleanupPreviewOverride ?? cleanupSummary(), query.get("kinds")?.split(",") ?? null) };
        return { status: 200, body: null };
      case "POST /api/storage":
        {
          // Like the service: a `kinds` list, in the body or the query, limits what the run touches; none means every kind.
          const kinds = Array.isArray(data.kinds) ? data.kinds.map(String) : query.get("kinds")?.split(",") ?? null;
          const report = cleanupPreview(Date.now());
          // Configured entries stand in for the default ones, and the kind limit applies to either.
          const dryRun = query.get("dry_run") === "true";
          const source = ctx.cleanupRunEntries && !dryRun ? ctx.cleanupRunEntries : report.entries;
          const entries = kinds ? source.filter((entry) => kinds.includes(entry.kind)) : source;
          if (ctx.cleanupRunEntries && !dryRun) return { status: 200, body: { ...report, dry_run: false, entries } };
          const kept = { ...report, entries };
          return { status: 200, body: query.get("dry_run") === "true" ? kept : { ...kept, dry_run: false } };
        }
      case "GET /api/settings": {
        const forgeReply = handleForgeIdentitySettings(ctx, "GET", seg, data);
        if (forgeReply) return forgeReply;
        if (seg[2] === "provider-instances" && seg[3] && seg[4] === "secrets" && seg.length === 5) {
          return { status: 200, body: { available: true, keys: [...instanceSecretsFor(ctx, seg[3])].sort() } };
        }
        return { status: 200, body: ctx.settings };
      }
      // Where a kept attachment came from (docs/snapshots.md): the service answers for a Local image route.
      case "PUT /api/attachments":
        if (seg[3] !== "source") break;
        return { status: 204 };
      // The editor's save: it writes only over the revision it started from, as the service does.
      case "PUT /api/threads": {
        if (seg[3] !== "files" || seg[4] !== "content") break;
        const { path, content, base_revision } = body as { path: string; content: string; base_revision: string | null };
        const key = `${seg[2]}:${path}`;
        const current = ctx.savedFiles.get(key)?.revision ?? `mock-${seg[2]}-${path}`;
        if (base_revision !== current) return err(409, "file_conflict", "The file changed on disk.", { revision: current });
        const revision = `mock-${(ctx.savedFiles.get(key)?.count ?? 0) + 1}`;
        ctx.savedFiles.set(key, { content, revision, count: (ctx.savedFiles.get(key)?.count ?? 0) + 1 });
        return { status: 200, body: { path, content, revision, size: content.length, binary: false, truncated: false } };
      }
      case "PUT /api/settings": {
        const forgeReply = handleForgeIdentitySettings(ctx, "PUT", seg, data);
        if (forgeReply) return forgeReply;
        if (seg[2] === "provider-instances" && seg[3] && seg[4] === "secrets" && seg[5] && seg.length === 6) {
          const secretKey = seg[5];
          if (!VALID_SECRET_KEY.test(secretKey)) return err(400, "invalid_key", "Invalid environment variable name.");
          const value = typeof data.value === "string" ? data.value : "";
          if (!value || value.includes("\0")) return err(400, "invalid_value", "The secret value is empty, too long, or contains a NUL byte.");
          const keys = instanceSecretsFor(ctx, seg[3]);
          keys.add(secretKey);
          return { status: 200, body: { available: true, keys: [...keys].sort() } };
        }
        if (seg[2] === "preferences") {
          const change = data as unknown as ScopedPreferencesChange;
          const before = scopedPreferences(ctx, change.scope, Object.keys(change.edits));
          if (before.catalog.selection.kind === "unavailable") return err(409, "settings_scope_unavailable", "Choose an available scope.");
          if (change.membership_version !== before.catalog.version || before.rows.some((row) => change.if_match[row.key] !== row.revision)) {
            return err(409, "settings_conflict", "Settings changed. Reload before saving.");
          }
          // A project scope stores only the keys the service allows per project; the environment scope stores any.
          if (before.catalog.selection.kind !== "all_projects") {
            const refused = refusedForProject(ctx, Object.keys(change.edits));
            if (refused) return err(400, "invalid_input", `${refused} is not set per project.`);
          }
          for (const row of before.rows) {
            const edit = change.edits[row.key];
            if (!edit) continue;
            const targets = before.catalog.selection.kind === "all_projects" ? [null] : row.members.map((member) => member.project_id);
            if (edit.op === "reset_overrides") {
              for (const id of edit.project_ids) delete ctx.preferenceOverrides[id]?.[row.key];
            } else if (edit.op === "set_disabled_engine") {
              const failure = applyDisabledEngineEdit(ctx, row, edit, targets);
              if (failure) return failure;
            } else for (const id of targets) {
              const values = id === null ? ctx.preferenceValues : (ctx.preferenceOverrides[id] ??= {});
              // The service merges a retention rule into the stored object; it replaces nothing else.
              if (edit.op === "set" && row.key === "storage_cleanup" && typeof edit.value === "object" && edit.value !== null && !Array.isArray(edit.value)) {
                const kept = values[row.key];
                values[row.key] = { ...(kept !== null && typeof kept === "object" && !Array.isArray(kept) ? kept : {}), ...edit.value };
              } else if (edit.op === "set" && row.key === "worktree_cleanup" && typeof edit.value === "object" && edit.value !== null && !Array.isArray(edit.value)) {
                // The service merges the patch into the value in force, and merges its rules one by one.
                const kept = values[row.key] ?? row.environment.value;
                const base = kept !== null && typeof kept === "object" && !Array.isArray(kept) ? kept : {};
                const rules = (value: unknown) => (value !== null && typeof value === "object" && !Array.isArray(value) ? value : {});
                values[row.key] = { ...base, ...edit.value, ...(edit.value.rules === undefined ? {} : { rules: { ...rules(base.rules), ...rules(edit.value.rules) } }) };
              } else if (edit.op === "set") values[row.key] = edit.value;
              else delete values[row.key];
            }
          }
          return { status: 200, body: scopedPreferences(ctx, change.scope, Object.keys(change.edits)) };
        }
        ctx.settings = data as ServerSettings;
        return { status: 200, body: ctx.settings };
      }
      case "DELETE /api/settings": {
        const forgeReply = handleForgeIdentitySettings(ctx, "DELETE", seg, data);
        if (forgeReply) return forgeReply;
        if (seg[2] === "provider-instances" && seg[3] && seg[4] === "secrets" && seg[5] && seg.length === 6) {
          const keys = instanceSecretsFor(ctx, seg[3]);
          keys.delete(seg[5]);
          return { status: 200, body: { available: true, keys: [...keys].sort() } };
        }
        break;
      }
      case "GET /api/workspace":
        return { status: 200, body: workspaceBody(ctx) };
      case "POST /api/workspace":
        if (seg[2] === "setup") return setup(ctx);
        if (seg[2] === "update") {
          if (ctx.managed.library?.dirty) return err(409, "library_dirty", "The library has local changes.");
          if (activeRuns(ctx) > 0) return err(409, "runs_active", "Runs are active.");
          const list = ctx.updates.library.incoming;
          if (data.apply === true) finishStep(ctx, "library");
          return {
            status: 200,
            body: {
              applied: data.apply === true,
              previous_revision: ctx.managed.library?.previous_revision ?? null,
              revision: ctx.managed.library?.revision ?? "",
              incoming: list,
            },
          };
        }
        if (seg[2] === "rollback" && ctx.managed.library?.previous_revision) {
          const revision = ctx.managed.library.previous_revision;
          ctx.managed = { ...ctx.managed, library: { ...ctx.managed.library, revision, previous_revision: null } };
          return { status: 200, body: { applied: true, previous_revision: null, revision, incoming: [] } };
        }
        break;
      case "DELETE /api/projects": {
        if (seg[3] === "security-reviews") break;
        const project = ctx.projects.find((entry) => entry.id === seg[2]);
        if (!project) return err(404, "not_found", "Project not found.");
        if (ctx.threads.some((thread) => thread.project_id === project.id && thread.active_run)) {
          return err(409, "thread_busy", "One of this project's threads is running.");
        }
        const row = workspaceBody(ctx).targets.find((target) => target.project_id === project.id);
        const deleteFiles = query.get("delete_files") === "true";
        if (deleteFiles && !project.managed) return err(400, "invalid_input", "This folder can only be removed from the list.");
        if (deleteFiles && row?.dirty && query.get("confirm") !== "true") {
          return err(409, "project_has_work", "This checkout has uncommitted changes.");
        }
        ctx.projects = ctx.projects.filter((entry) => entry.id !== project.id);
        ctx.threads = ctx.threads.filter((thread) => thread.project_id !== project.id);
        return { status: 200, body: { files_removed: deleteFiles, kept_path: deleteFiles ? null : project.path } };
      }
      case "GET /api/browser-profiles":
        // The default mock has no stored profiles yet; `browser-profiles` seeds rows and
        // `browser-profiles-empty` deliberately empties them. The page must load without a 404.
        return { status: 200, body: ctx.browserProfiles };
      case "POST /api/browser-profiles": {
        // `/api/browser-profiles/<id>/clear` is answered below.
        if (seg[2]) break;
        const name = typeof data.name === "string" ? data.name.trim() : "";
        if (!name) return err(400, "invalid_input", "A profile needs a name.");
        const made = { id: `bp-${++ctx.idCounter}`, name, in_use: false };
        ctx.browserProfiles = [...ctx.browserProfiles, made];
        return { status: 200, body: made };
      }
      case "GET /api/keybindings":
        return { status: 200, body: ctx.keybindingsMock.get() };
      case "POST /api/keybindings":
        if (seg[2] === "reset") return ctx.keybindingsMock.reset(data as unknown as KeybindingReset);
        return ctx.keybindingsMock.save(data as unknown as KeybindingRule);
      case "GET /api/engine-host":
        return { status: 200, body: ctx.engineHostMock.list() };
      case "POST /api/engine-host":
        if (seg[2] && (seg[3] === "stop" || seg[3] === "restart") && !seg[4]) {
          return ctx.engineHostMock.control(seg[2], seg[3]);
        }
        break;
      case "GET /api/info":
        return { status: 200, body: { ...fixtures.info, ...(ctx.scenario.startsWith("platform-") ? { platform: ctx.scenario.slice("platform-".length) } : {}), ...ctx.infoPatch, remote: ctx.scenario === "remote", ...(ctx.scenario === "crew" || ctx.scenario.startsWith("crew-") ? { crew_preview: true } : {}) } };
      case "POST /auth/session":
        if (data.key === "orbyn-demo-key") {
          ctx.signedIn = true;
          return { status: 204 };
        }
        return err(401, "invalid_key", "That access key isn't valid.");
    default:
      return null;
  }
  return null;
}
