import { ApiFailure } from "../../src/api/client.ts";
import type { Thread } from "../../src/api/types.ts";
import * as fixtures from "../fixtures.ts";
import { ideMockFor } from "../ide/index.ts";
import { draftOf, issueFixtures, trackerFixtures } from "../issues.ts";
import { handleInspectArtifact } from "./qa/tools.ts";
import type { MockContext } from "./state.ts";
import { err, type MockResponse } from "./types.ts";

export function handleEarlyRoutes(
  ctx: MockContext,
  method: string,
  path: string,
  seg: string[],
  query: URLSearchParams,
  body: unknown,
  data: Record<string, unknown>,
): MockResponse | null {
    if (ctx.scenario === "remote" && !ctx.signedIn && !path.startsWith("/auth")) {
      return err(401, "unauthorized", "Sign in with the access key.");
    }

    const watch = ctx.stepWatches.handle(method, path, query, data);
    if (watch) return watch;

    if (seg[0] === "api" && seg[1] === "ide") {
      const ide = ideMockFor(ctx).handle(method, path, data);
      if (ide) return ide;
    }

    if (ctx.scenario === "issue-triage" && method === "GET" && seg[1] === "issues") {
      const issues = issueFixtures();
      const first = issues[0]!;
      first.labels.push({ name: "desktop" }, { name: "settings" }, { name: "regression" });
      const linked = ["t-done", "t-tools"];
      if (seg[2] === "trackers") return { status: 200, body: trackerFixtures() };
      if (seg[2] === "links") return { status: 200, body: Object.fromEntries(linked.map((id) => [id, [first]])) };
      if (!seg[2]) {
        const state = query.get("state") ?? "open";
        const shown = issues.filter((issue) => state === "all" || issue.state.category === state)
          .filter((issue) => issue.title.toLowerCase().includes((query.get("q") ?? "").toLowerCase()));
        return { status: 200, body: { issues: shown, counts: { open: 6, closed: 2 }, next_cursors: {}, failed: [] } };
      }
      const issue = issues.find((one) => one.key === query.get("key"));
      if (!issue) return err(404, "not_found", "Issue not found.");
      const description = "After sign-in the app opens the wrong page.";
      if (seg[2] === "draft") return { status: 200, body: { message: draftOf(issue, description) } };
      if (seg[2] === "item") return { status: 200, body: {
        ...issue, body: description, comments: [], linked_pull_requests: [], linked_threads: issue === first ? linked : [],
      } };
    }

    if (method === "GET" && path === "/api/devices/tools") {
      return { status: 200, body: ctx.deviceToolsMock.list() };
    }
    if (method === "GET" && seg[1] === "threads" && seg[3] === "runs" && seg[5] === "gate" && seg.length === 6) {
      if (ctx.scenario !== "crew-invoice") return err(404, "not_found", "No gate.");
      const matched = seg[2] === "t-invoice-fixture" && seg[4] === "r-invoice-fixture";
      const commit = "a41c9e2c0ffee0123456789abcdef0123456789a";
      return { status: 200, body: matched
        ? { status: "blocked", task_id: "task-invoice", reviewed_commit: commit, current_commit: commit }
        : { status: "unknown", task_id: null, reviewed_commit: null, current_commit: null } };
    }
    if (method === "GET" && path === "/api/gate/history") {
      return {
        status: 200,
        body: {
          period_label: "Last 7 days",
          counts: { reviews: 0, passed: 0, blocked: 0, overridden: 0 },
          entries: [],
        },
      };
    }
    if (method === "POST" && path === "/api/devices/tools/agent-device/install") {
      try {
        return { status: 200, body: ctx.deviceToolsMock.installResult() };
      } catch (error) {
        if (error instanceof ApiFailure) return err(error.status, error.code, error.message);
        throw error;
      }
    }

    if (method === "POST" && seg[1] === "projects" && seg[3] === "session-plans" && seg[4] === "search" && seg.length === 5) {
      const project = ctx.projects.find((entry) => entry.id === seg[2]);
      if (!project?.trusted || project.scratch || project.library) return err(404, "not_found", "Project unavailable.");
      return ctx.sessionPlans.search(ctx.threads, project.id, body);
    }
    if (method === "GET" && seg[1] === "projects" && seg[3] === "session-plans" && seg.length === 4) {
      const project = ctx.projects.find((entry) => entry.id === seg[2]);
      return project ? { status: 200, body: ctx.sessionPlans.summaries(ctx.threads, project.id) } : err(404, "not_found", "Project not found.");
    }
    if (seg[1] === "threads" && seg[3] === "session-plan") {
      const thread = ctx.threads.find((entry) => entry.id === seg[2]);
      if (!thread) return err(404, "not_found", "Thread not found.");
      if (seg.length === 5 && (seg[4] === "continue" || seg[4] === "continuations")) {
        const project = ctx.projects.find((item) => item.id === thread.project_id);
        if (!project?.trusted || project.scratch || project.library) return err(404, "not_found", "Project unavailable.");
        if (method === "GET" && seg[4] === "continuations") return { status: 200, body: ctx.sessionPlans.continuations(thread, ctx.threads) };
        if (method === "POST" && seg[4] === "continue") return ctx.sessionPlans.continuePlan(thread, body, ctx.threads, () => {
          const target: Thread = {
            id: ctx.nextId("t"), project_id: project.id, title: "Plan continuation", engine: thread.engine, model: null,
            cwd: project.path, worktree: null, skill_profile: null, scratch: false, active_run: null,
            last_run_state: null, created_at: ctx.now(), updated_at: ctx.now(), lifecycle: fixtures.lifecycle(),
          };
          ctx.threads = [...ctx.threads, target];
          ctx.logs[target.id] = [];
          return target;
        });
      }
      if (method === "GET" && seg.length === 5 && seg[4] === "assignments") {
        return { status: 200, body: ctx.sessionPlans.assignments(thread) };
      }
      return ctx.sessionPlans.handle(thread.id, method, seg.slice(4), body);
    }
    const explored = ctx.explorerRoute(method, seg, query, data);
    if (explored) return explored;
    const terminal = ctx.terminalsMock.handle(method, seg, body);
    if (terminal) return terminal;
    const question = ctx.questionsMock.handle(method, seg, query, body);
    if (question) return question;
    const sem = ctx.semMock.handle(method, seg, query);
    if (sem) return sem;

    if (method === "POST" && path === "/api/tools/inspect-artifact") {
      return handleInspectArtifact(body);
    }
    if (method === "GET" && seg[1] === "projects" && seg[3] === "pulls" && seg[4] && !seg[5]) {
      if (seg[4] === "reviewers") {
        return { status: 200, body: [{ name: "sam", description: "Core reviewer" }, { name: "riley", description: "UI reviewer" }] };
      }
      if (seg[4] === "labels") {
        return { status: 200, body: [{ name: "bug", description: "Something isn't working" }, { name: "ui", description: "Interface polish" }] };
      }
    }
    if (method === "POST" && seg[1] === "projects" && seg[3] === "pulls" && seg[4] && seg[5] === "guide" && !seg[6]) {
      return { status: 200, body: { id: "t-done" } };
    }
    if (method === "POST" && seg[1] === "projects" && seg[3] === "pulls" && seg[5] === "review" && ctx.scenario.startsWith("pulls") && fixtures.pageStates[Number(seg[4])]) {
      if (data.expected_head != null && data.expected_head !== "abc1234") {
        return err(409, "pull_head_changed", "This pull request changed. Review the latest commit.");
      }
      ctx.reviewsSent.set(Number(seg[4]), [...(ctx.reviewsSent.get(Number(seg[4])) ?? []), String(data.body ?? "")]);
      return { status: 204 };
    }
    if (method === "GET" && seg[1] === "projects" && seg[3] === "pulls" && seg[4]) {
      const number = Number(seg[4]);
      const project = ctx.projects.find(entry => entry.id === seg[2] || entry.name === seg[2]);
      const state = ctx.scenario.startsWith("pulls") && project?.id === "p-app" ? fixtures.pageStates[number] : undefined;
      const listed = ctx.pullEntries(number > 1000 ? "closed" : "open").find(entry =>
        entry.pull.number === number && (entry.project_id === project?.id || entry.project_id === project?.name));
      const pull = state?.pull ?? listed?.pull;
      if (!pull || !project) return err(404, "not_found", "Pull request not found.");
      const approval = number === 42;
      const files = approval ? (fixtures.diffs["t-approval"] ?? []).map(({ path, status, additions, deletions, patch }) =>
        ({ path, status, additions, deletions, patch, previous_path: null })) : fixtures.pageFiles();
      const counts = fixtures.changeBreakdown(files);
      if (!seg[5]) {
        return {
          status: 200,
          body: {
            pull,
            body: approval ? "Adds a timeout to approvals, so a forgotten request no longer holds a run open."
              : number === 142 || state ? "Login now returns people to the page they came from when `next` points inside the app, and to `/` otherwise."
              : pull.title,
            checks: [],
            comments: [],
            mergeable: state?.mergeable ?? "mergeable",
            reviewers: state?.reviewers ?? ["sam"],
            head_sha: "abc1234",
            base_sha: "def5678",
            additions: counts.additions,
            deletions: counts.deletions,
            changed_files: counts.files,
            maintainer_can_modify: null,
            auto_merge: false,
          },
        };
      }
      if (seg[5] === "breakdown") return { status: 200, body: counts };
      if (seg[5] === "linked-threads") return { status: 200, body: ctx.threads.filter(thread =>
        thread.project_id === project.id && thread.worktree?.branch === pull.head) };
      if (seg[5] === "checks") return { status: 200, body: state ? fixtures.pageChecks(number) : [] };
      if (seg[5] === "files") return { status: 200, body: files.map((file, index) => ({
        ...file, viewed: ctx.scenario === "pulls-resume" && index === 0, viewed_synced: true,
      })) };
      if (seg[5] === "timeline") {
        if (!state) return { status: 200, body: [] };
        const comments = [1, 2, 3].map((id) => ({ id: `c${id}`, kind: "commented", actor: "sam", created_at: null, text: `Comment ${id}` }));
        const sent = (ctx.reviewsSent.get(number) ?? []).map((text, at) => ({ id: `r${at}`, kind: "reviewed", actor: "you", created_at: null, text }));
        return { status: 200, body: [...comments, ...sent] };
      }
      if (seg[5] === "comments") return { status: 200, body: state ? { comments: [], threads: [] } : fixtures.pullConversation(approval, files) };
      if (seg[5] === "stack") return { status: 200, body: { layers: [], position: 0 } };
      if (seg[5] === "guide") return { status: 200, body: { enabled: false, guide: null } };
      return err(404, "not_found", "Unknown pull request resource.");
    }

    // The pull requests linked to a thread, and a refresh of them: arrays, as the side panel maps them.
    if (method === "GET" && seg[1] === "threads" && seg[3] === "pulls" && !seg[4]) {
      return { status: 200, body: fixtures.pulls().map((entry) => entry.pull) };
    }
    if (method === "POST" && seg[1] === "threads" && seg[3] === "pulls" && seg[4] === "refresh") {
      return { status: 200, body: fixtures.pulls().map((entry) => entry.pull) };
    }

    if (method === "GET" && seg[1] === "threads" && seg[3] === "export" && !seg[4]) {
      const thread = ctx.threads.find((entry) => entry.id === seg[2]);
      if (!thread) return err(404, "not_found", "Thread not found.");
      return {
        status: 200,
        body: {
          format: "orbyn-transcript",
          version: 1,
          exported_at: ctx.now(),
          thread: { title: thread.title, engine: thread.engine, model: thread.model, created_at: thread.created_at },
          messages: [
            { role: "user", ts: thread.created_at, text: "The logout page redirects back to itself in a loop." },
            { role: "assistant", ts: thread.updated_at, text: "The cookie is cleared after the redirect has already fired." },
          ],
          omitted_earlier: 0,
        },
      };
    }

    if (method === "POST" && seg[1] === "threads" && seg[2] === "import") {
      const project = ctx.projects.find((entry) => entry.id === query.get("project_id"));
      if (!project) return err(404, "not_found", "Project not found.");
      const name = query.get("name") ?? "transcript.orbyn.json";
      if (/huge/i.test(name)) return err(413, "file_too_large", "A transcript is at most 2 MiB.");
      if (/newer/i.test(name)) return err(422, "transcript_too_new", "This transcript was made by a newer Orbyn.");
      if (/notes/i.test(name)) return err(422, "transcript_unreadable", "This file is not an Orbyn transcript.");
      if (/nokey/i.test(name)) return err(403, "person_required", "This action is only available in the desktop app.");
      if (/engine-gone/i.test(name)) return err(404, "engine_unavailable", "That engine is not available here. Choose another.");
      const document = (body ?? {}) as Record<string, unknown>;
      const sourceThread = typeof document.thread === "object" && document.thread !== null ? (document.thread as Record<string, unknown>) : {};
      const messages = Array.isArray(document.messages) ? document.messages : [];
      const engineId = query.get("engine") ?? (typeof sourceThread.engine === "string" ? sourceThread.engine : "");
      const known = ctx.engines.find((entry) => entry.id === engineId);
      if (engineId === "" || !known || known.installed === false) {
        return err(404, "engine_unavailable", "That engine is not available here. Choose another.");
      }
      const namedTitle = typeof sourceThread.title === "string" && sourceThread.title !== "" ? sourceThread.title : null;
      const title = namedTitle ?? (name.replace(/\.orbyn\.json$/i, "").replace(/[-_]+/g, " ") || "Imported transcript");
      const droppedSample = /dropped/i.test(name);
      const problems = droppedSample
        ? [
            { kind: "message", index: 7, code: "unknown_role" },
            { kind: "message", index: 31, code: "text_empty" },
            { kind: "message", index: 96, code: "not_an_object" },
          ]
        : [];
      const common = {
        title,
        message_count: droppedSample ? 211 : messages.length,
        dropped: problems.length,
        problems,
      };
      if (query.get("dry_run") === "true") return { status: 200, body: { dry_run: true, thread: null, ...common } };
      const thread: Thread = {
        scratch: false,
        id: ctx.nextId("t"),
        project_id: project.id,
        title,
        engine: engineId,
        model: null,
        cwd: project.path,
        worktree: null,
        skill_profile: null,
        active_run: null,
        last_run_state: null,
        created_at: ctx.now(),
        updated_at: ctx.now(),
        source: "orbyn-transcript",
        imported_at: ctx.now(),
      };
      ctx.threads = [...ctx.threads, thread];
      return { status: 201, body: { dry_run: false, thread, ...common } };
    }
  const harness = ctx.harnessMock.handle(method, path, query, body);
  if (harness) return harness;
  return null;
}
