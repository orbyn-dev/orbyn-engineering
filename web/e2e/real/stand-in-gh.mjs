#!/usr/bin/env node
/**
 * Answers the `gh` calls the service makes, from a JSON file, so forge routes run with
 * no network. ORBYN_GH_STATE names the file; ORBYN_GH_LOG collects each call.
 */
import { Buffer } from "node:buffer";
import { appendFileSync, readFileSync, renameSync, writeFileSync } from "node:fs";
import process from "node:process";
import { acquireForgeLock } from "./forge-lock.mjs";

const args = process.argv.slice(2);
const statePath = process.env.ORBYN_GH_STATE;

// The service runs several of these at once, and each edits one file: without the
// lock a read sees a half-written file and two edits lose one. The service kills a
// call whose request went away, so a holder that has died no longer counts.
const release = acquireForgeLock(statePath);
process.on("exit", release);
// A cancelled request ends the stand-in with a signal, which skips the exit event.
for (const signal of ["SIGTERM", "SIGINT", "SIGHUP"]) {
  process.on(signal, () => {
    release();
    process.exit(1);
  });
}

const state = JSON.parse(readFileSync(statePath, "utf8"));
appendFileSync(process.env.ORBYN_GH_LOG, `${JSON.stringify(args)}\n`);
// A spec can make the forge slow, as a real one is: the app's reading state then stays observable for a moment.
// Off by default; `{ delayMs }` is set through the service's `ghEdit(0, …)` test helper.
if (typeof state.delayMs === "number" && state.delayMs > 0) await new Promise((done) => globalThis.setTimeout(done, state.delayMs));

const save = () => {
  // A rename, so the spec's own reads never catch it half done.
  writeFileSync(`${statePath}.${process.pid}`, JSON.stringify(state));
  renameSync(`${statePath}.${process.pid}`, statePath);
};
const flag = (name) => {
  const at = args.indexOf(name);
  return at < 0 ? undefined : args[at + 1];
};
const fail = (message) => {
  process.stderr.write(`${message}\n`);
  process.exit(1);
};
const out = (value) => process.stdout.write(typeof value === "string" ? `${value}\n` : `${JSON.stringify(value)}\n`);
// A fixture may carry `repoDir`, the end of the path of the one checkout it belongs to: a folder name, or more of the path
// when two checkouts share a name. The call's working directory picks it, matched on whole path segments.
// Without one, a number has a single fixture for every repository, as before.
const callerPath = process.cwd().split("\\").join("/");
const ownedBy = (entry) => `/${callerPath}`.replace(/\/+/g, "/").endsWith(`/${String(entry.repoDir).replace(/^\/+/, "")}`);
const findPull = (number) =>
  state.pulls.find((entry) => entry.number === Number(number) && entry.repoDir !== undefined && ownedBy(entry)) ??
  state.pulls.find((entry) => entry.number === Number(number) && entry.repoDir === undefined);
const pull = (number) =>
  findPull(number) ?? fail(`GraphQL: Could not resolve to a PullRequest with the number of ${number}. (repository.pullRequest)`);

/** The fields only `gh pr view` shows, on top of a list row. */
const view = (entry) => ({
  comments: [],
  reviews: [],
  mergeable: "MERGEABLE",
  reviewRequests: (entry.reviewers ?? []).map((login) => ({ login })),
  headRefOid: "aaaaaaa",
  baseRefOid: "bbbbbbb",
  additions: 3,
  deletions: 1,
  changedFiles: entry.files?.length ?? 0,
  maintainerCanModify: false,
  autoMergeRequest: null,
  ...entry,
});

const threads = (number) => ({
  data: { repository: { pullRequest: { reviewThreads: { nodes: pull(number).threads ?? [] } } } },
});

