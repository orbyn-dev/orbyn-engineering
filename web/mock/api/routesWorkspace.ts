import type { ProjectFileView, PullDetailsResponse, UpdateThread, UsageReport, UsageRequestPage } from "../../src/api/types.ts";
import type { ModelInfo } from "../../src/generated/ModelInfo.ts";
import type { AntigravityAuthMethod } from "../../src/features/settings/providers/antigravity/antigravityApi.ts";
import * as fixtures from "../fixtures.ts";
import { usageAgentPage } from "../fixtures/usageAgents.ts";
import { usageScenarioReport, usageScenarioRequestPage } from "../fixtures/usageScenarios.ts";
import { multiRepoRepos, multiRepoTaskFolder, projectReposView } from "../multiRepo.ts";
import { providerList } from "../providers.ts";
import { providerMatrix, providerReadiness } from "../providers/providerWorkspace.ts";
import { noteSetupProbe } from "../providers/workspaceSetup.ts";
import { handleOrgBillingRoute } from "../orgBilling/handler.ts";
import { handleProjectForgeIdentity, mockForgesResponse } from "./forge/identities.ts";
import { handleSecurityReviewRoute } from "./security/reviews.ts";
import type { MockContext } from "./state.ts";
import { err, INSTALLABLE_PROVIDERS, type MockResponse } from "./types.ts";
import { earlierMessages, threadBranches, threadFamily } from "./workspaceHelpers.ts";
import { capabilityMatrix, readinessFor } from "./readiness.ts";
// Round-23 model favourites: service-owned preference keyed by connection id (base engine or account instance).
const FAVORITES_KEY = "provider_model_favorites";
const MAX_FAVORITES = 100;
const MAX_INPUT_FAVORITES = 1000;
const MAX_FAVORITE_CHARS = 200;

function favoritesMap(ctx: MockContext): Record<string, string[]> {
  const raw = ctx.preferenceValues[FAVORITES_KEY];
  if (!raw || typeof raw !== "object" || Array.isArray(raw)) return {};
  const out: Record<string, string[]> = {};
  for (const [connection, ids] of Object.entries(raw as Record<string, unknown>)) {
    if (Array.isArray(ids)) out[connection] = ids.filter((id): id is string => typeof id === "string");
  }
  return out;
}
const favoritesFor = (ctx: MockContext, connection: string): string[] => favoritesMap(ctx)[connection] ?? [];

/** Mirrors W10's clean_favorites: trim, reject empty/over-long/control IDs, dedupe in order, cap 100. */
function cleanFavorites(input: unknown): { favorites: string[] } | { error: string } {
  if (!Array.isArray(input)) return { error: "favorites must be an array of model IDs." };
  if (input.length > MAX_INPUT_FAVORITES) return { error: "Too many favourite model IDs were sent." };
  const seen = new Set<string>();
  const out: string[] = [];
  for (const raw of input) {
    if (typeof raw !== "string") return { error: "A favourite model ID must be a string." };
    const id = raw.trim();
    if (!id) return { error: "A favourite model ID cannot be empty." };
    if ([...id].length > MAX_FAVORITE_CHARS) return { error: `A favourite model ID can be at most ${MAX_FAVORITE_CHARS} characters.` };
    if ([...id].some((char) => { const code = char.codePointAt(0) ?? 0; return code < 32 || (code >= 127 && code <= 159); })) return { error: "A favourite model ID cannot contain control characters." };
    if (seen.has(id)) continue;
    seen.add(id);
    out.push(id);
    if (out.length > MAX_FAVORITES) return { error: `Keep at most ${MAX_FAVORITES} favourite models for one account.` };
  }
  return { favorites: out };
}
/** providers-usage-reported: Codex reports a provider charge beside its rate-card estimate, as the usage API can. */
function withReportedUsage(ctx: MockContext, report: UsageReport): UsageReport {
  if (ctx.scenario !== "providers-usage-reported") return report;
  return {
    ...report,
    engines: report.engines.map((engine) => engine.engine === "codex"
      ? {
          ...engine,
          reported_cost: 2.1,
          reported_currency: "USD",
          cost_currency: "USD",
          models: engine.models.map((model) => ({ ...model, reported_cost: 2.1, reported_currency: "USD", cost_currency: "USD", pricing_source: "reported" })),
          accounts: (engine.accounts ?? []).map((account) => account.account === "codex"
            ? {
                ...account,
                reported_cost: 2.1,
                reported_currency: "USD",
                cost_currency: "USD",
                costs_by_currency: account.costs_by_currency.map((line) => ({ ...line, reported_cost: 2.1 })),
              }
            : account),
        }
      : engine),
  };
}

