/** mock-fixture: deterministic pull request fixtures. Never shipped. */
import { iso } from "./core.ts";

/** The Pull requests page's rows in every data state, with the details the service adds. */
const listed = (
  number: number,
  title: string,
  over: Record<string, unknown> = {},
  project = "p-app",
) => ({
  project_id: project,
  pull: {
    number,
    title,
    url: "https://github.com/orbyn-dev/orbyn-engineering/pull/" + number,
    state: "open",
    head: "feat/" + title.toLowerCase().replace(/[^a-z]+/g, "-").slice(0, 14),
    base: "main",
    author: "riley",
    draft: false,
    updated_at: iso(-240),
    labels: [],
    review_state: null,
    checks_state: "pass",
    checks: { total: 4, passing: 4, failing: 0, running: 0, failing_names: [] as string[] },
    ...over,
  },
});
/** One pull request page per state, for the screens that draw each: 201 running, 202 failed, 203 review asked of you, 204 changes requested, 205 approved, 206 conflict, 207 merged, 208 closed, 209 draft, 210 opened by the signed-in person. */
export const pageStates: Record<number, { pull: Record<string, unknown>; mergeable: string; reviewers: string[]; askedYou?: boolean }> = (() => {
  const base = (number: number, over: Record<string, unknown>, mergeable = "mergeable", reviewers = ["sam"], askedYou = false) => ({
    pull: {
      number,
      title: "Return to the page people came from",
      url: "https://github.com/orbyn-dev/orbyn-engineering/pull/" + number,
      state: "open",
      head: "fix/login",
      base: "main",
      author: "riley",
      draft: false,
      updated_at: iso(-240),
      labels: [],
      review_state: null,
      checks_state: "pass",
      checks: { total: 4, passing: 4, failing: 0, running: 0, failing_names: [] as string[] },
      ...over,
    },
    mergeable,
    reviewers,
    askedYou,
  });
  const running = { checks_state: "pending", checks: { total: 4, passing: 2, failing: 0, running: 2, failing_names: [] as string[] } };
  return {
    201: base(201, running),
    202: base(202, { checks_state: "fail", checks: { total: 4, passing: 3, failing: 1, running: 0, failing_names: ["e2e (macOS)"] } }),
    203: base(203, { review_state: "review_required" }, "mergeable", ["you"], true),
    // Changes asked of the signed-in person's own pull request: the one that needs them.
    204: base(204, { review_state: "changes_requested", author: "you" }),
    205: base(205, { review_state: "approved" }),
    206: base(206, { review_state: "approved" }, "conflicting"),
    207: base(207, { state: "merged", review_state: "approved" }),
    208: base(208, { state: "closed", review_state: "approved" }),
    209: base(209, { draft: true, ...running }, "mergeable", []),
    210: base(210, { author: "you", review_state: "review_required" }),
  };
})();
export const pageChecks = (number: number) => {
  const names = ["lint", "unit", "e2e (macOS)", "e2e (Linux)"];
  const pull = pageStates[number]?.pull as { checks?: { failing: number; running: number } } | undefined;
  return names.map((name, at) => ({
    name,
    state: pull?.checks?.failing && at === 2 ? "fail" : pull?.checks?.running && at >= 2 ? "pending" : "pass",
    url: "https://github.com/orbyn-dev/orbyn-engineering/actions/runs/" + (900 + at),
    workflow: "CI",
    description: pull?.checks?.failing && at === 2 ? "login ignores unsafe next values" : null,
  }));
};
export const pageFiles = () => [
  { path: "auth/redirect.ts", previous_path: null, status: "modified", additions: 2, deletions: 1, patch: "@@ -14,4 +14,4 @@\n export function after(req) {\n-  return \"/home\"\n+  return inside(next) ? next : \"/\"\n }", viewed: false },
  { path: "auth/redirect.test.ts", previous_path: null, status: "modified", additions: 2, deletions: 2, patch: "@@ -1,2 +1,2 @@\n-old\n+new", viewed: false },
];

export function changeBreakdown(files: { status: string; additions: number; deletions: number }[]) {
  const count = (status: string) => files.filter(file => file.status === status).length;
  return {
    files: files.length, added: count("added"), modified: count("modified"), deleted: count("deleted"), renamed: count("renamed"),
    additions: files.reduce((sum, file) => sum + file.additions, 0),
    deletions: files.reduce((sum, file) => sum + file.deletions, 0),
  };
}

/** The linked pull request's forge comments: one unresolved review thread and one resolved. */
export const pullConversation = (approval: boolean, files: { path: string }[]) => {
  if (!files.length) return { comments: [], threads: [] };
  const source = files[0]!.path;
  const test = files[files.length - 1]!.path;
  const line = approval ? 86 : 15;
  return {
    comments: [],
    threads: [
      {
        id: "th-redirect", resolved: false, path: source, line,
        comments: [{
          id: "c-redirect", kind: "review", author: "sam-reyes", body: approval ? "Are waiting requests denied when the driver exits?" : "Does inside() reject //evil.com?",
          created_at: iso(-420), path: source, line,
        }],
      },
      {
        id: "th-test", resolved: true, path: test, line: 8,
        comments: [{
          id: "c-test", kind: "review", author: "riley-chen", body: approval ? "Added a test for outstanding approvals on driver exit." : "Added the case for a protocol-relative next value.",
          created_at: iso(-360), path: test, line: 8,
        }],
      },
    ],
  };
};

