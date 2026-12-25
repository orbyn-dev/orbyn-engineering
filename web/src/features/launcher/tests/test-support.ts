import type { Approval, Project, RunState, Thread } from "../../../api/types";

export const NOW = new Date("2026-12-06T14:32:00Z").getTime();
export const minsAgo = (m: number) => new Date(NOW - m * 60_000).toISOString();

export const makeProject = (id: string, name: string): Project => ({
  id,
  name,
  path: `/repo/${name}`,
  trusted: true,
  is_git: true,
  created_at: "2026-11-01T00:00:00Z",
  managed: false,
  scratch: false,
});

export const makeThread = (
  id: string,
  title: string,
  projectId: string,
  updatedAt: string,
  runState: RunState | null,
  lastRunState: RunState | null = null,
): Thread => ({
  id,
  project_id: projectId,
  title,
  engine: "codex",
  model: null,
  cwd: "/repo",
  worktree: null,
  skill_profile: null,
  active_run: runState
    ? { id: `r-${id}`, thread_id: id, state: runState, error: null, started_at: updatedAt, ended_at: null }
    : null,
  last_run_state: lastRunState,
  created_at: updatedAt,
  updated_at: updatedAt,
  scratch: false,
});

export const makeApproval = (threadId: string, summary = "Approve"): Approval => ({
  id: `a-${threadId}`,
  thread_id: threadId,
  run_id: `r-${threadId}`,
  kind: "command",
  summary,
  detail: {},
  state: "pending",
  decided_by: null,
  decided_at: null,
  created_at: minsAgo(2),
  via: null,
});
