import type { ComponentType } from "react";
import type { EngineStatus } from "../../../generated/EngineStatus";
import { Frame } from "../shared/Frame";
import type { BoardFrameId } from "./names";
import { ReviewerPicker } from "./ReviewerPicker";

const baseCapabilities = (managed: boolean): EngineStatus["capabilities"] => ({
  streaming: true,
  approvals: managed,
  resume: true,
  mcp: true,
  sandbox: managed,
  managed,
  skill_delivery: [],
  goal_control: false,
  decline_feedback: false,
  permission_modes: ["supervised", "auto_edits"],
  background_tasks: false,
  stop_task: false,
  steer: false,
  fork: false,
  revert: false,
});

const sample = (id: string, name: string, over: Partial<EngineStatus> = {}): EngineStatus => ({
  id,
  name,
  tier: "native",
  capabilities: baseCapabilities(true),
  installed: true,
  path: `/usr/local/bin/${id}`,
  version: "1.0.0",
  auth: "logged_in",
  installer: "unknown",
  latest: null,
  support: "tested",
  update_command: null,
  manual_hint: null,
  sign_in_command: null,
  updating: false,
  problem: null,
  ...over,
});

const PREVIEW_ENGINES: EngineStatus[] = [
  sample("claude", "Claude Code"),
  sample("kiro", "Kiro", {
    tier: "acp",
    auth: "unknown",
    capabilities: baseCapabilities(false),
    crew_role: "reviewer_only",
    crew_role_reason: "Orbyn cannot ask before it acts",
  }),
  sample("kimi", "Kimi Code", {
    tier: "acp",
    auth: "unknown",
    crew_role: "any",
  }),
  sample("codex", "Codex", {
    auth: "logged_out",
    sign_in_command: "codex login",
  }),
  sample("goose", "Goose", {
    tier: "acp",
    installed: false,
    path: null,
    version: null,
    auth: "unknown",
  }),
];

const PREVIEW_IDS = PREVIEW_ENGINES.map((engine) => engine.id);
const PREVIEW_NOT_VERIFIED = new Set(["kiro", "kimi"]);

function ReviewerPickerPreview({ narrow }: { narrow: boolean }) {
  return (
    <Frame width={narrow ? 360 : undefined} height={640}>
      <div data-frame={narrow ? "acp-status-crew-reviewer-picker-narrow" : "acp-status-crew-reviewer-picker"}>
        <ReviewerPicker
          name="Use next in the auth redirect"
          engines={PREVIEW_IDS}
          statuses={PREVIEW_ENGINES}
          notVerified={PREVIEW_NOT_VERIFIED}
          narrow={narrow}
          onPick={() => undefined}
          onClose={() => undefined}
        />
      </div>
    </Frame>
  );
}

/** Each board picker frame of Crew Designs, drawn on sample data. Loaded only through the Preview route. */
export const BOARD_SCREENS: Record<BoardFrameId, ComponentType> = {
  "acp-status-crew-reviewer-picker": () => <ReviewerPickerPreview narrow={false} />,
  "acp-status-crew-reviewer-picker-narrow": () => <ReviewerPickerPreview narrow={true} />,
};
