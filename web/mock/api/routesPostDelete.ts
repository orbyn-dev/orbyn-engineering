import type { EngineStatus, PermissionMode, QueuedMessage, Thread } from "../../src/api/types.ts";
import * as fixtures from "../fixtures.ts";
import type { MockContext } from "./state.ts";
import { err, INSTALLABLE_PROVIDERS, type MockResponse } from "./types.ts";
import { finishStep } from "./workspaceHelpers.ts";
import { registerUpload } from "../crew/directAttachments.ts";

export function handlePostDeleteRoutes(
  ctx: MockContext,
  method: string,
  seg: string[],
  query: URLSearchParams,
  data: Record<string, unknown>,
  route: (method: string, path: string, query: URLSearchParams, body: unknown) => MockResponse,
): MockResponse | null {
    if (method === "PATCH" && seg[0] === "api" && seg[1] === "queue" && seg.length === 3) {
      const item = ctx.queued.find((queued) => queued.id === seg[2]);
      if (!item) return err(404, "not_found", "Message is no longer queued.");
      item.prompt = String(data.prompt ?? "");
      return { status: 200, body: item };
    }
    if (method === "POST" && seg[0] === "api") {
      if (seg[1] === "browser-profiles" && seg[3] === "clear") return { status: 204 };
      if (seg[1] === "browser-profiles" && seg[3] === "rename") {
        const name = typeof data.name === "string" ? data.name.trim() : "";
        // Like the service: trim, then count Unicode characters (code points), not UTF-16 units.
        if (!name || [...name].length > 64) return err(400, "invalid_input", "A profile name is 1 to 64 characters.");
        const row = ctx.browserProfiles.find((entry) => entry.id === seg[2]);
        if (!row) return err(404, "not_found", "browser profile not found");
        row.name = name;
        return { status: 200, body: row };
      }
      if (seg[1] === "projects" && seg[3] === "trust") {
        const project = ctx.projects.find((p) => p.id === seg[2]);
        if (!project) return err(404, "not_found", "Project not found.");
        project.trusted = true;
        return { status: 200, body: project };
      }
      // A path a message names: inside the thread's checkout it is that file; a full path outside is not.
      if (seg[1] === "threads" && seg[3] === "paths" && seg[4] === "resolve") {
        const thread = ctx.threads.find((t) => t.id === seg[2]);
        if (!thread) return err(404, "not_found", "Thread not found.");
        const path = String(data.path ?? "");
        const inside = !path.startsWith("/") || path.startsWith(`${thread.cwd}/`);
        return { status: 200, body: { cwd: thread.cwd, checkout_path: inside ? path.replace(`${thread.cwd}/`, "") : null, repository_path: null } };
      }
      if (seg[1] === "threads" && !seg[2]) {
        const engine = ctx.engines.find((e) => e.id === data.engine);
        const project = ctx.projects.find((p) => p.id === data.project_id);
        if (!engine || !project) return err(400, "invalid_request", "Unknown engine or project.");
        const purpose = typeof data.worktree === "string" && data.worktree ? data.worktree : null;
        const resolvedMode = String(ctx.preferenceValues.default_permission_mode ?? ctx.preferenceDefaults.default_permission_mode ?? "full_access") as PermissionMode;
        const thread: Thread = {
          scratch: false,
          id: ctx.nextId("t"),
          project_id: project.id,
          title: typeof data.title === "string" && data.title ? data.title : "New thread",
          engine: engine.id,
          model: typeof data.model === "string" ? data.model : null,
          cwd: purpose ? `${project.path}-wt/${purpose}` : project.path,
          worktree: purpose
            ? { path: `${project.path}-wt/${purpose}`, branch: purpose, base: "main" }
            : null,
          skill_profile: typeof data.skill_profile === "string" ? data.skill_profile : null,
          active_run: null,
          last_run_state: null,
          created_at: new Date(fixtures.T0 + 3600_000).toISOString(),
          updated_at: new Date(fixtures.T0 + 3600_000).toISOString(),
          lifecycle: { ...fixtures.lifecycle(), permission_mode: resolvedMode },
        };
        ctx.threads = [...ctx.threads, thread];
        return { status: 201, body: thread };
      }
      if (seg[1] === "threads" && seg[3] === "queue" && !seg[4]) {
        const item: QueuedMessage = {
          id: ctx.nextId("q"),
          thread_id: seg[2] ?? "",
          prompt: String(data.prompt),
          attachment_ids: [],
          held: false,
          created_at: ctx.now(),
        };
        ctx.queued = [...ctx.queued, item];
        return { status: 201, body: item };
      }
      if (seg[1] === "threads" && seg[3] === "background-tasks" && seg[4] && seg[5] === "stop") {
        const thread = ctx.threads.find((t) => t.id === seg[2]);
        if (!thread) return err(404, "not_found", "Thread not found.");
        return { status: 204 };
      }
      if (seg[1] === "threads" && seg[3] === "steer") return { status: 202 };
      if (seg[1] === "threads" && seg[3] === "switch-engine") {
        const thread = ctx.threads.find((t) => t.id === seg[2]);
        if (!thread) return err(404, "not_found", "Thread not found.");
        if (thread.active_run) return err(409, "thread_busy", "Wait for the current run.");
        const engine = ctx.engines.find((e) => e.id === data.engine);
        if (!engine) return err(400, "invalid_request", "Unknown engine.");
        thread.engine = engine.id;
        thread.model = typeof data.model === "string" ? data.model : null;
        delete thread.effort;
        delete thread.options;
        return { status: 200, body: thread };
      }
      if (seg[1] === "threads" && seg[3] === "fork") {
        const source = ctx.threads.find((t) => t.id === seg[2]);
        if (!source) return err(404, "not_found", "Thread not found.");
        const side = data.side === true;
        if (side && ["side_chat", "side", "crew", "subagent"].includes(source.lifecycle?.relation ?? "")) {
          return err(400, "invalid_request", "Start a side chat from the main conversation.");
        }
        const fork: Thread = {
          ...source,
          id: ctx.nextId("t"),
          title: typeof data.title === "string" ? data.title : side ? "Side chat" : `${source.title} (fork)`,
          active_run: null,
          last_run_state: null,
          created_at: ctx.now(),
          updated_at: ctx.now(),
          lifecycle: {
            ...fixtures.lifecycle(),
            parent_thread_id: source.id,
            relation: side ? "side_chat" : "fork",
            permission_mode: side ? "supervised" : source.lifecycle?.permission_mode ?? "supervised",
          },
        };
        ctx.threads = [...ctx.threads, fork];
        return { status: 201, body: fork };
      }
      if (seg[1] === "threads" && seg[3] === "queue" && seg[4] === "resume") {
        const thread = ctx.threads.find((t) => t.id === seg[2]);
        if (!thread) return err(404, "not_found", "Thread not found.");
        // The mock releases held queued messages; it has no engine drain to start them.
        ctx.queued = ctx.queued.map((item) => (item.thread_id === thread.id ? { ...item, held: false } : item));
        return { status: 204 };
      }
      if (seg[1] === "queue" && seg[3] === "send-now") {
        ctx.queued = ctx.queued.filter((item) => item.id !== seg[2]);
        return { status: 202 };
      }
      if (seg[1] === "threads" && seg[3] === "attachments") {
        const threadId = seg[2] ?? "";
        const name = query.get("name") ?? "file";
        const upload = registerUpload(ctx.uploadedAttachments, threadId, name, ctx.now());
        const snap = /snap shot/i.test(name)
          ? { source: { kind: "snap_shot", captured_at: upload.created_at, app_name: "Safari", window_title: "Acme · Sign in", app_id: "com.apple.Safari" } }
          : {};
        return { status: 201, body: { id: upload.id, thread_id: upload.thread_id, name: upload.name, mime: upload.mime, size: upload.size, created_at: upload.created_at, ...snap } };
      }
      if (seg[1] === "threads" && seg[3] === "runs") {
        const thread = ctx.threads.find((t) => t.id === seg[2]);
        if (!thread) return err(404, "not_found", "Thread not found.");
        if (typeof data.permission_mode === "string") {
          const base = thread.lifecycle ?? fixtures.lifecycle();
          thread.lifecycle = { ...base, permission_mode: data.permission_mode as PermissionMode };
        }
        return ctx.startRun(thread, String(data.prompt ?? ""));
      }
      if (seg[1] === "runs" && seg[3] === "cancel") {
        const thread = ctx.threads.find((t) => t.active_run?.id === seg[2]);
        if (!thread) return err(404, "not_found", "No active run.");
        const runId = seg[2] ?? "";
        for (const approval of ctx.approvals.filter((a) => a.run_id === runId)) {
          ctx.append(thread.id, runId, fixtures.approvalEvent({ ...approval, state: "expired" }));
        }
        ctx.approvals = ctx.approvals.filter((a) => a.run_id !== runId);
        ctx.append(thread.id, runId, {
          type: "RUN_FINISHED",
          threadId: thread.id,
          runId,
          outcome: { type: "cancelled" },
        });
        ctx.setRun(thread.id, { active_run: null, last_run_state: "cancelled" });
        return { status: 204 };
      }
      if (seg[1] === "approvals" && seg[3] === "decide") {
        const approval = ctx.approvals.find((a) => a.id === seg[2]);
        if (!approval) return err(409, "already_decided", "This approval was already decided.");
        return ctx.decide(approval, data.allow === true);
      }
      if (seg[1] === "engines" && seg[2] === "refresh") return { status: 200, body: ctx.engines };
      if (seg[1] === "engines" && seg[3] === "native-sessions" && seg[4] === "import") {
        // The thread the answer names exists afterwards, in the project whose folder the chat was in.
        const project = ctx.projects[0];
        if (!project) return err(404, "not_found", "No project to import into.");
        const thread_id = ctx.nextId("t");
        ctx.importedNative.set(`${seg[2]}:${String(data.session_id)}`, thread_id);
        ctx.threads = [...ctx.threads, {
          scratch: false, id: thread_id, project_id: project.id, title: "First chat", engine: seg[2] ?? "", model: null, cwd: project.path,
          worktree: null, skill_profile: null, active_run: null, last_run_state: null, created_at: ctx.now(), updated_at: ctx.now(),
        }];
        return { status: 200, body: { thread_id, imported: true } };
      }
      if (seg[1] === "engines" && seg[3] === "native-sessions" && seg[4] === "delete") {
        ctx.nativeDeleted.add(`${seg[2]}:${String(data.session_id)}`);
        return { status: 204 };
      }
      if (seg[1] === "engines" && seg[3] === "install") {
        const id = seg[2] ?? "";
        const plan = INSTALLABLE_PROVIDERS[id];
        if (!plan) return err(422, "update_unavailable", `No automatic installer is available for ${id} on this platform.`);
        let engine = ctx.engines.find((e) => e.id === id);
        if (engine) {
          engine.installed = true;
          engine.path = engine.path ?? `/usr/local/bin/${id}`;
          engine.version = engine.version ?? "1.0.0";
          engine.install_command = null;
        } else {
          engine = {
            id,
            name: plan.name,
            tier: plan.tier,
            capabilities: {
              streaming: true,
              goal_control: plan.tier === "native",
              decline_feedback: false,
              permission_modes: ["supervised", "auto_edits", "auto", "full_access"],
              approvals: plan.tier === "native",
              resume: plan.tier === "native",
              mcp: plan.tier === "native",
              sandbox: plan.tier === "native",
              managed: plan.tier === "native",
              skill_delivery: [],
              background_tasks: plan.tier === "native",
              stop_task: false,
              steer: plan.tier === "native",
              fork: false,
              revert: false,
            },
            installed: true,
            path: `/usr/local/bin/${id}`,
            version: "1.0.0",
            auth: "not_applicable",
            installer: "unknown",
            latest: null,
            support: "tested",
            update_command: null,
            manual_hint: null,
            sign_in_command: null,
            updating: false,
            problem: null,
          };
          ctx.engines = [...ctx.engines, engine];
        }
        const started = ctx.now();
        ctx.keepInstall({
          id: `${id}-${started}`,
          engine: id,
          kind: "install",
          started_at: started,
          finished_at: ctx.now(),
          ok: true,
          command: plan.command,
          exit_status: 0,
          output: ["installed"],
        });
        return { status: 200, body: engine };
      }
      if (seg[1] === "engines" && seg[3] === "install-recommended") {
        const engine = ctx.engines.find((e) => e.id === seg[2]);
        if (!engine) return err(404, "not_found", "Engine not found.");
        if (!engine.compatibility?.recommended_command) return err(422, "update_unavailable", `No recommended version is recorded for ${engine.id}.`);
        engine.version = engine.compatibility.recommended_version ?? engine.version;
        engine.support = "tested";
        engine.compatibility = undefined;
        return { status: 200, body: null };
      }
      // Codex reports a problem to OpenAI and answers with the thread it opened; no other engine has the route.
      if (seg[1] === "engines" && seg[3] === "feedback") {
        if (seg[2] !== "codex") return err(422, "unsupported", "This engine cannot send feedback.");
        return { status: 200, body: { thread_id: ctx.nextId("report"), prompt_hash: null } };
      }
      // Updates every engine that owns an installer and has a newer version, one after another, as one update each would.
      if (seg[1] === "engines" && seg[2] === "update-all") {
        const outcomes = ctx.engines.filter((engine) => engine.installed && !engine.updating && !engine.instance_of && engine.update_command !== null && engine.latest !== null && engine.latest !== engine.version).map((engine) => {
          const answer = ctx.takeFailure(`/api/engines/${engine.id}/update`, "POST") ?? route("POST", `/api/engines/${engine.id}/update`, new URLSearchParams(), {});
          return answer.status < 400 ? { id: engine.id, name: engine.name, version: engine.latest ?? undefined } : { id: engine.id, name: engine.name, error: String((answer.body as { message?: string }).message) };
        });
        return { status: 200, body: outcomes };
      }
      if (seg[1] === "engines" && seg[2] === "probe-binary") {
        // As probe.rs answers: a relative path is refused with a sentence, a missing file is just not found, and a program whose version command fails is found with a problem.
        const path = String(data.path ?? "");
        if (!path.startsWith("/")) return { status: 200, body: { exists: false, path: null, version: null, problem: "Give the full path to the program." } };
        if (path.endsWith("/claude")) return { status: 200, body: { exists: true, path, version: "2.1.318", problem: null } };
        if (path.endsWith("/broken")) return { status: 200, body: { exists: true, path, version: null, problem: "Its version command failed." } };
        return { status: 200, body: { exists: false, path: null, version: null, problem: null } };
      }
      if (seg[1] === "shell" && seg[2] === "actions") return { status: 202 };
      if (seg[1] === "engines" && seg[2] === "custom") {
        const tier = data.tier as EngineStatus["tier"];
        const engine: EngineStatus = {
          id: String(data.id),
          name: String(data.name),
          tier,
          capabilities: {
            streaming: tier !== "terminal",
            goal_control: false,
            decline_feedback: false,
            permission_modes: ["supervised", "auto_edits", "auto", "full_access"],
            approvals: tier !== "terminal",
            resume: false,
            mcp: false,
            sandbox: false,
            managed: tier !== "terminal",
            skill_delivery: [],
            background_tasks: false,
            stop_task: false,
            steer: false,
            fork: false,
            revert: false,
          },
          installed: true,
          path: String(data.target),
          version: null,
          auth: "not_applicable",
          installer: "unknown",
          latest: null,
          support: "unknown",
          update_command: null,
          manual_hint: "Custom engines are updated by you.",
          sign_in_command: null,
          updating: false,
          problem: null,
        };
        ctx.engines = [...ctx.engines, engine];
        return { status: 201, body: engine };
      }
      if (seg[1] === "engines" && seg[3] === "update") {
        const engine = ctx.engines.find((e) => e.id === seg[2]);
        if (!engine) return err(404, "not_found", "Engine not found.");
        if (ctx.threads.some((t) => t.engine === engine.id && t.active_run)) {
          return err(409, "engine_busy", `${engine.name} has an active run. Finish or cancel it first.`);
        }
        engine.updating = true;
        const started = ctx.now();
        const from = engine.version;
        const command = engine.update_command ?? "";
        const timer = setTimeout(() => {
          engine.updating = false;
          finishStep(ctx, `engine:${engine.id}`);
          engine.version = engine.latest;
          ctx.keepInstall({
            id: `${engine.id}-${started}`, engine: engine.id, kind: "update", started_at: started, finished_at: ctx.now(), ok: true,
            command, exit_status: 0, from_version: from ?? undefined, to_version: engine.latest ?? undefined, output: ["added 1 package"],
          });
        }, ctx.stepMs * 20);
        ctx.timers.add(timer);
        return { status: 202 };
      }
    }

    if (method === "DELETE" && seg[0] === "api") {
      if (seg[1] === "browser-profiles" && seg[2]) {
        ctx.browserProfiles = ctx.browserProfiles.filter((entry) => entry.id !== seg[2]);
        return { status: 204 };
      }
      if (seg[1] === "acp" && seg[2] === "registry") return { status: 204 };
      if (seg[1] === "engines" && seg[2] === "custom") {
        if (ctx.threads.some((t) => t.engine === seg[3] && t.active_run)) {
          return err(409, "engine_busy", `${seg[3]} has an active run or update`);
        }
        ctx.engines = ctx.engines.filter((e) => e.id !== seg[3]);
        const at = ctx.now();
        ctx.keepInstall({ id: `${seg[3]}-${at}`, engine: seg[3] ?? "", kind: "remove", started_at: at, finished_at: at, ok: true, output: [] });
        return { status: 204 };
      }
    }
  return null;
}
