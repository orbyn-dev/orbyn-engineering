import type { HomeBotRole as BotRole } from "./botRole";

export type CrewThreadMode = "team" | "solo";
export type BotAnimMode = "subtle" | "expressive" | "off";
export type CrewWorkMode = "isolated" | "parallel";
export type WorktreeCleanup = "on_archive" | "on_complete" | "manual";
export type ProjectSetupStatus = "unconfigured" | "probing" | "proposed" | "ready" | "stale";

export interface CrewRoleConfig {
  id: string;
  role: BotRole;
  name: string;
  responsibility: string;
  provider: string;
  model: string;
  effort: "Low" | "Medium" | "High";
  isolatedWorktree: boolean;
  enabled: boolean;
}

export interface ProjectCrewProfile {
  projectId: string;
  status: ProjectSetupStatus;
  useGlobalDefaults: boolean;
  workMode: CrewWorkMode;
  maxParallelBots: number;
  checks: string[];
  roles: CrewRoleConfig[];
  staleReasons?: string[];
  defaultThreadMode?: CrewThreadMode | null;
}

export interface CrewGlobalDefaults {
  defaultThreadMode: CrewThreadMode;
  autoSetupProjects: boolean;
  botAnimations: BotAnimMode;
  maxParallelBots: number;
  turnLimit: number;
  worktreeCleanup: WorktreeCleanup;
  roles: CrewRoleConfig[];
}
