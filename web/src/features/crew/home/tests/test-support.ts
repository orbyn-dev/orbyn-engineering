import type { EngineModels, EngineStatus } from "../../../../api/types";
import type { EngineCapabilities } from "../../../../generated/EngineCapabilities";

const DEFAULT_CAPABILITIES: EngineCapabilities = {
  streaming: true,
  approvals: true,
  resume: true,
  mcp: true,
  sandbox: true,
  managed: true,
  skill_delivery: [],
  goal_control: false,
  decline_feedback: false,
  permission_modes: [],
  background_tasks: false,
  stop_task: false,
  steer: false,
  fork: false,
  revert: false,
};

export const makeEngineStatus = (id: string, name: string, installed = true): EngineStatus => ({
  id,
  name,
  tier: "native",
  installed,
  path: installed ? `/usr/local/bin/${id}` : null,
  version: installed ? "1.0.0" : null,
  auth: "logged_in",
  installer: "npm",
  latest: null,
  support: "tested",
  update_command: null,
  manual_hint: null,
  sign_in_command: null,
  updating: false,
  problem: null,
  capabilities: DEFAULT_CAPABILITIES,
});

export const makeCodexCatalog = (defaultEffort: "medium" | "high" = "medium"): EngineModels => ({
  favorites: [],
  engine: "codex",
  source: "engine",
  fallback: false,
  error: null,
  checked_at: "2026-12-08T00:00:00Z",
  models: [
    {
      id: "gpt-5.3-codex",
      label: "GPT-5.3 Codex",
      description: null,
      is_default: true,
      custom: false,
      options: [
        {
          id: "effort",
          label: "Effort",
          values: [
            { id: "low", label: "Low", default: false },
            { id: "medium", label: "Medium", default: defaultEffort === "medium" },
            { id: "high", label: "High", default: defaultEffort === "high" },
            { id: "xhigh", label: "Extra high", default: false },
          ],
        },
      ],
    },
  ],
});

export const opencodeCatalog: EngineModels = {
  favorites: [],
  engine: "opencode",
  source: "engine",
  fallback: false,
  error: null,
  checked_at: "2026-12-08T00:00:00Z",
  models: [
    {
      id: "opencode/big-pickle",
      label: "Big Pickle",
      description: null,
      is_default: true,
      custom: false,
      options: [],
    },
  ],
};
