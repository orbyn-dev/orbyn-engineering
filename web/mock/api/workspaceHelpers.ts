import type { ApplyAllResult, JsonValue, Project, UpdateStatus, WorkspaceStatus } from "../../src/api/types.ts";
import type { EarlierMessage } from "../../src/generated/EarlierMessage.ts";
import type { EarlierPage } from "../../src/generated/EarlierPage.ts";
import type { ThreadFamily } from "../../src/generated/ThreadFamily.ts";
import type { Thread } from "../../src/generated/Thread.ts";
import type { PreferenceEdit } from "../../src/generated/PreferenceEdit.ts";
import type { ProjectScopeCatalog } from "../../src/generated/ProjectScopeCatalog.ts";
import type { ProjectScopesQuery } from "../../src/generated/ProjectScopesQuery.ts";
import type { ScopedPreferenceRow } from "../../src/generated/ScopedPreferenceRow.ts";
import type { ScopedPreferencesResult } from "../../src/generated/ScopedPreferencesResult.ts";
import * as fixtures from "../fixtures.ts";
import { projectPreferenceKeys } from "../preferenceCatalog.ts";
import type { MockContext } from "./state.ts";
import { err, type MockResponse } from "./types.ts";

  /** Project rows follow the live list; everything else is the fixture state. */
export const workspaceBody = (ctx: MockContext): WorkspaceStatus => {
    const rows = fixtures.workspaceStatus(ctx.projects).targets;
    return {
      ...ctx.managed,
      targets: ctx.managed.configured ? rows : [],
    };
  };

export function setup(ctx: MockContext): MockResponse {
    if (ctx.failNextSetup) {
      ctx.failNextSetup = false;
      return err(502, "clone_failed", "The library remote couldn't be reached.");
    }
    ctx.managed = fixtures.workspaceStatus(ctx.projects);
    return { status: 200, body: workspaceBody(ctx) };
  }

export const activeRuns = (ctx: MockContext) => ctx.threads.filter((t) => t.active_run).length;

/** Returns the checkout's branch list, honoring a thread's worktree branch and base when attached. */
export function threadBranches(ctx: MockContext, threadId: string) {
  const wt = ctx.threads.find((t) => t.id === threadId)?.worktree;
  if (wt?.branch && wt.branch !== wt.base) {
    return [
      { name: wt.branch, current: true, remote: false },
      { name: wt.base || "main", current: false, remote: false },
    ];
  }
  return [{ name: wt?.branch || "main", current: true, remote: false }];
}

  /** The server sends the reason; the client only shows it. */
export const updatesBody = (ctx: MockContext): UpdateStatus => {
    const runs = activeRuns(ctx);
    const dirty = ctx.managed.library?.dirty ?? false;
    const runsReason = runs > 0 ? (runs === 1 ? "1 run is active." : `${runs} runs are active.`) : null;
    const libraryReason = dirty ? "The library has local changes." : runsReason;
    return {
      ...ctx.updates,
      engines: ctx.updates.engines.map((engine) => ({ ...engine, blocked_reason: runsReason })),
      library: { ...ctx.updates.library, dirty, can_apply: libraryReason === null, blocked_reason: libraryReason },
      app: {
        ...ctx.updates.app,
        ...(ctx.settings.update_track ? { track: ctx.settings.update_track } : {}),
        // The desktop app says it in the service's words (operations/updates.rs); the other modes keep the count.
        blocked_reason: ctx.updates.app.mode === "server" ? ctx.updates.app.blocked_reason
          : ctx.updates.app.mode === "desktop" ? (ctx.updates.app.unconfigured ? ctx.updates.app.blocked_reason : runs > 0 ? "Finish or stop active runs first." : ctx.updates.app.blocked_reason) : runsReason,
      },
    };
  };