const allThreads = () => state.pulls.flatMap((entry) => entry.threads ?? []);
/** The issues the stand-in holds, and one as `gh issue list` and `gh issue view --json` print it. */
const issues = () => state.issues ?? [];
const issue = (number) => issues().find((entry) => entry.number === Number(number)) ?? fail("GraphQL: Could not resolve to an Issue with the number of " + number + ". (repository.issue)");
/** The fields `gh issue list` and `gh issue view --json` know, as this fixture holds them. */
const ISSUE_FIELDS = ["number", "title", "url", "author", "state", "stateReason", "createdAt", "updatedAt", "closedAt", "assignees", "labels", "comments", "body", "closedByPullRequestsReferences", "reactionGroups"];
/** One issue as gh prints it: only the fields the call asked for. A name gh does not know fails the call, as real gh does. */
const issueView = (entry, requested) => {
  const fields = requested.length > 0 ? requested : ISSUE_FIELDS;
  const unknown = fields.find((name) => !ISSUE_FIELDS.includes(name));
  if (unknown) fail("Unknown JSON field: " + unknown);
  const out = {};
  const list = ["comments", "assignees", "labels", "closedByPullRequestsReferences", "reactionGroups"];
  for (const name of fields) out[name] = entry[name] === undefined ? (list.includes(name) ? [] : null) : entry[name];
  return out;
};
const commentById = (id) =>
  state.pulls.flatMap((entry) => [...(entry.issueComments ?? []), ...(entry.threads ?? []).flatMap((thread) => thread.comments.nodes)]).find((comment) => String(comment.id ?? comment.databaseId) === id);

/** One connection page as GitHub answers it: the nodes after the cursor and the pageInfo beside them. */
const connection = (name, nodes, body) => {
  // A connection may name further arguments (`writersOnly:true`), so only `first` and `after` are read.
  const call = new RegExp(`${name}\\(first:(\\d+)([^)]*)\\)`).exec(body);
  if (!call) return undefined;
  // The cursor is opaque to the service; this stand-in numbers its pages, so a fixture that
  // outgrows one page is read to the end instead of being reported as the whole list.
  const after = /after:"([^"]*)"/.exec(call[2]);
  const start = after ? Number(after[1]) : 0;
  const page = nodes.slice(start, start + Number(call[1]));
  const end = start + page.length;
  const more = end < nodes.length;
  return { pageInfo: { hasNextPage: more, endCursor: more ? String(end) : null }, nodes: page };
};

/** The reviews a fixture pull request holds: each review thread stands in for the review that left its comments. */
const reviewsOf = (entry) =>
  (entry.threads ?? []).map((thread) => ({
    state: "COMMENTED",
    author: thread.comments?.nodes?.[0]?.author ?? null,
    comments: { totalCount: thread.comments?.nodes?.length ?? 0 },
  }));

/** The fields of one pull request's batched GraphQL answer, before its review connections are paged. */
const detailsOf = (entry) => {
  const reviews = reviewsOf(entry);
  const latest = entry.latestReviews ?? reviews.filter((review) => review.author !== null).map(({ author, state }) => ({ author, state }));
  const requestedReviewers = (entry.reviewers ?? []).map((name) => ({
    requestedReviewer: name.startsWith("team/") ? { __typename: "Team", slug: name.slice(5) } : { __typename: "User", login: name },
  }));
  return {
    createdAt: entry.createdAt ?? "2026-09-01T00:00:00Z",
    // A draft has no merge state yet; every other fixture pull request merges cleanly.
    mergeable: entry.mergeable ?? (entry.isDraft ? "UNKNOWN" : "MERGEABLE"),
    comments: { totalCount: (entry.issueComments ?? []).length },
    reviews: {
      totalCount: reviews.length,
      pageInfo: { hasNextPage: false },
      nodes: reviews.map((review) => ({ comments: review.comments })),
    },
    // The opinionated reviews are paged at the asked limit, so a count above it is incomplete.
    approvals: latest.map(({ state }) => ({ state })),
    latest,
    requestedReviewers,
  };
};

