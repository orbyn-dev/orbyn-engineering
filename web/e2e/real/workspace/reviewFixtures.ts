import type { PullFixture } from "../service";

export const PATCH = "@@ -1,2 +1,3 @@\n keep\n-old\n+new\n+more";
export const fixtures: PullFixture[] = [
  {
    number: 1,
    title: "First layer",
    changedFiles: 2,
    createdAt: "2026-08-01T00:00:00Z",
    body: "Why this exists.",
    headRefName: "feat-one",
    baseRefName: "main",
    author: { login: "ada" },
    labels: [{ name: "bug" }],
    reviewDecision: "APPROVED",
    statusCheckRollup: [{ conclusion: "SUCCESS", status: "COMPLETED" }],
    checks: [
      { name: "unit", state: "SUCCESS", bucket: "pass", link: "https://example.com/1", workflow: "CI", description: "" },
      { name: "fork", state: "PENDING", bucket: "pending", link: "https://github.com/o/r/actions/runs/555", workflow: "CI", description: "Awaiting approval" },
    ],
    issueComments: [{ id: 11, body: "Looks close.", user: { login: "grace" }, created_at: "2026-10-01T00:00:00Z" }],
    threads: [
      {
        id: "T_1",
        isResolved: false,
        path: "src/a.ts",
        line: 2,
        comments: { nodes: [{ databaseId: 21, body: "Rename this.", author: { login: "grace" }, createdAt: "2026-10-01T00:00:00Z" }] },
      },
    ],
    timeline: [
      { id: 31, event: "labeled", actor: { login: "ada" }, created_at: "2026-10-01T00:00:00Z" },
      { id: 32, event: "reviewed", user: { login: "grace" }, submitted_at: "2026-10-02T00:00:00Z" },
    ],
    files: [
      { filename: "src/a.ts", status: "modified", additions: 2, deletions: 1, patch: PATCH },
      { filename: "src/b.ts", status: "added", additions: 1, deletions: 0, patch: "@@ -0,0 +1 @@\n+b" },
    ],
    // GitHub's own state: the viewer marked the first file viewed on GitHub itself.
    viewed: ["src/a.ts"],
    commits: [
      {
        sha: "a1b2c3d4e5f6",
        commit: { message: "Rename the helper\n\nWith more detail.", committer: { date: "2026-10-01T00:00:00Z" } },
        author: { login: "ada" },
        files: [{ filename: "src/a.ts", status: "modified", additions: 2, deletions: 1, patch: PATCH }],
      },
      {
        sha: "f6e5d4c3b2a1",
        commit: { message: "Add the second file", committer: { date: "2026-10-02T00:00:00Z" } },
        author: { login: "grace" },
        files: [{ filename: "src/b.ts", status: "added", additions: 1, deletions: 0, patch: "@@ -0,0 +1 @@\n+b" }],
      },
    ],
  },
  { number: 2, title: "Second layer", createdAt: "2026-08-02T00:00:00Z", headRefName: "feat-two", baseRefName: "feat-one", isDraft: true, author: { login: "grace" }, labels: [{ name: "docs" }] },
  // The viewer is asked to review it, so its page offers the review.
  { number: 3, title: "Unrelated fix", createdAt: "2026-08-03T00:00:00Z", headRefName: "fix-three", author: { login: "ada" }, reviewers: ["me"] },
  { number: 4, title: "Old idea", createdAt: "2026-08-04T00:00:00Z", headRefName: "old-four", state: "CLOSED", author: { login: "ada" } },
  { number: 5, title: "Shipped work", createdAt: "2026-08-05T00:00:00Z", headRefName: "shipped-five", state: "MERGED", author: { login: "ada" } },
  {
    number: 6,
    title: "Marked later",
    createdAt: "2026-08-06T00:00:00Z",
    headRefName: "feat-six",
    state: "MERGED",
    author: { login: "ada" },
    files: [
      { filename: "src/g.ts", status: "modified", additions: 2, deletions: 1, patch: PATCH },
      { filename: "src/h.ts", status: "added", additions: 1, deletions: 0, patch: "@@ -0,0 +1 @@\n+h" },
    ],
  },
];