export function finishStep(ctx: MockContext, target: string) {
    if (target.startsWith("engine:")) {
      ctx.updates = {
        ...ctx.updates,
        engines: ctx.updates.engines.map((engine) =>
          `engine:${engine.id}` === target ? { ...engine, current: engine.latest } : engine,
        ),
      };
      const engine = ctx.engines.find((e) => `engine:${e.id}` === target);
      if (engine) engine.version = engine.latest;
    } else if (target === "library") {
      ctx.updates = {
        ...ctx.updates,
        library: { ...ctx.updates.library, current: ctx.updates.library.latest, behind: 0, incoming: [] },
      };
      if (ctx.managed.library) {
        ctx.managed = {
          ...ctx.managed,
          library: {
            ...ctx.managed.library,
            previous_revision: ctx.managed.library.revision,
            revision: ctx.updates.library.latest ?? ctx.managed.library.revision,
            behind: 0,
          },
        };
      }
    } else if (target === "app") {
      ctx.updates = { ...ctx.updates, app: { ...ctx.updates.app, current: ctx.updates.app.latest ?? ctx.updates.app.current } };
    }
  }

export function applyAll(ctx: MockContext): MockResponse {
    if (activeRuns(ctx) > 0) return err(409, "runs_active", "Runs are active.");
    const targets = [
      ...ctx.updates.engines
        .filter((e) => e.can_apply && e.latest !== e.current)
        .map((e) => `engine:${e.id}`),
      ...(ctx.updates.library.behind > 0 ? ["library"] : []),
      ...(ctx.updates.app.can_apply && ctx.updates.app.latest !== ctx.updates.app.current ? ["app"] : []),
    ];
    const result: ApplyAllResult = { steps: [] };
    for (const target of targets) {
      if (ctx.failStep === target) {
        ctx.failStep = null;
        result.steps.push({ target, ok: false, message: "The installer exited with status 1." });
        break;
      }
      finishStep(ctx, target);
      result.steps.push({ target, ok: true, message: null });
    }
    return { status: 200, body: result };
  }

  /** The repository a checkout belongs to; every other project is its own group. */
export const repositoryOf = (ctx: MockContext, project: Project) => (ctx.scenario === "settings-checkouts" && project.id.startsWith("p-app") ? "orbyn-engineering-app" : null);
  /** The catalog key of the group a project is in (`repo:` for checkouts of one repository, `mock:` for a project of its own). */
export const groupKeyOf = (ctx: MockContext, projectId: string) => {
    const project = ctx.projects.find((entry) => entry.id === projectId);
    const repository = project ? repositoryOf(ctx, project) : null;
    return repository ? `repo:${repository}` : `mock:${projectId}`;
  };

export function scopeCatalog(ctx: MockContext, scope: ProjectScopesQuery): ProjectScopeCatalog {
    const member = (project: Project) => ({
      project_id: project.id, physical_key: `mock-physical:${project.id}`, name: project.name, path: project.path,
      project_icon: project.project_icon ?? null, metadata_revision: project.metadata_revision ?? "1",
      repository_key: repositoryOf(ctx, project), repository_label: repositoryOf(ctx, project), repository_relative_path: "",
      grouping_mode: repositoryOf(ctx, project) ? "repository" as const : "separate" as const,
      metadata_complete: true, unavailable: null,
    });
    const listed = ctx.projects.filter((project) => !project.scratch && project.path !== ctx.managed.library?.path);
    // Checkouts of one repository are one group; so are the projects a test asked to be grouped (`groupProjects`).
    const asked = new Set(ctx.groupedProjects);
    const togetherAll = listed.filter((project) => asked.has(project.id));
    // A group that lost members down to one is that project's own group again.
    const together = togetherAll.length > 1 ? togetherAll : [];
    const grouped = new Map<string, Project[]>();
    for (const project of listed.filter((entry) => !together.includes(entry))) {
      const repository = repositoryOf(ctx, project);
      const key = repository ? `repo:${repository}` : `mock:${project.id}`;
      grouped.set(key, [...(grouped.get(key) ?? []), project]);
    }
    const groups = [
      ...[...grouped].map(([key, members]) => ({ key, label: repositoryOf(ctx, members[0]!) ?? members[0]!.name, members: members.map(member) })),
      ...(together.length > 1 ? [{ key: `mock:group:${together.map((project) => project.id).join("+")}`, label: together[0]?.name ?? "", members: together.map(member) }] : []),
    ];
    const selection = scope.selection;
    const selected = selection && selection.kind !== "all_projects" ? groups.find((group) => group.key === selection.group_key) : undefined;
    const resolved: ProjectScopeCatalog["selection"] = !selection || selection.kind === "all_projects" ? { kind: "all_projects" }
      : !selected ? { kind: "unavailable", reason: "project_missing" }
      : selection.kind === "checkout" ? selected.members.some((member) => member.project_id === selection.project_id)
        ? selection : { kind: "unavailable", reason: "checkout_missing" }
      : { kind: "project_group", group_key: selected.key, project_ids: selected.members.map((member) => member.project_id) };
    return { version: JSON.stringify(groups), groups, metadata_complete: true, selection: resolved };
  }

