import { readFileSync, writeFileSync } from "node:fs";
import { resolve } from "node:path";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import { forgetPersonKey } from "../../api/personKey";
import type { IssuesApi, IssueTarget } from "./contract";
import { createHttpIssuesApi } from "./http";

/**
 * Every request the issues client sends, pinned to the service. `crates/orbynd/tests/fixtures/issues_web_requests.json` is the one
 * file both sides read: this test drives each client call and requires the request it emits (method, path, query pairs and JSON
 * body) to be exactly the fixture's entry; `crates/orbynd/tests/issues_web_requests.rs` takes the same entries and requires the
 * service to know the route, to read every body field into its own contract type with none dropped, and to parse every list query.
 * A change to the web's request fails here until the fixture says it; a change to the service's contract fails there.
 *
 * To change a request on purpose: `ORBYN_UPDATE_FIXTURES=1 npx vitest run src/features/issues/httpRequests.contract.test.ts`, then
 * read the fixture's diff, which is the review gate.
 */
const FIXTURE = resolve(import.meta.dirname, "../../../../crates/orbynd/tests/fixtures/issues_web_requests.json");

type Entry = { name: string; method: string; route: string; path: string; query: [string, string][]; body: unknown };

const REF: IssueTarget = { tracker: "gitlab", scope: "acme/app", key: "42" };
const STATE = { category: "closed", name: "Closed", close_reason: "not_planned" } as const;
const ROW = { tracker: "gitlab", connected: true };
const DETAIL = { tracker: "gitlab", scope: "acme/app", key: "42", title: "t", body: "", comments: [], linked_pull_requests: [], linked_threads: [] };

/** What each call is, the route pattern it must hit (as `routes.json` spells it) and how to make it. */
const CASES: { name: string; route: string; reply: unknown; run: (api: IssuesApi) => Promise<unknown> }[] = [
  { name: "trackers", route: "GET /api/issues/trackers", reply: [ROW], run: (api) => api.trackers() },
  { name: "list, no filter", route: "GET /api/issues", reply: { issues: [], counts: null, failed: [], next_cursors: {} }, run: (api) => api.list({ tracker: null, state: "open", labels: [], assignee: "any", text: "" }) },
  { name: "list, every filter and a page", route: "GET /api/issues", reply: {}, run: (api) => api.list({ tracker: "linear", state: "closed", labels: ["bug", "good first"], assignee: "me", text: "icon picker", sort: "created" }, undefined, { "github o/r": "abc", "gitlab a/b": "p2" }) },
  { name: "list, unassigned, all states", route: "GET /api/issues", reply: {}, run: (api) => api.list({ tracker: "azure_devops", state: "all", labels: [], assignee: "none", text: "", sort: "updated" }) },
  { name: "item", route: "GET /api/issues/item", reply: DETAIL, run: (api) => api.get(REF) },
  { name: "draft", route: "GET /api/issues/draft", reply: { message: "m" }, run: (api) => api.draft(REF) },
  { name: "links", route: "GET /api/issues/links", reply: {}, run: (api) => api.links() },
  { name: "find", route: "GET /api/issues/find", reply: [], run: (api) => api.find("icon picker") },
  { name: "find with the failed trackers", route: "GET /api/issues/find", reply: { issues: [], failed: [] }, run: (api) => api.search("#42") },
  { name: "templates", route: "GET /api/issues/templates", reply: [], run: (api) => api.templates(REF) },
  { name: "candidates", route: "GET /api/issues/candidates", reply: { labels: [], assignees: [], truncated: false }, run: (api) => api.candidates(REF) },
  { name: "candidates, the not-offered probe", route: "GET /api/issues/candidates", reply: { code: "invalid_input", message: "candidates needs a tracker and a scope." }, run: (api) => api.offers() },
  { name: "scopes", route: "GET /api/issues/trackers/{tracker}/scopes", reply: { tracker: "gitlab", scopes: [], can_list: false, truncated: false }, run: (api) => api.scopesOf("gitlab") },
  { name: "scopes, searched", route: "GET /api/issues/trackers/{tracker}/scopes", reply: {}, run: (api) => api.scopesOf("forgejo", "app") },
  { name: "binding", route: "GET /api/projects/{id}/issue-tracker", reply: { binding: null }, run: (api) => api.binding("p1") },
  { name: "connect with a host and a token", route: "POST /api/issues/trackers/{tracker}/connect", reply: ROW, run: (api) => api.connect("gitlab", { host: "https://gitlab.com", token: "fixture-token" }) },
  { name: "connect with a scope", route: "POST /api/issues/trackers/{tracker}/connect", reply: ROW, run: (api) => api.connect("linear", { scope: "ENG", token: "fixture-token" }) },
  { name: "disconnect", route: "POST /api/issues/trackers/{tracker}/disconnect", reply: ROW, run: (api) => api.disconnect("gitlab") },
  { name: "bind", route: "POST /api/projects/{id}/issue-tracker", reply: {}, run: (api) => api.bind("p1", "gitlab", "acme/app") },
  { name: "unbind", route: "POST /api/projects/{id}/issue-tracker", reply: undefined, run: (api) => api.bind("p1", null) },
  { name: "link", route: "POST /api/threads/{id}/issue-links", reply: undefined, run: (api) => api.link("t1", REF) },
  { name: "unlink", route: "POST /api/threads/{id}/issue-links/remove", reply: undefined, run: (api) => api.unlink("t1", REF) },
  { name: "start a thread", route: "POST /api/issues/start-thread", reply: {}, run: (api) => api.startThread(REF, { message: "Start here.", project_id: "p1" }) },
  { name: "create, every field", route: "POST /api/issues/item/create", reply: DETAIL, run: (api) => api.create({ tracker: "gitlab", scope: "acme/app", title: "New", body: "Why.", labels: ["bug"], assignees: ["7"], template: "bug.md" }) },
  { name: "create, title only", route: "POST /api/issues/item/create", reply: DETAIL, run: (api) => api.create({ tracker: "github", scope: "acme/app", title: "New" }) },
  { name: "update, every field", route: "POST /api/issues/item/update", reply: DETAIL, run: (api) => api.update(REF, { title: "T", body: "B", labels: ["a"], assignees: ["7"] }) },
  { name: "update, a clear", route: "POST /api/issues/item/update", reply: DETAIL, run: (api) => api.update(REF, { labels: [], assignees: [] }) },
  { name: "state, with a close reason", route: "POST /api/issues/item/state", reply: DETAIL, run: (api) => api.setState(REF, STATE) },
  { name: "state, without one", route: "POST /api/issues/item/state", reply: DETAIL, run: (api) => api.setState(REF, { category: "open", name: "Open" }) },
  { name: "comment", route: "POST /api/issues/item/comment", reply: { id: "1", author: null, body: "Hi.", created_at: "2026-01-01T00:00:00Z" }, run: (api) => api.comment(REF, "Hi.") },
  { name: "react", route: "POST /api/issues/item/react", reply: DETAIL, run: (api) => api.react(REF, "thumbs_up", true) },
  { name: "react, taken back", route: "POST /api/issues/item/react", reply: DETAIL, run: (api) => api.react(REF, "heart", false) },
  { name: "matches", route: "GET /api/issues/matches", reply: { source: REF, source_updated_at: "2026-01-01T00:00:00Z", checked_at: "2026-01-01T00:00:00Z", candidates: [], dismissed_count: 0, missing_details: [], coverage: { status: "complete", candidates_examined: 0, failed: [], note: null } }, run: (api) => api.matches(REF) },
  { name: "dismiss match", route: "POST /api/issues/matches/dismiss", reply: undefined, run: (api) => api.dismissMatch(REF, { tracker: "gitlab", scope: "acme/app", key: "8" }) },
  { name: "undismiss match", route: "POST /api/issues/matches/undismiss", reply: undefined, run: (api) => api.undismissMatch(REF, { tracker: "gitlab", scope: "acme/app", key: "8" }) },
];

