import type { BotFaceStyle } from "../bot-faces";
import type { HomeBotRole as BotRole } from "./botRole";

export type { BotFaceStyle };
export type CrewEffort = "Default" | "Low" | "Medium" | "High" | "Extra high" | "Max";
export type CrewThreadMode = "team" | "solo";
export type BotAnimMode = "subtle" | "expressive" | "off";
export type CrewWorkMode = "isolated" | "parallel";
export type WorktreeCleanup = "on_archive" | "on_complete" | "manual";
export type ProjectSetupStatus = "unconfigured" | "probing" | "proposed" | "ready" | "stale";

export interface CrewRoleConfig {
  id: string;
  role: BotRole;
  faceStyle: BotFaceStyle;
  name: string;
  responsibility: string;
  provider: string;
  model: string;
  effort: CrewEffort;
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
  turnLimit?: number;
  worktreeCleanup?: WorktreeCleanup;
}

export interface CrewGlobalDefaults {
  defaultThreadMode: CrewThreadMode;
  autoSetupProjects: boolean;
  botAnimations: BotAnimMode;
  defaultFaceStyle: BotFaceStyle;
  maxParallelBots: number;
  turnLimit: number;
  worktreeCleanup: WorktreeCleanup;
  roles: CrewRoleConfig[];
}
