import type { EngineStatus, PermissionMode, Project, Thread } from "../../../api/types";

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

export function makeTestEngine(
  patch: Partial<Omit<EngineStatus, "capabilities">> & {
    capabilities?: Partial<EngineStatus["capabilities"]>;
  } = {},
): EngineStatus {
  const { capabilities, ...rest } = patch;
  return {
    id: "claude",
    name: "Claude Code",
    tier: "native",
    installed: true,
    path: null,
    version: null,
    auth: "logged_in",
    installer: "unknown",
    latest: null,
    support: "tested",
    update_command: null,
    manual_hint: null,
    sign_in_command: null,
    updating: false,
    problem: null,
    capabilities: {
      streaming: true,
      approvals: true,
      resume: true,
      mcp: true,
      sandbox: true,
      managed: true,
      skill_delivery: [],
      goal_control: false,
      decline_feedback: true,
      permission_modes: ["supervised"],
      background_tasks: false,
      stop_task: false,
      steer: false,
      fork: false,
      revert: false,
      ...capabilities,
    },
    ...rest,
  };
}

export function makeClaudeEngine(permissionModes: PermissionMode[] = ["supervised"]): EngineStatus {
  return makeTestEngine({ capabilities: { permission_modes: permissionModes } });
}

export function makeTestThread(
  patch: Partial<Omit<Thread, "lifecycle">> & {
    lifecycle?: Partial<NonNullable<Thread["lifecycle"]>>;
  } = {},
  visitedAt: string | null = null,
): Thread {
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
