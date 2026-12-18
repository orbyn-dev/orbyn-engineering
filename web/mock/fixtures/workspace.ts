/** mock-fixture: deterministic diffs, filesystem tree, and workspace status fixtures. Never shipped. */
import type { AgUiEvent, FileDiff, Project, RunState, Thread, UpdateStatus, WireThreadEvent, WorkspaceStatus } from "../../src/api/types.ts";
import { T0 } from "./core.ts";
import { assistant, reasoning, user } from "./logs.ts";

export const diffs: Record<string, FileDiff[]> = {
  "t-approval": [
    {
      path: "crates/orbyn-core/src/approvals.rs",
      status: "modified",
      additions: 14,
      deletions: 2,
      patch: `@@ -84,8 +84,20 @@ impl Approvals {
     /// Expires every open approval for a run and denies the engine.
-    pub fn expire_open(&self, run: RunId) {
-        self.store.expire(run);
+    pub fn expire_open(&self, run: RunId) -> Result<usize> {
+        let expired = self.store.expire_pending(run)?;
+        for approval in &expired {
+            self.notify_denied(approval)?;
+        }
+        Ok(expired.len())
     }
+
+    fn notify_denied(&self, approval: &Approval) -> Result<()> {
+        self.waiters
+            .take(&approval.id)
+            .map_or(Ok(()), |waiter| waiter.send(Decision::Deny))
+    }
 
     pub fn decide(&self, id: &ApprovalId, allow: bool) -> Result<Outcome> {
         self.store.compare_and_set(id, Pending, allow.into())
`,
    },
    {
      path: "crates/orbyn-core/src/run_owner.rs",
      status: "modified",
      additions: 6,
      deletions: 1,
      patch: `@@ -212,7 +212,12 @@ impl RunOwner {
     async fn on_driver_exit(&mut self, status: ExitStatus) -> Result<()> {
-        self.finish(status.into()).await
+        // Open approvals must not outlive the process that asked.
+        self.approvals.expire_open(self.run_id)?;
+        self.finish(status.into()).await
     }
`,
      // One hunk, fully in the index: the Changes tab turns Revert hunk and Edit a line off for it.
      hunk_staging: ["staged"],
    },
    {
      path: "crates/orbyn-core/tests/approval_expiry_with_a_long_test_file_name_to_check_row_wrapping.rs",
      status: "added",
      additions: 22,
      deletions: 0,
      patch: `@@ -0,0 +1,22 @@
+use orbyn_core::testing::harness;
+
+#[tokio::test]
+async fn driver_exit_expires_open_approvals() {
+    let run = harness().await.start_run().await;
+    let approval = run.request_approval("cargo test").await;
+    run.kill_driver().await;
+    assert_eq!(approval.state().await, ApprovalState::Expired);
+}
`,
    },
  ],
  "t-done": [],
};

export const fsTree: Record<string, { parent: string | null; entries: { name: string; is_git?: boolean }[] }> = {
  "/Users/dev": {
    parent: "/Users",
    entries: [{ name: "code" }, { name: "Documents" }, { name: "Downloads" }],
  },
  "/Users": { parent: "/", entries: [{ name: "dev" }, { name: "Shared" }] },
  "/": { parent: null, entries: [{ name: "Users" }, { name: "opt" }] },
  "/Users/dev/code": {
    parent: "/Users/dev",
    entries: [
      { name: "orbyn-engineering-app", is_git: true },
      { name: "marketing-site", is_git: true },
      { name: "payments-service", is_git: true },
      { name: "scratch" },
    ],
  },
};

/** The frozen comparison state: six recent threads, one working, 43 settled. */
export function referenceState(now: number) {
  const ago = (seconds: number) => new Date(now - seconds * 1000).toISOString();
  const project = (id: string, name: string): Project => ({
    id,
    name,
    path: `/Users/dev/code/${name}`,
    trusted: true,
    is_git: true,
    managed: false,
    scratch: false,
    created_at: ago(864000),
  });
  const refProjects = [project("rp-1", "draftdesk"), project("rp-2", "orbitkit"), project("rp-3", "ledgerline")];
  const row = (
    id: string,
    projectId: string,
    title: string,
    branch: string,
    seconds: number,
    state: RunState = "completed",
  ): Thread => ({
    id,
    project_id: projectId,
    title,
    engine: "claude",
    model: "Opus 5.5",
    cwd: `/Users/dev/code/${projectId}`,
    worktree: { path: `/Users/dev/code/${projectId}-wt/${branch}`, branch, base: "main" },
    scratch: false,
    skill_profile: null,
    active_run: null,
    last_run_state: state,
    created_at: ago(seconds + 600),
    updated_at: ago(seconds),
  });
  const started = ago(25);
  const active: Thread = {
    ...row("rt-active", "rp-1", "Add Archive Export For Drafts", "main", 18, "running"),
    active_run: { id: "rr-active", thread_id: "rt-active", state: "running", error: null, started_at: started, ended_at: null },
  };
  const refThreads: Thread[] = [
    row("rt-1", "rp-1", "Offline drafts and sync status page do", "dev/offline-drafts-sync", 7 * 60),
    row("rt-2", "rp-1", "Require sign-in before exporting", "dev/require-sign-in-export", 29 * 60),
    row("rt-3", "rp-2", "Built-in Log Viewer Filters", "dev/log-viewer-filters", 3700),
    row("rt-4", "rp-3", "Reserve ledgerline on npm for pre-release", "main", 7300),
    row("rt-5", "rp-1", "Dark Theme Report Polish", "dev/dark-report", 4 * 3600),
    row("rt-6", "rp-3", "Disk and memory check", "dev/health", 90),
    active,
    ...Array.from({ length: 43 }, (_, at) =>
      row(`rt-old-${at}`, at % 2 ? "rp-2" : "rp-3", `Settled task ${at + 1}`, "main", 2 * 86400 + at * 3600),
    ),
  ];
  const tool = (id: string, name: string): AgUiEvent => ({ type: "TOOL_CALL_START", toolCallId: id, toolCallName: name });
  const at = (seconds: number, event: AgUiEvent, seq: number): WireThreadEvent => ({
    seq,
    thread_id: "rt-active",
    run_id: "rr-active",
    ts: ago(seconds),
    event,
  });
  const events: AgUiEvent[] = [
    { type: "RUN_STARTED", threadId: "rt-active", runId: "rr-active" },
    ...user("ru1", "Add archive export to drafts with 4 parallel tasks"),
    ...reasoning("rr1", "Four independent pieces can run at the same time."),
    tool("rc1", "Export button"),
    tool("rc2", "Archive API"),
    tool("rc3", "Archive tests"),
    tool("rc4", "Archive docs"),
    ...assistant("ra1", "Okay, starting the four export tasks."),
  ];
  const stamps = [45, 45, 45, 45, 39, 35, 30, 25, 23, 21, 19, 18, 18, 18];
  const log = events.map((event, index) => at(stamps[index] ?? 18, event, index + 1));
  return { projects: refProjects, threads: refThreads, logs: { "rt-active": log } as Record<string, WireThreadEvent[]> };
}