export const pullList = () => [
  listed(142, "Return to the page people came from", {
    updated_at: iso(-240),
    review_state: "approved",
    checks_state: "fail",
    checks: { total: 4, passing: 3, failing: 1, running: 0, failing_names: ["e2e (macOS)"] },
  }),
  listed(139, "Project icon picker", {
    updated_at: iso(-7200),
    review_state: "changes_requested",
    checks_state: "fail",
    checks: { total: 5, passing: 2, failing: 3, running: 0, failing_names: ["e2e (macOS)", "e2e (Linux)", "docs build"] },
  }),
  listed(138, "Usage cost filters", {
    updated_at: iso(-18000),
    checks_state: "pending",
    checks: { total: 4, passing: 1, failing: 0, running: 2, failing_names: [] },
  }),
  listed(137, "Settings scoped rows", { updated_at: iso(-90000) }),
  listed(3, "Calendar feed token", {
    updated_at: iso(-100000),
    checks: { total: 4, passing: 2, failing: 0, running: 0, failing_names: [] },
  }, "p-site"),
  listed(131, "Rename workspace", {
    updated_at: iso(-180000),
    checks_state: "none",
    checks: { total: 2, passing: 0, failing: 0, running: 0, failing_names: [] },
  }),
  listed(136, "Flaky E2E shard", { updated_at: iso(-260000), checks_state: "none", checks: { total: 0, passing: 0, failing: 0, running: 0, failing_names: [] } }, "p-site"),
  listed(57, "Footer links", { updated_at: iso(-270000), draft: true, checks_state: "none", checks: undefined }),
];
export const pullDetails = () => [
  { project_id: "p-app", number: 142, created_at: iso(-86400), requested_reviewers: [{ name: "riley-chen", kind: "user" }, { name: "sam-reyes", kind: "user" }, { name: "marilyn", kind: "user" }], comment_count: 12, viewer_review_state: "approved" },
  { project_id: "p-app", number: 139, created_at: iso(-172800), requested_reviewers: [{ name: "riley-chen", kind: "user" }, { name: "sam-reyes", kind: "user" }, { name: "marilyn", kind: "user" }], comment_count: 3, viewer_review_state: "changes_requested" },
  { project_id: "p-app", number: 138, created_at: iso(-200000), requested_reviewers: [{ name: "riley-chen", kind: "user" }, { name: "sam-reyes", kind: "user" }, { name: "marilyn", kind: "user" }], comment_count: 1, viewer_review_state: "commented" },
  { project_id: "p-app", number: 137, created_at: iso(-300000), requested_reviewers: [{ name: "riley-chen", kind: "user" }, { name: "sam-reyes", kind: "user" }, { name: "marilyn", kind: "user" }], comment_count: 2, viewer_review_state: "dismissed" },
  { project_id: "p-site", number: 3, created_at: iso(-310000), requested_reviewers: [{ name: "orbyn-dev/web", kind: "team" }, { name: "sam-reyes", kind: "user" }, { name: "marilyn", kind: "user" }], comment_count: 5, viewer_review_state: "pending" },
  { project_id: "p-app", number: 131, created_at: iso(-400000), requested_reviewers: [{ name: "you", kind: "user" }, { name: "sam-reyes", kind: "user" }, { name: "marilyn", kind: "user" }], comment_count: 0, viewer_review_state: "none" },
  { project_id: "p-site", number: 136, created_at: iso(-500000), requested_reviewers: [{ name: "riley-chen", kind: "user" }, { name: "sam-reyes", kind: "user" }, { name: "marilyn", kind: "user" }], comment_count: 1, viewer_review_state: "none" },
  { project_id: "p-app", number: 203, requested_reviewers: [{ name: "you", kind: "user" }], comment_count: 3, viewer_review_state: "none" },
  { project_id: "p-app", number: 205, requested_reviewers: [], comment_count: 3, viewer_review_state: "approved", approval_count: 1 },
  { project_id: "p-app", number: 210, requested_reviewers: [{ name: "sam", kind: "user" }], comment_count: 3, viewer_review_state: "none" },
  // A forge that gives none of these: every cell shows an en dash.
  { project_id: "p-app", number: 57 },
];

export const pulls = () => [
  {
    project_id: "orbyn-engineering-app",
    pull: {
      number: 42,
      title: "Add approval timeouts",
      url: "https://example.com/pull/42",
      state: "open",
      head: "approval-timeout",
      base: "main",
      author: "dev",
      draft: false,
      updated_at: iso(-600),
      labels: ["bug"],
      review_state: "approved",
      checks_state: "passing",
    },
  },
];
