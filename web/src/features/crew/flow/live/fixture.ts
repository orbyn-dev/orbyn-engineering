import type { FlowTaskArtifacts } from "../../../../generated/FlowTaskArtifacts";
import type { FlowTaskArtifactDiff } from "../../../../generated/FlowTaskArtifactDiff";
import type { FlowTaskGates } from "../../../../generated/FlowTaskGates";

const COMMIT = "a41c9e2c0ffee0123456789abcdef0123456789a";
const BASE = "0b1e5f00c0ffee0123456789abcdef0123456789b";

/** One task's checks, artifacts and diff: two checks, one naming an artifact, and a change pinned to its base commit. */
export function taskArtifacts(over: Partial<FlowTaskArtifacts> = {}): FlowTaskArtifacts {
  return {
    crew: "crew-redirect",
    task: "task-redirect",
    checks: [
      { id: "check-1", kind: "test", task: "task-redirect", outcome: "pass", exit_code: 0, duration_ms: 4000, commit: COMMIT, artifacts: [{ kind: "log", name: "pnpm-test-auth.log", hash: "sha256:7e1c4b94a" }] },
      { id: "check-2", kind: "lint", task: "task-redirect", outcome: "fail", exit_code: 1, duration_ms: 22000, commit: COMMIT, artifacts: [] },
    ],
    diff: {
      base: BASE,
      files: [
        { path: "auth/redirect.ts", status: "modified", added: 12, removed: 3 },
        { path: "auth/redirect.test.ts", status: "modified", added: 6, removed: 1 },
      ],
      files_total: 2,
      added: 18,
      removed: 4,
      truncated: false,
    },
    diff_absent: null,
    author: "worker-01",
    branch: "crew/redirect-fix",
    finished: false,
    truncated: false,
    ...over,
  };
}

/** The same read with a pruned artifact: the hash stays in the evidence, while the local blob was pruned. */
export function prunedTaskArtifacts(
  reason: "retention" | "manual" = "retention",
  prunedAt = "2026-10-28T12:00:00Z",
  over: Partial<FlowTaskArtifacts> = {},
): FlowTaskArtifacts {
  return taskArtifacts({
    finished: true,
    checks: [
      {
        id: "check-1",
        kind: "test",
        task: "task-redirect",
        outcome: "pass",
        exit_code: 0,
        duration_ms: 4000,
        commit: COMMIT,
        artifacts: [
          {
            kind: "log",
            name: "pnpm-test-auth.log",
            hash: "sha256:7e1c4b94a",
            pruned_at: prunedAt,
            pruned_reason: reason,
          },
        ],
      },
    ],
    ...over,
  });
}

/** The same read answered empty: no check ran, and the task has no checkout to read a change from. */
export function emptyTaskArtifacts(over: Partial<FlowTaskArtifacts> = {}): FlowTaskArtifacts {
  return taskArtifacts({ checks: [], diff: null, diff_absent: "no_checkout", truncated: false, ...over });
}

/** One task's pinned read-only unified diff (`base..checked_commit`) matching `head`. */
export function taskArtifactDiff(over: Partial<FlowTaskArtifactDiff> = {}): FlowTaskArtifactDiff {
  return {
    crew: "crew-redirect",
    task: "task-redirect",
    base: BASE,
    checked_commit: COMMIT,
    head: COMMIT,
    head_absent: null,
    diff_absent: null,
    author: "worker-01",
    branch: "crew/redirect-fix",
    lease: ["auth/**"],
    files_total: 2,
    added: 2,
    removed: 1,
    files: [
      {
        path: "auth/redirect.ts",
        status: "modified",
        added: 2,
        removed: 1,
        binary: false,
        patch: [
          "diff --git a/auth/redirect.ts b/auth/redirect.ts",
          "--- a/auth/redirect.ts",
          "+++ b/auth/redirect.ts",
          "@@ -10,3 +10,4 @@ export function safeNext(next: string | null) {",
          "-  return next ?? \"/\";",
          "+  if (!next || !next.startsWith(\"/\") || next.startsWith(\"//\")) return \"/\";",
          "+  return next;",
          " }",
        ].join("\n"),
      },
      {
        path: "auth/icon.png",
        status: "added",
        added: 0,
        removed: 0,
        binary: true,
        patch: "",
      },
    ],
    truncated: false,
    ...over,
  };
}

/** One finished task's gate provenance rows: code, person, confirmed finding, and review lane. */
export function taskGates(over: Partial<FlowTaskGates> = {}): FlowTaskGates {
  return {
    crew: "crew-redirect",
    task: "task-redirect",
    finished: true,
    truncated: false,
    gates: [
      { stage: "checks", rule: "Checks", decider: "code", outcome: "pass", commit: COMMIT, lane: null, reason: "3 of 3 checks ran on the commit and passed", at: "2026-11-07T14:10:00Z" },
      { stage: "checks", rule: "Checks", decider: "person", outcome: "pass", commit: null, lane: null, reason: "A person checked this, and it holds.", at: "2026-11-07T14:20:00Z" },
      { stage: "finding_check", rule: "Finding check", decider: "finding", outcome: "confirmed", commit: COMMIT, lane: null, reason: "A repro failed on the commit, so the finding blocks.", at: "2026-11-07T14:25:00Z" },
      { stage: "review", rule: "Review · security (repo rule, locked)", decider: "code", outcome: "pass", commit: COMMIT, lane: "security", reason: "This lane read the current head and no finding holds it.", at: "2026-11-07T14:30:00Z" },
    ],
    ...over,
  };
}

/** The same gates while the task still runs: a reason the service leaked for a task that is not over. */
export function unfinishedTaskGates(over: Partial<FlowTaskGates> = {}): FlowTaskGates {
  const base = taskGates();
  return taskGates({
    finished: false,
    gates: base.gates.map((gate) => ({ ...gate, reason: "A reason for a task that is not over" })),
    ...over,
  });
}
