import type { EngineStatus, Project, Thread } from "../../../api/types";

export function makeTestProject(patch: Partial<Project> = {}): Project {
  return {
    id: "p-site",
    name: "Site",
    path: "/repo/site",
    trusted: true,
    is_git: true,
    created_at: "2026-12-08T00:00:00Z",
    managed: false,
    scratch: false,
    ...patch,
  };
}

export function makeClaudeEngine(permissionModes: string[] = ["supervised"]): EngineStatus {
  return {
    id: "claude",
    name: "Claude Code",
    tier: "managed",
    installed: true,
    auth: "logged_in",
    capabilities: {
      managed: true,
      approvals: true,
      permission_modes: permissionModes,
      skill_delivery: [],
      streaming: true,
      resume: true,
      mcp: true,
      sandbox: true,
      goal_control: false,
      decline_feedback: true,
    },
  } as unknown as EngineStatus;
}

export function makeTestThread(patch: Partial<Thread> = {}, visitedAt: string | null = null): Thread {
  const { lifecycle, ...rest } = patch;
  return {
    id: "t-conn",
    project_id: "p-conn",
    title: "Connection test thread",
    engine: "claude",
    model: null,
    cwd: "/repo/conn",
    worktree: null,
    skill_profile: null,
    active_run: null,
    last_run_state: null,
    scratch: false,
    created_at: "2026-12-08T08:00:00Z",
    updated_at: "2026-12-08T08:59:35.408251Z",
    lifecycle: {
      pinned_at: null,
      archived_at: null,
      settled_at: null,
      snoozed_until: null,
      unread: false,
      auto_settle: null,
      position: 0,
      parent_thread_id: null,
      relation: null,
      permission_mode: "supervised",
      ...(visitedAt !== null ? { visited_at: visitedAt } : {}),
      ...lifecycle,
    },
    ...rest,
  };
}