export function scopedPreferences(ctx: MockContext, scope: ProjectScopesQuery, keys: string[]): ScopedPreferencesResult {
    const catalog = scopeCatalog(ctx, scope);
    const selected = catalog.selection;
    const ids = selected.kind === "project_group" ? selected.project_ids : selected.kind === "checkout" ? [selected.project_id] : [];
    return { catalog, rows: keys.filter((key) => Object.hasOwn(ctx.preferenceDefaults, key)).map((key) => {
      const fallback = ctx.preferenceDefaults[key] ?? null;
      const envSet = Object.hasOwn(ctx.preferenceValues, key);
      const environment = { key, value: envSet ? (ctx.preferenceValues[key] ?? null) : fallback, default: fallback,
        source: envSet ? "global" : "default", project_scoped: projectPreferenceKeys.has(key) };
      const members = ids.map((id) => {
        const overrideSet = Object.hasOwn(ctx.preferenceOverrides[id] ?? {}, key);
        return { project_id: id, name: ctx.projects.find((project) => project.id === id)?.name ?? id,
          view: { ...environment, value: overrideSet ? (ctx.preferenceOverrides[id]?.[key] ?? null) : environment.value,
            source: overrideSet ? "project" : environment.source } };
      });
      const rawValue = members.length > 0 ? members[0]!.view.value : environment.value;
      const mixed = members.some((member) => JSON.stringify(member.view.value) !== JSON.stringify(rawValue));
      return { key, value: mixed ? null : rawValue, mixed,
        default: fallback, project_scoped: projectPreferenceKeys.has(key), revision: JSON.stringify([environment, members]), environment, members,
        overrides: ctx.projects.filter((project) => Object.hasOwn(ctx.preferenceOverrides[project.id] ?? {}, key)).map((project) => ({
          project_id: project.id, name: project.name, value: ctx.preferenceOverrides[project.id]?.[key] ?? null,
        })) };
    }) };
  }

  /** The legacy preference view list, as GET /api/preferences and the two write routes answer it. */
export function preferenceViews(ctx: MockContext, scope: ProjectScopesQuery) {
    return scopedPreferences(ctx, scope, Object.keys(ctx.preferenceDefaults)).rows.map((row) => row.members[0]?.view ?? row.environment);
  }

  /** The first key in `keys` the service will not store for a project, or null: preferences.rs `set_preferences`
   * refuses a key whose definition is not project-scoped with "{key} is not set per project." */
export function refusedForProject(ctx: MockContext, keys: string[]): string | null {
    return keys.find((key) => Object.hasOwn(ctx.preferenceDefaults, key) && !projectPreferenceKeys.has(key)) ?? null;
  }

  /** The direct preferences routes merge a top-level object key (the text generator map) and replace the rest. */