/** REST and GraphQL through `gh api`. Field flags are `key=value` strings. */
function apiCall() {
  const field = (name) => {
    for (let at = 0; at < args.length - 1; at += 1) {
      if ((args[at] === "-f" || args[at] === "-F") && args[at + 1].startsWith(`${name}=`)) return args[at + 1].slice(name.length + 1);
    }
    return undefined;
  };
  if (args[1] === "user") return out({ login: state.viewer ?? "me" });
  const method = flag("-X") ?? "GET";
  const path = args.find((arg, at) => at > 0 && /^(repos|graphql|search\/|user\/starred\/)/.test(arg)) ?? "";
  if (path === "user/starred/orbyn-dev/orbyn-engineering") process.exit(state.starred ? 0 : 1);
  // The open and closed totals behind a listing (\`gh api -X GET search/issues --jq .total_count\`).
  if (path.startsWith("search/issues")) {
    const q = field("q") ?? "";
    const wanted = /is:(open|closed)\b/.exec(q)?.[1] ?? "";
    const total = (state.issues ?? []).filter((entry) => !wanted || (entry.state ?? "OPEN").toLowerCase() === wanted).length;
    return out(args.includes("--jq") ? String(total) : { total_count: total, incomplete_results: false, items: [] });
  }
  if (path === "graphql") {
    const query = field("query") ?? "";
    // GitHub's own viewed state: the files connection reads each changed file's
    // `viewerViewedState`, and the mark mutations set or clear one path. The fixture holds it as
    // `viewed: string[]`, the paths the viewer marked viewed.
    if (query.includes("ViewedFiles")) {
      if (state.rateLimited) return fail("GraphQL: API rate limit already exceeded");
      const entry = pull(field("number"));
      return out({
        data: {
          repository: {
            pullRequest: {
              id: `PR_${entry.number}`,
              files: {
                pageInfo: { hasNextPage: false, endCursor: null },
                nodes: (entry.files ?? []).map((file) => ({
                  path: file.filename,
                  viewerViewedState: (entry.viewed ?? []).includes(file.filename) ? "VIEWED" : "UNVIEWED",
                })),
              },
            },
          },
        },
      });
    }
    if (query.includes("ViewedId")) {
      if (state.rateLimited) return fail("GraphQL: API rate limit already exceeded");
      const entry = pull(field("number"));
      return out({ data: { repository: { pullRequest: { id: `PR_${entry.number}` } } } });
    }
    if (query.includes("MarkFileAsViewed") || query.includes("UnmarkFileAsViewed")) {
      if (state.rateLimited) return fail("GraphQL: API rate limit already exceeded");
      const entry = pull(String(field("id")).replace("PR_", ""));
      const path = field("path");
      const viewed = (entry.viewed ?? []).filter((name) => name !== path);
      if (query.includes("MarkFileAsViewed")) viewed.push(path);
      entry.viewed = viewed;
      save();
      return out({ data: { [query.includes("MarkFileAsViewed") ? "markFileAsViewed" : "unmarkFileAsViewed"]: { pullRequest: { id: `PR_${entry.number}` } } } });
    }
    if (query.includes("reviewRequests") || query.includes("latestReviews")) {
      // The batched details query and its review-connection follow-ups (#1544): one alias
      // `p<number>` per pull request, each connection carrying the pageInfo and counts GitHub
      // sends. A follow-up names only the connection it pages, reviewRequests or latestReviews.
      // The service reads a connection without pageInfo as an unknown one, so an answer
      // missing them leaves the row without a comment count, reviewers or merge state.
      if (state.rateLimited) return fail("GraphQL: API rate limit already exceeded");
      const aliases = [...query.matchAll(/p(\d+):pullRequest\(number:\d+\)\{/g)].map((match, at, all) => ({
        number: Number(match[1]),
        body: query.slice((match.index ?? 0) + match[0].length, all[at + 1]?.index),
      }));
      const repository = {};
      for (const { number, body } of aliases) {
        const entry = findPull(number);
        if (!entry) continue;
        const { approvals, latest, requestedReviewers, ...answer } = detailsOf(entry);
        const requests = connection("reviewRequests", requestedReviewers, body);
        if (requests) answer.reviewRequests = requests;
        const reviews = connection("latestReviews", latest, body);
        if (reviews) answer.latestReviews = reviews;
        const opinionated = connection("latestOpinionatedReviews", approvals, body);
        if (opinionated) answer.latestOpinionatedReviews = { totalCount: approvals.length, ...opinionated };
        repository[`p${number}`] = answer;
      }
      return out({ data: { viewer: { login: state.viewer ?? "me" }, repository } });
    }
    // The Issues client's own reaction queries: the issue's node id, then one add or remove of a reaction on it. The
    // fixture keeps `reactionGroups` as gh prints them (content and the count of people), which the next view reads.
    // The issue timeline the detail's Activity reads: the fixture holds the state-change nodes (`timelineNodes`) as GitHub prints them.
    if (query.includes("OrbynIssueActivity")) return out({ data: { repository: { issue: { timelineItems: { nodes: issue(field("number")).timelineNodes ?? [] } } } } });
    if (query.includes("OrbynIssueNode")) return out({ data: { repository: { issue: { id: `I_${issue(field("number")).number}` } } } });
    if (query.includes("OrbynAddReaction") || query.includes("OrbynRemoveReaction")) {
      const entry = issue(String(field("subject")).replace("I_", ""));
      const content = field("content");
      const groups = (entry.reactionGroups ?? []).filter((group) => group.content !== content);
      const before = (entry.reactionGroups ?? []).find((group) => group.content === content)?.users.totalCount ?? 0;
      const count = Math.max(0, before + (query.includes("OrbynAddReaction") ? 1 : -1));
      entry.reactionGroups = count > 0 ? [...groups, { content, users: { totalCount: count } }] : groups;
      save();
      return out({ data: { [query.includes("OrbynAddReaction") ? "addReaction" : "removeReaction"]: { reaction: { content } } } });
    }
    if (query.includes("reviewThreads")) return out(threads(field("number")));
    const thread = allThreads().find((entry) => entry.id === field("id"));
    if (thread) {
      thread.isResolved = query.includes("resolveReviewThread") && !query.includes("unresolve");
      save();
    }
    return out({ data: {} });
  }
  const local = path.replace("repos/{owner}/{repo}/", "");
  let match;
  // The Issues client names the repository's own scope in the endpoint (`repos/o/r/…`) rather than the pull requests'
  // `{owner}/{repo}` placeholders, so the candidates read and the three edit writes (#1593) are answered here from the
  // same fixture: the assignable people, one PATCH of the issue's own fields or state, and one comment POST.
  const named = /^repos\/[^/]+\/[^/]+\/(.*)$/.exec(path)?.[1] ?? "";
  const [namedRoute] = named.split("?");
  // Step watches read only the PR head and the checks for that exact commit.
  if (method === "GET" && (match = /^pulls\/(\d+)$/.exec(namedRoute)) && findPull(match[1])?.stepChecks) {
    const entry = pull(match[1]);
    return out({ number: entry.number, state: entry.state.toLowerCase(), head: { sha: entry.headRefOid }, base: { repo: { full_name: "o/r" } } });
  }
  if (method === "GET" && (match = /^commits\/([a-f0-9]{40})\/(check-runs|status)$/.exec(namedRoute))) {
    const entry = state.pulls.find((item) => item.stepChecks && item.headRefOid === match[1]);
    if (!entry) return fail("Unknown commit");
    if (entry.checksError) return fail("Could not read checks");
    if (match[2] === "status") return out({ sha: match[1], statuses: [], total_count: 0 });
    const runs = entry.stepChecks.map((check, index) => ({
      id: index + 1, head_sha: match[1], status: "completed", ...check,
    }));
    return out({ total_count: runs.length, check_runs: runs });
  }
  if (namedRoute === "assignees") return out(state.people.map((login) => ({ login })));
  // The repository's issue events feed (`repos/o/r/issues/events`, one page, newest first, as GitHub answers it) and its open
  // Dependabot alerts, both read from the fixture (`issueEvents`, `dependabotAlerts`) so a spec can grow them between passes of a
  // background listener. `issueEventsError` and `dependabotError` fail the call as real gh does (no access, alerts disabled).
  // The alerts answer as real GitHub does: cursor pages (`after`), each with a `Link: <...>; rel="next"` header when more follow
  // (printed by `gh api -i`, which the service asks for), and the `page` parameter rejected with HTTP 400.
  if (namedRoute === "issues/events" && method === "GET") {
    if (state.issueEventsError) fail(state.issueEventsError);
    return out(state.issueEvents ?? []);
  }
  if (namedRoute === "dependabot/alerts" && method === "GET") {
    if (state.dependabotError) fail(state.dependabotError);
    // Real GitHub refuses the page parameter on this feed; gh prints the headers and the message, and exits non-zero.
    if (field("page") !== undefined) {
      process.stdout.write('HTTP/2.0 400 Bad Request\r\nContent-Type: application/json\r\n\r\n{"message":"Pagination using the `page` parameter is not supported.","status":"400"}\n');
      return fail("gh: Pagination using the `page` parameter is not supported. (HTTP 400)");
    }
    const size = Number(field("per_page") ?? 30);
    // The cursor is opaque to the service; this stand-in numbers its pages (`CUR=<offset>`, percent-encoded in the link as GitHub does).
    const cursor = field("after");
    const start = cursor === undefined ? 0 : Number(/^CUR=(\d+)$/.exec(cursor)?.[1] ?? Number.NaN);
    if (!Number.isFinite(start)) {
      process.stdout.write('HTTP/2.0 400 Bad Request\r\nContent-Type: application/json\r\n\r\n{"message":"Invalid cursor","status":"400"}\n');
      return fail("gh: Invalid cursor (HTTP 400)");
    }
    const all = state.dependabotAlerts ?? [];
    const page = all.slice(start, start + size);
    const end = start + page.length;
    if (!args.includes("-i")) return out(page);
    const link = end < all.length ? `Link: <https://api.github.com/repositories/1/dependabot/alerts?per_page=${size}&state=open&after=CUR%3D${end}>; rel="next"\r\n` : "";
    return process.stdout.write(`HTTP/2.0 200 OK\r\nContent-Type: application/json\r\n${link}\r\n${JSON.stringify(page)}\n`);
  }
  // A create: one REST POST of the person's text as a JSON body. The new issue is stored as `gh issue view` reads it back and
  // answered with the REST shape the service parses.
  if (namedRoute === "issues" && method === "POST") {
    const body = JSON.parse(readFileSync(0, "utf8"));
    const number = Math.max(0, ...issues().map((entry) => entry.number)) + 1;
    const now = new Date().toISOString();
    const entry = {
      number, title: body.title, url: `https://github.com/o/r/issues/${number}`, author: { login: state.viewer ?? "me" }, state: "OPEN", stateReason: "",
      createdAt: now, updatedAt: now, closedAt: "", assignees: (body.assignees ?? []).map((login) => ({ login })),
      labels: (body.labels ?? []).map((name) => ({ name })), comments: [], body: body.body ?? "",
    };
    state.issues = [...issues(), entry];
    state.creates = [...(state.creates ?? []), body];
    save();
    return out({
      number, html_url: entry.url, title: entry.title, body: entry.body, state: "open", user: { login: state.viewer ?? "me" },
      created_at: now, updated_at: now, closed_at: null, assignees: entry.assignees, labels: entry.labels, comments: 0,
    });
  }
  // The repository's issue templates are files: a listing of `.github/ISSUE_TEMPLATE` and one base64 body per file. A
  // fixture with no `templates` has no such folder, which gh answers with its 404.
  if (namedRoute.startsWith("contents/.github/ISSUE_TEMPLATE")) {
    const templates = state.templates;
    if (!Array.isArray(templates)) return fail("gh: Not Found (HTTP 404)");
    const file = decodeURIComponent(namedRoute.slice("contents/.github/ISSUE_TEMPLATE".length).replace(/^\//, ""));
    if (file === "") return out(templates.map((one) => ({ name: one.name, path: `.github/ISSUE_TEMPLATE/${one.name}`, type: "file" })));
    const one = templates.find((entry) => entry.name === file) ?? fail("gh: Not Found (HTTP 404)");
    return out({ name: one.name, path: `.github/ISSUE_TEMPLATE/${one.name}`, type: "file", encoding: "base64", content: Buffer.from(one.content).toString("base64") });
  }
  if ((match = /^issues\/(\d+)$/.exec(namedRoute)) && method === "PATCH") {
    const entry = issue(match[1]);
    const patch = JSON.parse(readFileSync(0, "utf8"));
    // A write that fails the way real gh does while the state says so (set and cleared through `ghEdit(0, …)`, like
    // `issueListError`); nothing is stored and nothing is recorded.
    if (state.issueEditError) fail(state.issueEditError);
    // Each stored PATCH body, so a spec can tell which fields one write carried.
    state.issueEdits = [...(state.issueEdits ?? []), { number: entry.number, patch }];
    if (typeof patch.title === "string") entry.title = patch.title;
    if (typeof patch.body === "string") entry.body = patch.body;
    if (Array.isArray(patch.labels)) entry.labels = patch.labels.map((name) => ({ name }));
    if (Array.isArray(patch.assignees)) entry.assignees = patch.assignees.map((login) => ({ login }));
    if (patch.state === "open" || patch.state === "closed") {
      entry.state = patch.state.toUpperCase();
      entry.stateReason = patch.state === "closed" ? String(patch.state_reason ?? "").toUpperCase() : "";
      entry.closedAt = patch.state === "closed" ? new Date().toISOString() : "";
    }
    // GitHub moves `updatedAt` on every write, as the Issues list sorts on.
    entry.updatedAt = new Date().toISOString();
    save();
    return out({});
  }
  if ((match = /^issues\/(\d+)\/comments$/.exec(namedRoute)) && method === "POST") {
    const entry = issue(match[1]);
    const body = JSON.parse(readFileSync(0, "utf8")).body;
    const id = state.next++;
    const createdAt = new Date().toISOString();
    // Stored as `gh issue view` reads a comment back, answered with the REST shape the service parses.
    entry.comments = [...(entry.comments ?? []), { id: `IC_${id}`, author: { login: state.viewer ?? "me" }, body, createdAt }];
    save();
    return out({ id, node_id: `IC_${id}`, user: { login: state.viewer ?? "me" }, body, created_at: createdAt });
  }
  if ((match = /^issues\/(\d+)\/comments/.exec(local))) return out(pull(match[1]).issueComments ?? []);
  if ((match = /^issues\/(\d+)\/timeline/.exec(local))) return out(pull(match[1]).timeline ?? []);
  if ((match = /^pulls\/(\d+)\/files/.exec(local))) return out(pull(match[1]).files ?? []);
  if ((match = /^pulls\/(\d+)\/commits/.exec(local))) return out(pull(match[1]).commits ?? []);
  if ((match = /^commits\/(\w+)$/.exec(local))) {
    const commit = state.pulls.flatMap((entry) => entry.commits ?? []).find((entry) => entry.sha === match[1]);
    return out(commit ?? {});
  }
  if ((match = /^pulls\/(\d+)\/comments\/(\d+)\/replies/.exec(local))) {
    const thread = (pull(match[1]).threads ?? []).find((entry) => entry.comments.nodes.some((comment) => String(comment.databaseId) === match[2]));
    thread.comments.nodes.push({ databaseId: state.next++, body: field("body"), author: { login: "me" } });
    save();
    return out({});
  }
  if ((match = /^(issues|pulls)\/comments\/(\d+)\/reactions/.exec(local))) {
    const comment = commentById(match[2]);
    comment.reactions = [...(comment.reactions ?? []), field("content")];
    save();
    return out({});
  }
  if ((match = /^(issues|pulls)\/comments\/(\d+)$/.exec(local))) {
    commentById(match[2]).body = field("body");
    save();
    return out({});
  }
  if ((match = /^pulls\/(\d+)\/reviews/.exec(local))) {
    pull(match[1]).submitted = JSON.parse(readFileSync(0, "utf8"));
    save();
    return out({});
  }
  if ((match = /^pulls\/(\d+)$/.exec(local)) && method === "PATCH") {
    pull(match[1]).maintainerCanModify = field("maintainer_can_modify") === "true";
    save();
    return out({});
  }
  if (/^actions\/runs\/\d+\/approve/.test(local)) return out({});
  if (/^git\/refs\/heads\//.test(local) && method === "DELETE") return out({});
  return fail(`stand-in gh has no api answer for: ${args.join(" ")}`);
}

const route = `${args[0]} ${args[1]}`;
const signedInAccount = process.env.ORBYN_E2E_GH_ACCOUNT;
if (args[0] === "api") {
  apiCall();
  process.exit(0);
}
switch (route) {
  case "auth status":
    process.stderr.write(signedInAccount
      ? `Logged in to github.com account ${signedInAccount} (keyring)\n`
      : "Logged in to github.com\n");
    break;
  case "auth token":
    if (!signedInAccount || flag("--hostname") !== "github.com" || flag("--user") !== signedInAccount) {
      fail("No matching stand-in account");
    }
    out("fixture-only-no-access");
    break;
  case "repo create":
    state.repos.push(args[2]);
    save();
    out(`https://github.com/o/${args[2]}`);
    break;
  // The labels as the fixture holds them: a name, a real GitHub colour and a description, narrowed to the fields the
  // call asked for, as `gh label list --json` does (the Issues candidates read asks name,color; a pull request asks
  // name,description).
  case "label list": {
    const asked = (flag("--json") ?? "").split(",").map((name) => name.trim()).filter(Boolean);
    out(state.labels.map((entry) => {
      const label = typeof entry === "string" ? { name: entry } : entry;
      return asked.length === 0 ? label : Object.fromEntries(asked.filter((name) => name in label).map((name) => [name, label[name]]));
    }));
    break;
  }
  // The issue reads the service makes through `gh`: a listing with its four filters, and one issue as a detail.
  case "issue list": {
    // A listing that fails the way real gh does (its message on stderr, a non-zero exit), while the state says so.
    if (state.issueListError) fail(state.issueListError);
    const labels = args.reduce((all, arg, at) => (arg === "--label" && at + 1 < args.length ? [...all, args[at + 1]] : all), []);
    const wanted = flag("--state") ?? "open";
    const assignee = flag("--assignee");
    const search = (flag("--search") ?? "").trim();
    const words = search.split(/\s+/).filter((word) => word && !word.includes(":"));
    const unassigned = search.split(/\s+/).includes("no:assignee");
    const limit = Number(flag("--limit") ?? 30);
    const requested = (flag("--json") ?? "").split(",").map((name) => name.trim()).filter(Boolean);
    const rows = issues()
      .filter((entry) => wanted === "all" || (entry.state ?? "OPEN").toLowerCase() === wanted)
      .filter((entry) => labels.every((name) => (entry.labels ?? []).some((label) => label.name === name)))
      .filter((entry) => {
        if (!assignee) return true;
        const login = assignee === "@me" ? state.viewer ?? "me" : assignee;
        return (entry.assignees ?? []).some((who) => who.login === login);
      })
      .filter((entry) => !unassigned || (entry.assignees ?? []).length === 0)
      .filter((entry) => words.every((word) => (entry.title + " " + (entry.body ?? "")).toLowerCase().includes(word.toLowerCase())))
      .slice(0, Number.isFinite(limit) && limit > 0 ? limit : 30)
      .map((entry) => issueView(entry, requested));
    out(rows);
    break;
  }
  case "issue view": {
    const entry = issue(args[2]);
    const requested = (flag("--json") ?? "").split(",").map((name) => name.trim()).filter(Boolean);
    out(issueView(entry, requested));
    break;
  }
  case "pr list": {
    // A project whose repository cannot be read fails the call the way real gh does: its own message on stderr and a
    // non-zero exit. The service reports that in the list's per-project `failed` rows instead of failing the whole
    // read. Off by default; set and cleared through the service's `ghEdit(0, …)` helper, like `delayMs`.
    if (state.pullListError) fail(state.pullListError);
    // A fixture marked `unlisted` is reachable by number (`pr view`) but not in the list, so it cannot be auto-linked by branch.
    // Branch discovery uses --head. Returning unrelated pulls here can revive a manually removed link.
    const head = flag("--head");
    const wanted = flag("--state");
    out(state.pulls.filter((entry) => !entry.unlisted && (head === undefined || entry.headRefName === head) &&
      (wanted === "all" || entry.state.toLowerCase() === wanted)));
    break;
  }
  case "pr view": {
    // One repository's read can fail the way real gh does (its message on stderr, a non-zero exit) while the others answer:
    // `viewErrors` is a list of `{ repoDir, message }`, `repoDir` matched against the caller's folder like a fixture's. Off by
    // default; set and cleared through the service's `ghEdit(0, { viewErrors })` helper.
    const broken = (state.viewErrors ?? []).find((entry) => ownedBy(entry));
    if (broken) fail(broken.message);
    out(view(pull(args[2])));
    break;
  }
  case "pr checks":
    out(pull(args[2]).checks ?? []);
    break;
  case "pr create": {
    const number = state.next++;
    state.pulls.push({
      ...state.template,
      number,
      title: flag("--title"),
      body: flag("--body"),
      headRefName: flag("--head"),
      baseRefName: flag("--base") ?? "main",
      url: `https://github.com/o/r/pull/${number}`,
    });
    save();
    out(`https://github.com/o/r/pull/${number}`);
    break;
  }
  case "pr edit": {
    const entry = pull(args[2]);
    if (flag("--title")) entry.title = flag("--title");
    if (flag("--body") !== undefined) entry.body = flag("--body");
    if (flag("--base")) entry.baseRefName = flag("--base");
    if (flag("--add-reviewer")) entry.reviewers = [...(entry.reviewers ?? []), ...flag("--add-reviewer").split(",")];
    if (flag("--remove-reviewer")) entry.reviewers = (entry.reviewers ?? []).filter((name) => !flag("--remove-reviewer").split(",").includes(name));
    if (flag("--add-label")) entry.labels = [...entry.labels, ...flag("--add-label").split(",").map((name) => ({ name }))];
    if (flag("--remove-label")) entry.labels = entry.labels.filter((label) => !flag("--remove-label").split(",").includes(label.name));
    save();
    break;
  }
  case "pr ready":
    pull(args[2]).isDraft = args.includes("--undo");
    save();
    break;
  case "pr close":
    pull(args[2]).state = "CLOSED";
    save();
    break;
  case "pr reopen":
    pull(args[2]).state = "OPEN";
    save();
    break;
  case "pr merge":
    // The expected head is checked as GitHub does: a branch that moved on since the page was read is refused.
    if (flag("--match-head-commit") && flag("--match-head-commit") !== (pull(args[2]).headNow ?? "aaaaaaa")) {
      fail("X Pull request is not mergeable: Head branch was modified. Review and try the merge again.");
    }
    if (args.includes("--auto")) pull(args[2]).autoMergeRequest = {};
    else pull(args[2]).state = "MERGED";
    pull(args[2]).mergeBody = flag("--body");
    save();
    break;
  case "pr comment": {
    const entry = pull(args[2]);
    entry.issueComments = [...(entry.issueComments ?? []), { id: state.next++, body: flag("--body"), user: { login: "me" } }];
    save();
    break;
  }
  case "pr review":
    pull(args[2]).reviewed = args.find((arg) => /^--(approve|request-changes|comment)$/.test(arg));
    pull(args[2]).reviewBody = flag("--body");
    save();
    break;
  case "pr revert":
  case "pr update-branch":
    break;
  // The failed jobs' log of one run, as `gh run view --log-failed` prints it: the spec seeds
  // `runLogs` by run id through the service's `ghEdit(0, …)` helper, then reads it through ci_logs.
  case "run view": {
    if (!args.includes("--log-failed")) fail(`stand-in gh has no answer for: ${args.join(" ")}`);
    const log = state.runLogs?.[args[2]];
    if (typeof log !== "string") fail(`stand-in gh has no log for run ${args[2]}`);
    process.stdout.write(log);
    break;
  }
  // A re-run of only the failed jobs: the tool always sends `--failed`, and the fixture records
  // which run it was asked about so the state shows the write happened.
  case "run rerun":
    if (!args.includes("--failed")) fail(`stand-in gh has no answer for: ${args.join(" ")}`);
    state.reruns = [...(state.reruns ?? []), { run: Number(args[2]) }];
    save();
    break;
  default:
    fail(`stand-in gh has no answer for: ${args.join(" ")}`);
}
