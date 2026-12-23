import type { CSSProperties } from "react";
import { TriangleAlert } from "lucide-react";
import type { DelegatedBotSummary } from "../../../../generated/DelegatedBotSummary";
import { elapsed } from "../../../../lib/format";
import { useNow } from "../../../../lib/useNow";
import { useConnectionKind } from "../../../../product/state/connection";
import { useUi } from "../../../../product/state/ui";
import { useWorkspace } from "../../../../product/state/workspace";
import { BotFace, DEFAULT_BOT_FACE_STYLE, resolveConfiguredBotAvatar, useCrewProfiles, type BotState } from "../../../crew";
import { botFaceRoleOf, botFaceStateOf } from "../botMapping";
import "./studioTimeline.css";

const IMPERATIVE_TO_GERUND: Readonly<Record<string, string>> = {
  edit: "editing",
  read: "reading",
  run: "running",
  write: "writing",
  check: "checking",
  search: "searching",
  test: "testing",
  update: "updating",
  verify: "verifying",
  build: "building",
  inspect: "inspecting",
  review: "reviewing",
  capture: "capturing",
  fix: "fixing",
};

const GERUND_PREFIX_RE = /^(editing|reading|running|writing|checking|searching|testing|updating|verifying|building|inspecting|reviewing|capturing|fixing|analyzing|thinking|compacting)\b/i;

function isLiveFaceState(state: BotState): boolean {
  return state === "working" || state === "thinking" || state === "compacting" || state === "waiting";
}

function formatActionLabel(raw: string): string {
  const trimmed = raw.trim();
  if (!trimmed) return "working";
  if (GERUND_PREFIX_RE.test(trimmed)) {
    return trimmed[0]!.toLowerCase() + trimmed.slice(1);
  }
  const spaceIdx = trimmed.indexOf(" ");
  const firstWord = (spaceIdx === -1 ? trimmed : trimmed.slice(0, spaceIdx)).toLowerCase();
  const rest = spaceIdx === -1 ? "" : trimmed.slice(spaceIdx);
  const gerund = IMPERATIVE_TO_GERUND[firstWord];
  if (gerund) {
    return `${gerund}${rest}`;
  }
  return `working on ${trimmed}`;
}

export function liveActivityCopyOf(bot: DelegatedBotSummary, faceState: BotState): string {
  if (faceState === "waiting") return "needs your review";
  const runningTool = bot.active_tool_calls?.find((tool) => tool.running);
  if (runningTool?.label?.trim()) {
    return formatActionLabel(runningTool.label);
  }
  if (faceState === "thinking") return "thinking";
  if (faceState === "compacting") return "compacting context";
  const status = bot.status_label?.trim();
  if (status && !/^(working|executing|running|active|idle|done|failed)$/i.test(status)) {
    return formatActionLabel(status);
  }
  return "working";
}

function selectPrimaryLiveWorker(bots: readonly DelegatedBotSummary[]): {
  primary: DelegatedBotSummary | null;
  faceState: BotState;
  extraCount: number;
} {
  const latest = new Map<string, DelegatedBotSummary>();
  for (const bot of bots) {
    if (bot.bot_id.trim().toLowerCase() !== "chief") {
      latest.set(bot.bot_id, bot);
    }
  }
  const liveWorkers: Array<{ bot: DelegatedBotSummary; state: BotState }> = [];
  for (const bot of latest.values()) {
    const state = botFaceStateOf(bot);
    if (isLiveFaceState(state)) {
      liveWorkers.push({ bot, state });
    }
  }
  if (liveWorkers.length === 0) {
    return { primary: null, faceState: "idle", extraCount: 0 };
  }
  const active =
    liveWorkers.find((entry) => entry.state === "working" || entry.state === "thinking" || entry.state === "compacting")
    ?? liveWorkers[0]!;
  return {
    primary: active.bot,
    faceState: active.state,
    extraCount: liveWorkers.length - 1,
  };
}

export interface LiveBotActivityLineProps {
  bots: readonly DelegatedBotSummary[];
}

/**
 * Calm inline live presence line rendered in the timeline stream whenever one
 * or more delegated Crew bots are actively working, thinking, or waiting for approval.
 */
export function LiveBotActivityLine({ bots }: LiveBotActivityLineProps) {
  const { primary, faceState, extraCount } = selectPrimaryLiveWorker(bots);
  const globalProfile = useCrewProfiles((state) => state.global);
  const projectId = useWorkspace((state) => (primary?.thread_id ? state.threads[primary.thread_id]?.project_id : undefined));
  const projectProfile = useCrewProfiles((state) => (projectId ? state.projects[projectId] : undefined));
  const profileMotion = globalProfile.botAnimations !== "off";
  const uiMotion = useUi((state) => state.botAnimations && state.botAnimMode !== "off");
  const offline = useConnectionKind();
  const hasValidStart = Boolean(primary?.started_at && !Number.isNaN(Date.parse(primary.started_at)));
  const now = useNow(Boolean(primary && hasValidStart));

  if (!primary) return null;

  const role = botFaceRoleOf(primary.role, primary.bot_id);
  const avatar = resolveConfiguredBotAvatar(globalProfile, projectProfile, role, primary.bot_id, {
    face_shape: primary.face_shape,
    face_color: primary.face_color,
    face_style: primary.face_style ?? DEFAULT_BOT_FACE_STYLE,
    botName: primary.bot_name,
  });
  const animated = profileMotion && uiMotion && !offline;
  const waiting = faceState === "waiting";
  const runningTool = primary.active_tool_calls?.find((tool) => tool.running);
  const actionCopy = liveActivityCopyOf(primary, faceState);
  const elapsedText = hasValidStart && primary.started_at ? elapsed(primary.started_at, now) : "";
  const liveStyle = !waiting
    ? ({ "--studio-live-dot-color": avatar.colorHex } as CSSProperties)
    : undefined;

  return (
    <div
      className="studio-live-line"
      data-studio-live-line="true"
      data-live-activity="true"
      data-live-state={faceState}
      data-role={role}
      data-animated={animated ? "true" : "false"}
      style={liveStyle}
    >
      <span className="studio-live-face" aria-hidden="true">
        <BotFace
          role={role}
          faceStyle={avatar.faceStyle}
          shape={avatar.silhouetteShape}
          color={avatar.colorHex}
          state={faceState}
          size={16}
          halo={false}
          phaseSeed={primary.bot_id}
          activity={runningTool?.kind}
          animated={animated}
        />
      </span>
      <span className="studio-live-dots" data-animated={animated ? "true" : "false"} aria-hidden="true">
        <i />
        <i />
        <i />
      </span>
      <span className="studio-live-copy">
        <strong>{primary.bot_name}</strong>{" "}
        {waiting ? (
          <span className="studio-live-action">{actionCopy}</span>
        ) : (
          <span className="studio-live-action studio-live-shimmer" data-shimmer={animated ? "true" : "false"}>
            is {actionCopy}
          </span>
        )}
        {elapsedText ? (
          <>
            <span aria-hidden="true"> · </span>
            <span className="studio-live-elapsed" aria-live="off">{elapsedText}</span>
          </>
        ) : null}
        {extraCount > 0 ? (
          <>
            <span aria-hidden="true"> · </span>
            <span className="studio-live-extra">+{extraCount} more</span>
          </>
        ) : null}
      </span>
      {waiting ? (
        <span className="studio-status-warn" data-non-color-status="waiting">
          <TriangleAlert size={12} aria-hidden="true" />
          Waiting for approval
        </span>
      ) : null}
    </div>
  );
}
