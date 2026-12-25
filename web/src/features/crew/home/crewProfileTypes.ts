import type { BotFaceStyle } from "../bot-faces";
import type { ChiefCommsMode } from "../../../generated/ChiefCommsMode";
import type { CrewBotConfig } from "../../../generated/CrewBotConfig";
import type { CrewExecutionPolicy } from "../../../generated/CrewExecutionPolicy";
import type { HomeBotRole as BotRole } from "./botRole";

export type { BotFaceStyle, ChiefCommsMode, CrewExecutionPolicy };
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
  // The setup table edits style, but must retain any custom face and skill binding.
  savedFace?: Pick<CrewBotConfig, "face_shape" | "face_color">;
  sunglasses?: boolean;
  skillProfile?: string;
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
  detectedStack?: string[];
  roles: CrewRoleConfig[];
  staleReasons?: string[];
  defaultThreadMode?: CrewThreadMode | null;
  /** Optional per-project override for Chief of Staff communication mode (`null`/absent inherits global). */
  chiefCommsMode?: ChiefCommsMode | null;
  turnLimit?: number;
  /** Saved project execution policy; absent/null is the legacy state, unknown versions/modes are preserved read-only. */
  executionPolicy?: CrewExecutionPolicy | null;
  /** Separate Chief wake ceiling; absent/null means legacy (resolved from the saved turn limit until saved). */
  chiefWakeCeiling?: number | null;
  worktreeCleanup?: WorktreeCleanup;
}

export interface CrewGlobalDefaults {
  defaultThreadMode: CrewThreadMode;
  chiefCommsMode: ChiefCommsMode;
  autoSetupProjects: boolean;
  botAnimations: BotAnimMode;
  defaultFaceStyle: BotFaceStyle;
  /** True once the user or backend explicitly set `defaultFaceStyle`, preventing legacy unversioned `baby_boss` migration from overwriting it. */
  defaultFaceStyleExplicit?: boolean;
  maxParallelBots: number;
  turnLimit: number;
  worktreeCleanup: WorktreeCleanup;
  roles: CrewRoleConfig[];
}