let seen: Entry[] = [];
beforeEach(() => {
  (window as unknown as { __TAURI_INTERNALS__?: unknown }).__TAURI_INTERNALS__ = { invoke: async () => "shell-key" };
});
afterEach(() => {
  delete (window as unknown as { __TAURI_INTERNALS__?: unknown }).__TAURI_INTERNALS__;
  forgetPersonKey();
  vi.unstubAllGlobals();
});

async function drive(entry: (typeof CASES)[number]): Promise<Entry> {
  let got: Entry | null = null;
  vi.stubGlobal("fetch", vi.fn(async (url: string, init: RequestInit) => {
    const parsed = new URL(url, "http://service.test");
    const failed = entry.name.includes("probe");
    got = {
      name: entry.name,
      method: init.method ?? "GET",
      route: entry.route,
      path: parsed.pathname,
      query: [...parsed.searchParams.entries()],
      body: typeof init.body === "string" ? JSON.parse(init.body) : null,
    };
    if (entry.reply === undefined) return new Response(null, { status: 204 });
    return new Response(JSON.stringify(entry.reply), { status: failed ? 400 : 200, headers: { "Content-Type": "application/json" } });
  }));
  await entry.run(createHttpIssuesApi());
  if (got === null) throw new Error(`${entry.name}: no request was sent`);
  return got;
}

it("sends exactly the requests the service's fixture lists, on the routes it names", async () => {
  seen = [];
  for (const entry of CASES) seen.push(await drive(entry));
  for (const entry of seen) expect(`${entry.method} ${entry.path.replace(/\/(gitlab|forgejo|linear)\//, "/{tracker}/").replace(/\/p1\//, "/{id}/").replace(/\/t1\//, "/{id}/")}`, entry.name).toBe(entry.route);
  if (process.env.ORBYN_UPDATE_FIXTURES === "1") writeFileSync(FIXTURE, `${JSON.stringify(seen, null, 2)}\n`);
  expect(seen).toEqual(JSON.parse(readFileSync(FIXTURE, "utf8")));
});