export function writePreferences(ctx: MockContext, projectId: string | null, values: Record<string, JsonValue>) {
    const target = projectId === null ? ctx.preferenceValues : (ctx.preferenceOverrides[projectId] ??= {});
    for (const [key, value] of Object.entries(values)) {
      if (value === null) {
        delete target[key];
        continue;
      }
      const kept = target[key];
      target[key] = typeof value === "object" && !Array.isArray(value) && kept !== null && typeof kept === "object" && !Array.isArray(kept)
        ? { ...kept, ...value } : value;
    }
  }

/** Return the same parent-first tree from any member of the family. */
export function threadFamily(ctx: MockContext, thread: Thread): ThreadFamily {
  let root = thread;
  const seen = new Set<string>();
  while (root.lifecycle?.parent_thread_id && !seen.has(root.id)) {
    seen.add(root.id);
    const parent = ctx.threads.find((t) => t.id === root.lifecycle?.parent_thread_id);
    if (!parent) break;
    root = parent;
  }
  const threads = [root];
  for (const current of threads) {
    threads.push(...ctx.threads.filter((t) => t.lifecycle?.parent_thread_id === current.id && !threads.includes(t)));
  }
  return { thread_id: thread.id, root_thread_id: root.id, threads };
}

const PROVIDER_SOURCES = new Map<string, string>([
  ["claude", "Claude Code"],
  ["codex", "Codex"],
  ["pi", "Pi"],
]);

const PROVIDER_EARLIER_LATEST: EarlierMessage[] = [
  { role: "user", text: "The logout page redirects back to itself in a loop." },
  { role: "tool", text: "Read 3 files" },
  {
    role: "assistant",
    text: "The cookie is cleared after the redirect has already fired, so the next request still looks signed in. I would clear it first.",
  },
  { role: "user", text: "Do that, then check the sign-in page does the same." },
  { role: "tool", text: "Edited auth/logout.ts +4 −1" },
];

const PROVIDER_EARLIER_OLDER: EarlierMessage[] = [
  { role: "user", text: "Earlier still: the first report of the loop." },
];

/** Mirrors core `earlier_messages`: transcripts and non-imported threads answer 404 `not_imported`; provider imports paginate. */
export function earlierMessages(thread: Thread, before: string | null): MockResponse {
  const source = PROVIDER_SOURCES.get(thread.engine);
  if (thread.source != null || !thread.imported_at || !source) {
    return err(404, "not_imported", "This thread was not imported from an agent's history.");
  }
  if (before !== null && before !== "cursor-1") {
    return err(422, "bad_cursor", "The earlier-messages cursor is not one Orbyn wrote.");
  }
  const older = before === "cursor-1";
  const page: EarlierPage = {
    source,
    total: PROVIDER_EARLIER_LATEST.length + PROVIDER_EARLIER_OLDER.length,
    imported_at: thread.imported_at,
    next_before: older ? null : "cursor-1",
    messages: (older ? PROVIDER_EARLIER_OLDER : PROVIDER_EARLIER_LATEST).map((message) => ({ ...message })),
  };
  return { status: 200, body: page };
}

export function applyDisabledEngineEdit(ctx: MockContext, row: ScopedPreferenceRow, edit: Extract<PreferenceEdit, { op: "set_disabled_engine" }>, targets: (string | null)[]): MockResponse | null {
  if (row.key !== "disabled_engines" || typeof edit.engine !== "string" || typeof edit.disabled !== "boolean" || edit.engine.trim() === "" || edit.engine.trim() !== edit.engine || edit.engine.length > 128) {
    return err(400, "invalid_input", "Choose a valid provider to enable or disable.");
  }
  for (const id of targets) {
    const values = id === null ? ctx.preferenceValues : (ctx.preferenceOverrides[id] ??= {});
    const cur = id === null ? row.environment.value : row.members.find((m) => m.project_id === id)?.view.value ?? row.environment.value;
    const list = Array.isArray(cur) ? cur.filter((entry): entry is string => typeof entry === "string") : [];
    values[row.key] = edit.disabled ? (list.includes(edit.engine) ? list : [...list, edit.engine]) : list.filter((entry) => entry !== edit.engine);
  }
  return null;
}