/** providers-usage-reported: the Codex request rows carry the same provider charge as the report. */
function withReportedUsageRequests(ctx: MockContext, page: UsageRequestPage): UsageRequestPage {
  if (ctx.scenario !== "providers-usage-reported") return page;
  return {
    ...page,
    requests: page.requests.map((row) => row.harness === "codex"
      ? { ...row, reported_cost: 2.1, reported_currency: "USD", estimated_cost: null, cost_currency: "USD", pricing_source: "reported" }
      : row),
  };
}

export function handleWorkspaceRoutes(
  ctx: MockContext,
  key: string,
  seg: string[],
  query: URLSearchParams,
  data: Record<string, unknown>,
): MockResponse | null {
  const orgBilling = handleOrgBillingRoute(ctx, key, seg, data);
  if (orgBilling) return orgBilling;
  const securityReview = handleSecurityReviewRoute(ctx, key, seg, data);
  if (securityReview) return securityReview;
  switch (key) {
      case "GET /api/fs": {
        const given = ctx.foldersMock.list(query.get("path"));
        if (given) return { status: 200, body: given };
        const rawAt = query.get("path") ?? "/Users/dev";
        const at = rawAt.length > 1 ? rawAt.replace(/\/+$/, "") : rawAt;
        const node = fixtures.fsTree[at];
        const fallbackParent = fixtures.fsTree[at.split("/").slice(0, -1).join("/")] ? at.split("/").slice(0, -1).join("/") : "/Users/dev";
        const parentAt = node ? node.parent : fallbackParent;
        const leafName = at.split("/").filter(Boolean).pop();
        const isGit = parentAt ? (fixtures.fsTree[parentAt]?.entries.some((entry) => entry.name === leafName && entry.is_git) ?? false) : false;
        if (!node) return { status: 200, body: { path: at, parent: fallbackParent, entries: [], is_git: isGit } };
        const join = (name: string) => (at === "/" ? `/${name}` : `${at}/${name}`);
        return {
          status: 200,
          body: {
            path: at,
            parent: node.parent,
            entries: node.entries.map((entry) => ({
              name: entry.name,
              path: join(entry.name),
              is_dir: true,
              is_git: entry.is_git ?? false,
            })),
            is_git: isGit,
          },
        };
      }
      case "GET /api/projects": {
        if (seg[3] === "forge-identity" && seg.length === 4) {
          return handleProjectForgeIdentity(ctx, "GET", seg[2] ?? "", query.get("repo_id"), data);
        }
        if (seg[3] === "icon") {
          const project = ctx.projects.find((entry) => entry.id === seg[2]);
          return project ? { status: 200, body: { project_id: project.id, project_path: project.path, image: null } }
            : err(404, "not_found", "Project not found.");
        }
        // The project's repositories (docs/multi-repo.md): a ReposView, not the plain project list the fallthrough answers.
        if (seg[3] === "repos" && !seg[4]) {
          const project = ctx.projects.find((entry) => entry.id === seg[2] || entry.name === seg[2]);
          if (!project) return err(404, "not_found", "Project not found.");
          const view = projectReposView(project);
          if (ctx.scenario === "crew-step-watch-secondary" && project.id === "p-app") view.repositories.push(ctx.stepWatches.secondary);
          return { status: 200, body: view };
        }
        // One project's pull requests (`PullRequest[]`), optionally filtered by repository (`repo_id`), state, and search `q`.
        if (seg[3] === "pulls" && !seg[4]) {
          const project = ctx.projects.find((entry) => entry.id === seg[2]);
          if (!project) return err(404, "not_found", "Project not found.");
          if (ctx.scenario === "pulls-unreachable") return err(502, "forge_unreachable", "GitHub did not answer.");
          const repoId = query.get("repo_id");
          const state = query.get("state");
          const needle = (query.get("q") ?? "").trim().toLowerCase();
          const list = ctx.pullEntries(state)
            .filter((entry) => entry.project_id === project.id || entry.project_id === project.name)
            .filter((entry) => {
              const entryRepo = (entry as { repo_id?: string }).repo_id ?? null;
              return repoId ? entryRepo === repoId : entryRepo === null;
            })
            .map((entry) => entry.pull)
            .filter((pull) => !state || pull.state === state)
            .filter((pull) =>
              !needle ||
              pull.title.toLowerCase().includes(needle) ||
              pull.head.toLowerCase().includes(needle) ||
              pull.author.toLowerCase().includes(needle) ||
              String(pull.number).includes(needle),
            );
          return { status: 200, body: list };
        }
        return { status: 200, body: ctx.projects };
      }
      case "POST /api/projects": {
        if (seg[2] === "clone") {
          const url = String(data.url ?? "");
          if (!/^(https?:\/\/|git@)/.test(url)) return err(400, "invalid_url", "Enter a Git URL.");
          return { status: 201, body: ctx.newProject(`/Users/dev/orbyn/${url.split("/").at(-1)}`) };
        }
        if (seg[2] === "create") {
          return { status: 201, body: ctx.newProject(`/Users/dev/orbyn/${String(data.name)}`, true) };
        }
        if (seg[2] === "add") {
          return { status: 201, body: ctx.newProject(String(data.path ?? "")) };
        }
        break;
      }
      case "DELETE /api/queue":
        ctx.queued = ctx.queued.filter((item) => item.id !== seg[2]);
        return { status: 204 };
      case "GET /api/editors":
        return { status: 200, body: [{ id: "code", name: "VS Code", launch_style: "goto", file_manager: false }] };
      case "GET /api/pulls":
        if (ctx.scenario === "pulls-unreachable") return { status: 200, body: { pulls: [], failed: [{ project_id: "orbyn-engineering-app", message: "GitHub did not answer." }] } };
        return { status: 200, body: { pulls: ctx.pullEntries(query.get("state")), failed: [] } };
      case "POST /api/pulls": {
        if (seg[2] !== "details") break;
        if (ctx.scenario === "pulls-details-failed") return err(502, "forge_unreachable", "GitHub did not answer.");
        const asked = ((data.pulls ?? []) as { project_id: string; number: number }[]).map((one) => `${one.project_id}:${one.number}`);
        const all: PullDetailsResponse["details"] = ctx.scenario.startsWith("pulls") ? [...fixtures.pullDetails(), ...fixtures.pullDetails().map((one) => ({ ...one, number: one.number + 1000 }))] : [];
        if (ctx.scenario === "pulls-resume") all.push({ project_id: "p-app", number: 202, requested_reviewers: [{ kind: "user", name: "you" }], viewer_review_state: "none", comment_count: 2, approval_count: 2 });
        if ((ctx.scenario === "pulls-limited" || ctx.scenario === "pulls-limited-still") && ctx.detailsReads++ > 0) {
          // Like the service: every detail field is withheld, no row carries one, and the answer says when the pause ends.
          const fields = ["created_at", "requested_reviewers", "viewer_review_state", "comment_count", "approval_count"];
          return {
            status: 200,
            body: {
              details: all
                .filter((one) => asked.includes(`${one.project_id}:${one.number}`))
                .map((one) => Object.fromEntries(Object.entries(one).filter(([name]) => !fields.includes(name)))),
              paused: fields,
              resume_at: new Date(Date.now() + (ctx.scenario === "pulls-limited" ? 600_000 : 2_000)).toISOString(),
            },
          };
        }
        return {
          status: 200,
          body: {
            details: all
              .filter((one) => asked.includes(`${one.project_id}:${one.number}`))
              .map((one) => ctx.scenario === "pulls-ready" && one.number === 137 ? { ...one, mergeable: "mergeable" } : one)
              .map((one) => (ctx.scenario === "pulls-rate-limited" ? { ...one, comment_count: undefined, approval_count: undefined } : one)),
            paused: ctx.scenario === "pulls-rate-limited" ? ["comment_count", "approval_count"] : [],
          },
        };
      }
      case "GET /api/forges":
        return mockForgesResponse(ctx);
      case "GET /api/clones":
        return { status: 200, body: ctx.clones };
      case "POST /api/clones": {
        // A bad URL fails as the job starts, which is when the toast has to announce it.
        if (ctx.cloneError !== null) {
          const failed = { id: `c-${ctx.clones.length}`, url: data.url, name: null, path: null, state: "failed", project: null, error: ctx.cloneError, used_https: false, started_at: ctx.now() };
          ctx.cloneError = null;
          ctx.clones = [...ctx.clones, failed];
          return { status: 202, body: failed };
        }
        const project = ctx.newProject(String(data.url ?? "repo").split("/").at(-1)?.replace(".git", "") ?? "repo");
        const job = { id: `c-${ctx.clones.length}`, url: data.url, name: null, state: "done", project, error: null, used_https: false, started_at: ctx.now() };
        ctx.clones = [...ctx.clones, job];
        return { status: 202, body: job };
      }
      case "GET /api/usage": {
        if (seg[2] === "scan") return { status: 200, body: { running: false, engines: [] } };
        if (seg[2] === "requests" && seg.length === 3) {
          const rawDays = query.get("days");
          const days = rawDays === null ? null : Number(rawDays);
          if (days !== null && (!Number.isInteger(days) || days < 1)) return err(400, "invalid_input", "`days` must be a positive number.");
          const before = query.get("before");
          if (before !== null && !Number.isFinite(Number(before))) return err(400, "invalid_input", "`before` must be a number.");
          const scenarioPage = usageScenarioRequestPage(ctx.scenario, ctx.now());
          return { status: 200, body: withReportedUsageRequests(ctx, scenarioPage ?? fixtures.usageRequestPage(days, ctx.now())) };
        }
        if (seg[2] === "sessions" && seg.length === 3) {
          const rawDays = query.get("days");
          if (rawDays !== null && (!Number.isInteger(Number(rawDays)) || Number(rawDays) < 1)) return err(400, "invalid_input", "`days` must be a positive number.");
          const threadParam = query.get("thread");
          // Synthetic-exact source fixture: the Chief composer on t-done reads the recorded Chief row.
          if (ctx.scenario === "crew-exact-source" && threadParam) {
            const full = fixtures.usageSessionPage(null, ctx.now());
            const chief = full.sessions.find((row) => row.thread_id === "mock-session-chief");
            if (chief) return { status: 200, body: { ...full, sessions: [{ ...chief, thread_id: threadParam }] } };
          }
          return { status: 200, body: fixtures.usageSessionPage(threadParam, ctx.now()) };
        }
        if (seg[2] === "agents" && seg.length === 3) {
          const rawDays = query.get("days");
          if (rawDays !== null && (!Number.isInteger(Number(rawDays)) || Number(rawDays) < 1)) return err(400, "invalid_input", "`days` must be a positive number.");
          return { status: 200, body: usageAgentPage(ctx.scenario, ctx.now(), query.get("engine") ?? undefined) };
        }
        // Unknown usage sub-paths must not fall through to the report: that served a 200 report
        // where /api/usage/requests and /api/usage/sessions expect their own page shapes.
        if (seg.length > 2) return err(404, "not_found", `No mock for GET /${seg.join("/")}.`);
        const deviceParam = query.get("device") ?? "all";
        const report = usageScenarioReport(ctx.scenario, ctx.now()) ?? fixtures.usageReportForDevice(deviceParam, ctx.now());
        return report ? { status: 200, body: withReportedUsage(ctx, report) } : err(404, "not_found", "Computer not found.");
      }
      case "POST /api/usage": {
        if (seg[2] !== "refresh") break;
        const deviceParam = query.get("device") ?? "all";
        const report = usageScenarioReport(ctx.scenario, ctx.now()) ?? fixtures.usageReportForDevice(deviceParam, ctx.now());
        return report ? { status: 200, body: withReportedUsage(ctx, report) } : err(404, "not_found", "Computer not found.");
      }
      case "GET /api/limits": {
                if (!ctx.scenario.startsWith("limits")) return { status: 200, body: { pooled: [], engines: [], unavailable: [] } };
        return { status: 200, body: fixtures.limits(ctx.scenario, ctx.now()) };
      }
      case "PATCH /api/threads": {
        const thread = ctx.threads.find((t) => t.id === seg[2]);
        if (!thread) return err(404, "not_found", "Thread not found.");
        const stamp = ctx.now();
        const patch = data as UpdateThread;
        const lifecycle = {
          ...(thread.lifecycle ?? fixtures.lifecycle()),
          ...(patch.pinned === undefined ? {} : { pinned_at: patch.pinned ? stamp : null }),
          ...(patch.settled === undefined ? {} : { settled_at: patch.settled ? stamp : null }),
          ...(patch.archived === undefined ? {} : { archived_at: patch.archived ? stamp : null }),
          ...(patch.settled ? { pinned_at: null, snoozed_until: null, woke_at: undefined } : {}),
          ...(patch.archived ? { pinned_at: null } : {}),
          ...(patch.wake ? { snoozed_until: null } : {}),
          ...(patch.snoozed_until ? { snoozed_until: patch.snoozed_until, settled_at: null } : {}),
          ...(patch.unread === undefined ? {} : { unread: patch.unread }),
          ...(patch.permission_mode ? { permission_mode: patch.permission_mode } : {}),
        };
        ctx.threads = ctx.threads.map((t) =>
          t.id === thread.id
            ? {
                ...t,
                lifecycle,
                title: patch.title ?? t.title,
                ...(patch.effort ? { effort: patch.effort } : {}),
                ...(patch.options ? { options: { ...t.options, ...patch.options } } : {}),
              }
            : t,
        );
        return { status: 200, body: ctx.threads.find((t) => t.id === thread.id) };
      }
      case "GET /api/threads": {
        if (seg[2]) {
          if (seg[3] === "terminals") return { status: 200, body: [] };
          if (seg[3] === "tools") return { status: 200, body: fixtures.engineTools(ctx.threads.find((t) => t.id === seg[2])?.engine ?? "claude") };
          if (seg[3] === "branches") return { status: 200, body: threadBranches(ctx, seg[2]) };
          if (seg[3] === "scripts") return { status: 200, body: { path: null, file: null, problem: null, scripts: [] } satisfies ProjectFileView };
          if (seg[3] === "mentions") {
            const needle = (query.get("q") ?? "").toLowerCase();
            return {
              status: 200,
              body: {
                skills: ["architect", "tdd", "unslop"].filter((n) => n.includes(needle)),
                files: ["README.md", "src/main.rs", "src/lib.rs"].filter((f) => f.toLowerCase().includes(needle)),
                threads: [],
              },
            };
          }
          if (seg[3] === "queue") return { status: 200, body: ctx.queued.filter((q) => q.thread_id === seg[2]) };
          if (seg[3] === "commands") return { status: 200, body: fixtures.slashCommands };
          // The multi-repository reads of docs/multi-repo.md. A subpath must never fall back to the thread object: the
          // client reads a non-list as "nothing", so the Repos chip would not draw (and once crashed on `repos.map`).
          // The sample's fixture id alone is not enough: a deleted or reset thread is gone, so both reads 404 as any
          // missing thread's do.
          if ((seg[3] === "repos" || seg[3] === "task-folder") && !ctx.threads.some((t) => t.id === seg[2])) {
            return err(404, "not_found", "Thread not found.");
          }
          if (seg[3] === "repos") {
            const repos = multiRepoRepos(seg[2] ?? "");
            return repos === null ? err(404, "not_found", "This thread is not a multi-repository thread.") : { status: 200, body: repos };
          }
          if (seg[3] === "task-folder") {
            const folder = multiRepoTaskFolder(seg[2] ?? "");
            return folder === null ? err(404, "not_found", "This thread has no task folder.") : { status: 200, body: folder };
          }
          // The Files surface: a small checkout tree, and text for any file in it.
          if (seg[3] === "files" && seg[4] === "content") {
            const file = query.get("path") ?? "";
            const saved = ctx.savedFiles.get(`${seg[2]}:${file}`);
            // A thread's file is its own: its text and revision name the thread, so the same path in two threads differs.
            const content = saved?.content ?? `// ${file}\n// Mock file contents of ${seg[2]}.\n`;
            return { status: 200, body: { path: file, content, revision: saved?.revision ?? `mock-${seg[2]}-${file}`, size: content.length, binary: false, truncated: false } };
          }
          if (seg[3] === "files" && !seg[4]) {
            const dir = query.get("path") ?? "";
            const tree: Record<string, [string, boolean][]> = {
              "": [["src", true], ["README.md", false], ["Cargo.toml", false]],
              src: [["main.rs", false], ["lib.rs", false]],
            };
            const entries = (tree[dir] ?? []).map(([name, isDir]) => ({
              name,
              path: dir ? `${dir}/${name}` : name,
              is_dir: isDir,
              size: isDir ? 0 : 120,
              ignored: false,
            }));
            return { status: 200, body: entries };
          }
          if (seg[3] === "previews") return { status: 200, body: [] };
          const thread = ctx.threads.find((t) => t.id === seg[2]);
          if (!thread) return err(404, "not_found", "Thread not found.");
          if (seg[3] === "earlier") return seg[4] ? err(404, "not_found", "Not found.") : earlierMessages(thread, query.get("before"));
          if (seg[3] === "family") return { status: 200, body: threadFamily(ctx, thread) };
          if (seg[3] === "diff") return { status: 200, body: fixtures.diffs[thread.id] ?? [] };
          // Mock threads are Git checkouts with no worktree setup.
          if (seg[3] === "jj" || seg[3] === "setup") return { status: 200, body: null };
          return { status: 200, body: thread };
        }
        const id = query.get("project_id");
        const archived = query.get("archived") === "true";
        return {
          status: 200,
          body: ctx.threads
            .filter((t) => (!id || t.project_id === id) && (!archived || Boolean(t.lifecycle?.archived_at)))
            .sort((a, b) => b.updated_at.localeCompare(a.updated_at)),
        };
      }
      case "DELETE /api/threads":
        ctx.threads = ctx.threads.filter((t) => t.id !== seg[2]);
        return { status: 204 };
      case "GET /api/approvals":
        return { status: 200, body: ctx.approvals };
      case "GET /api/skills":
        return {
          status: 200,
          body: {
            version: "0.15",
            digest: "0".repeat(40),
            signature_valid: true,
            source: null,
            skills: fixtures.skills,
          },
        };
      case "GET /api/providers": {
        const list = providerList(ctx.engines);
        const install_commands: Record<string, string> = {};
        for (const [id, plan] of Object.entries(INSTALLABLE_PROVIDERS)) {
          if (!ctx.engines.some((engine) => engine.id === id && engine.installed)) {
            install_commands[id] = plan.command;
          }
        }
        return {
          status: 200,
          body: {
            ...list,
            providers: [...list.providers, ...ctx.foundPrograms],
            ...(Object.keys(install_commands).length > 0 ? { install_commands } : {}),
          },
        };
      }
      case "GET /api/engines":
        // Provider workspace scenarios use the richer mirrors in providerWorkspace.ts; other scenarios keep W2's readiness mock.
        if (ctx.scenario.startsWith("providers") && seg[2] === "capabilities") return { status: 200, body: providerMatrix(ctx.engines) };
        if (ctx.scenario.startsWith("providers") && seg[3] === "readiness") {
          const id = seg[2] ?? "";
          const entry = ctx.engines.find((engine) => engine.id === id);
          if (!entry) return err(404, "not_found", "Engine not found.");
          noteSetupProbe(ctx, query.get("refresh") === "true");
          const models = ctx.modelLists[id] ?? fixtures.engineModels(id);
          return { status: 200, body: providerReadiness(entry, models, ctx.now()) };
        }
        if (seg[2] === "antigravity" && seg[3] === "status") {
          return { status: 200, body: { ...ctx.antigravity, instance_id: query.get("instance_id") ?? ctx.antigravity.instance_id } };
        }
        if (seg[3] === "native-sessions" && seg[4] === "count") {
          return { status: 200, body: { engine: seg[2], ...(ctx.nativeCounts.get(seg[2] ?? "") ?? { count: fixtures.nativeSessionCounts[seg[2] ?? ""] ?? 0, truncated: false }) } };
        }
        // An ACP agent's own saved conversations: the mock agent lists one and says it can load and delete it.
        if (seg[3] === "native-sessions" && seg[4] === "capabilities") return { status: 200, body: { can_list: true, can_load: true, can_resume: false, can_delete: true } };
        if (seg[3] === "native-sessions" && !seg[4]) {
          const chat = { session_id: "native-1", cwd: ctx.projects[0]?.path ?? "/Users/dev/code", additional_directories: [], title: "First chat", updated_at: ctx.now(), imported_thread_id: ctx.importedNative.get(`${seg[2]}:native-1`) ?? null };
          return { status: 200, body: { sessions: ctx.nativeDeleted.has(`${seg[2]}:native-1`) ? [] : [chat], next_cursor: null, can_load: true, can_resume: false, can_delete: true } };
        }
        if (seg[3] === "installs") {
          // Only an engine that is not installed has the vendor's page.
          const id = seg[2] ?? "";
          const missing = ctx.engines.find((e) => e.id === id)?.installed === false;
          const vendorPage = id === "gemini"
            ? { url: "https://geminicli.com/docs/", domain: "geminicli.com" }
            : id === "deepseek"
              ? { url: "https://github.com/deepseek-ai/deepseek-harness", domain: "github.com" }
              : { url: `https://${id}.example/install`, domain: `${id}.example` };
          const plan = INSTALLABLE_PROVIDERS[id];
          return {
            status: 200,
            body: {
              engine: id,
              ...(missing ? { vendor_page: vendorPage, ...(plan ? { install_command: plan.command } : {}) } : {}),
              outcomes: ctx.installs[id] ?? [],
            },
          };
        }
        if (seg[3] === "limits") return err(502, "engine_unreachable", "The engine did not answer.");
        if (seg[3] === "tools") return { status: 200, body: fixtures.engineTools(seg[2] ?? "claude") };
        if (seg[3] === "models" && seg[4] === "favorites") {
          return { status: 200, body: { engine: seg[2] ?? "", favorites: favoritesFor(ctx, seg[2] ?? "") } };
        }
        if (seg[3] === "models") {
          // The service merges the person's custom models into the list it returns.
          const listing = ctx.modelLists[seg[2] ?? ""] ?? fixtures.engineModels(seg[2] ?? "");
          const listed: ModelInfo[] = listing.models;
          const custom = (Array.isArray(ctx.preferenceValues.custom_models) ? ctx.preferenceValues.custom_models : [])
            .flatMap((entry) => entry && typeof entry === "object" && !Array.isArray(entry) && entry.engine === seg[2] && typeof entry.id === "string"
              ? [{ id: entry.id, label: typeof entry.label === "string" ? entry.label : entry.id, description: null, is_default: false, custom: true, options: [] }] : []);
          const id = seg[2] ?? "";
          const includeHidden = query.get("include_hidden") === "true";
          const hidden = Array.isArray(ctx.preferenceValues.hidden_models) ? ctx.preferenceValues.hidden_models : [];
          const order = Array.isArray(ctx.preferenceValues.model_order) ? ctx.preferenceValues.model_order : [];
          const rank = (model: ModelInfo) => {
            const at = order.indexOf(`${id}:${model.id}`);
            return at < 0 ? Number.MAX_SAFE_INTEGER : at;
          };
          const models = [...listed, ...custom]
            .filter((model) => includeHidden || !hidden.includes(`${id}:${model.id}`))
            .map((model, index) => ({ model, index }))
            .sort((a, b) => rank(a.model) - rank(b.model) || a.index - b.index)
            .map((entry) => entry.model);
          return { status: 200, body: { ...listing, models, favorites: favoritesFor(ctx, id) } };
        }
        if (seg[2] === "capabilities" && seg.length === 3) return { status: 200, body: capabilityMatrix(ctx.engines) };
        if (seg[3] === "readiness") {
          const engine = ctx.engines.find((entry) => entry.id === seg[2]);
          return engine ? { status: 200, body: readinessFor(engine, ctx.now()) } : err(404, "not_found", "Engine not found.");
        }
        return { status: 200, body: ctx.engines };
      case "PUT /api/engines":
        if (seg[3] === "models" && seg[4] === "favorites") {
          const id = seg[2] ?? "";
          // providers-models-favourites-error: the service refuses the save; the UI must show the reason and change nothing.
          if (ctx.scenario === "providers-models-favourites-error") return err(400, "invalid_input", "Keep at most 100 favourite models for one account.");
          const cleaned = cleanFavorites(data.favorites);
          if ("error" in cleaned) return err(400, "invalid_input", cleaned.error);
          const map = favoritesMap(ctx);
          if (cleaned.favorites.length === 0) delete map[id]; else map[id] = cleaned.favorites;
          ctx.preferenceValues = { ...ctx.preferenceValues, [FAVORITES_KEY]: map };
          return { status: 200, body: { engine: id, favorites: cleaned.favorites } };
        }
        if (seg[2] === "antigravity" && seg[3] === "config") {
          const authMethod = typeof data.auth_method === "string" ? (data.auth_method as AntigravityAuthMethod) : ctx.antigravity.auth_method;
          ctx.antigravity = {
            ...ctx.antigravity,
            instance_id: typeof data.instance_id === "string" ? data.instance_id : ctx.antigravity.instance_id,
            auth_method: authMethod,
            ...(typeof data.gcp_project === "string" ? { gcp_project: data.gcp_project || null } : {}),
            ...(typeof data.gcp_location === "string" ? { gcp_location: data.gcp_location || null } : {}),
            ...(typeof data.api_key === "string" && data.api_key
              ? (authMethod === "agent-platform" ? { vertex_key_saved: true } : { gemini_key_saved: true })
              : {}),
            ...(data.clear_api_key === true
              ? (authMethod === "agent-platform" ? { vertex_key_saved: false } : { gemini_key_saved: false })
              : {}),
          };
          return { status: 200, body: structuredClone(ctx.antigravity) };
        }
        return null;
      case "POST /api/engines":
        if (seg[2] !== "antigravity") return null;
        if (seg[3] === "auth" && seg[4] === "start") {
          ctx.antigravity = {
            ...ctx.antigravity,
            ...(typeof data.instance_id === "string" ? { instance_id: data.instance_id } : {}),
            ...(typeof data.auth_method === "string" ? { auth_method: data.auth_method as AntigravityAuthMethod } : {}),
            auth_flow: {
              phase: "waiting",
              authorization_url: "https://accounts.google.com/o/oauth2/v2/auth?client_id=mock",
              message: "Open Google sign-in, then paste the authorization code or redirect URL.",
            },
          };
          return { status: 200, body: structuredClone(ctx.antigravity) };
        }
        if (seg[3] === "auth" && seg[4] === "submit") {
          const code = typeof data.code_or_url === "string" ? data.code_or_url.trim() : "";
          if (!code) return err(400, "invalid_input", "Enter an authorization code or redirect URL.");
          ctx.antigravity = {
            ...ctx.antigravity,
            signed_in: true,
            auth_flow: { phase: "succeeded", authorization_url: null, message: null },
          };
          return { status: 200, body: structuredClone(ctx.antigravity) };
        }
        if (seg[3] === "auth" && seg[4] === "cancel") {
          ctx.antigravity = {
            ...ctx.antigravity,
            auth_flow: { phase: "cancelled", authorization_url: null, message: "Sign-in cancelled." },
          };
          return { status: 200, body: structuredClone(ctx.antigravity) };
        }
        if (seg[3] === "auth" && seg[4] === "logout") {
          ctx.antigravity = {
            ...ctx.antigravity,
            signed_in: false,
            auth_flow: { phase: "idle", authorization_url: null, message: null },
          };
          return { status: 200, body: structuredClone(ctx.antigravity) };
        }
        if (seg[3] === "runtime" && seg[4] === "install") {
          ctx.antigravity = {
            ...ctx.antigravity,
            runtime: {
              installed: true,
              source: "managed",
              version: "0.9.0",
              path: "/Users/dev/.orbyn/runtimes/antigravity/bin/antigravity",
              managed_installed: true,
              managed_version: "0.9.0",
            },
          };
          return { status: 200, body: { ...structuredClone(ctx.antigravity), instance_id: query.get("instance_id") ?? ctx.antigravity.instance_id } };
        }
        return null;
      case "DELETE /api/engines":
        if (seg[2] === "antigravity" && seg[3] === "runtime") {
          ctx.antigravity = {
            ...ctx.antigravity,
            runtime: { installed: false, source: "none", version: null, path: null, managed_installed: false, managed_version: null },
          };
          return { status: 200, body: { ...structuredClone(ctx.antigravity), instance_id: query.get("instance_id") ?? ctx.antigravity.instance_id } };
        }
        return null;
  }
  return null;
}
