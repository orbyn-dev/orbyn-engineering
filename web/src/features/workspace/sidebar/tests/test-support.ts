import type { Project, Thread } from "../../../../api/types";
import type { ThreadLifecycle } from "../../../../generated/ThreadLifecycle";
import { makeLifecycle } from "../../../../test-support";

export { makeLifecycle };

export const makeSidebarProject = (id = "p1", name = "Alpha", patch: Partial<Project> = {}): Project => ({
  id,
  name,
  path: `/code/${name.toLowerCase()}`,
  trusted: true,
  is_git: true,
  created_at: "2026-01-01T00:00:00Z",
  managed: false,
  scratch: false,
  ...patch,
});

export const makeSidebarThread = (patch: Partial<Thread> = {}, life: Partial<ThreadLifecycle> = {}): Thread => ({
  id: "t1",
  project_id: "p1",
  title: "Fix login",
  engine: "claude",
  model: null,
  cwd: "/code/alpha",
  worktree: null,
  skill_profile: null,
  active_run: null,
  last_run_state: null,
  created_at: "2020-01-01T00:00:00Z",
  updated_at: "2020-01-01T00:00:00Z",
  scratch: false,
  lifecycle: makeLifecycle(life),
  ...patch,
});