const rev = (seed: string) => `${seed}0c1d2e3f4a5b6c7d8e9f0a1b2c3d4e5f6a7b`.slice(0, 40);

export const incoming = [
  { sha: rev("a1b2c3d"), subject: "Add statechart review guidance" },
  { sha: rev("d4e5f6a"), subject: "Tighten worktree cleanup rules" },
];

export function workspaceStatus(list: Project[], configured = true): WorkspaceStatus {
  return {
    configured,
    default_url: "https://example.com/orbyn/skills.git",
    library: configured
      ? {
          path: "/Users/dev/Library/Application Support/Orbyn/workspace",
          adopted: false,
          revision: rev("8ede3c4"),
          branch: "main",
          dirty: false,
          dirty_files: [],
          upstream: "origin/main",
          ahead: 0,
          behind: 2,
          previous_revision: rev("51fa223"),
          native_skills: true,
          problem: null,
        }
      : null,
    targets: list.map((project, at) => ({
      project_id: project.id,
      path: project.path,
      git_root: project.path,
      revision: rev(at === 0 ? "c16b80a" : "85a1821"),
      branch: "main",
      dirty: at === 1,
      worktrees:
        at === 0
          ? [
              {
                path: "/Users/dev/code/orbyn-engineering-app-wt/approval-timeout",
                branch: "approval-timeout",
                revision: rev("9c8d7e6"),
                dirty: false,
              },
            ]
          : [],
      instructions: ["AGENTS.md"],
      same_name_skills: at === 0 ? ["tdd"] : [],
      problem: null,
    })),
  };
}


/**
 * Packaged build with no update channel (R31/R32): app 0.1.0, no release manifest, nothing to
 * install, engines and library current. `legacy` reproduces the R31 shape before W10 exposed the
 * flag: `unconfigured:false`, blocked_reason "Orbyn is up to date.", top-level error "This build
 * has no update channel.". The UI treats both shapes as no-channel; neither means "up to date".
 */
export function noChannelUpdates({ legacy = false }: { legacy?: boolean } = {}): UpdateStatus {
  const base = updateStatus(0);
  return {
    ...base,
    checked_at: new Date(T0 - 60_000).toISOString(),
    error: "This build has no update channel.",
    engines: base.engines.map((engine) => ({
      ...engine, current: null as unknown as string, latest: null, support: "unknown" as const, can_apply: false, blocked_reason: "This engine is up to date.",
    })),
    library: {
      current: rev("3a806e8"), latest: null, behind: 0, ahead: 0, dirty: false, incoming: [], can_apply: false,
      blocked_reason: "The library is up to date.",
    },
    app: {
      current: "0.1.0", latest: null, notes: null, mode: "desktop", phase: "idle", release_id: null as unknown as string | undefined, operation: 0,
      can_apply: false, blocked_reason: legacy ? "Orbyn is up to date." : "This build has no update channel.", unconfigured: !legacy,
    },
  };
}

export function updateStatus(behind: number): UpdateStatus {
  return {
    checked_at: new Date(T0 - 600_000).toISOString(),
    error: null,
    engines: [
      { id: "claude", current: "2.1.14", latest: "2.1.20", support: "tested", can_apply: true, blocked_reason: null },
      { id: "codex", current: "0.58.0", latest: "0.58.0", support: "untested", can_apply: false, blocked_reason: null },
    ],
    library: {
      current: rev("8ede3c4"),
      latest: rev("a1b2c3d"),
      behind,
      ahead: 0,
      dirty: false,
      incoming: behind > 0 ? incoming : [],
      can_apply: true,
      blocked_reason: null,
    },
    app: {
      current: "0.1.0",
      latest: "0.2.0",
      notes: "## Changes\n\n- Faster thread loading\n- Fixes terminal resize on Windows",
      mode: "desktop",
      phase: "available",
      release_id: "fixture-release-1",
      operation: 0,
      can_apply: true,
      blocked_reason: null,
      unconfigured: false,
    },
  };
}
