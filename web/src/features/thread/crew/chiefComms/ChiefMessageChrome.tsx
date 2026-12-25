import { TriangleAlert } from "lucide-react";
import { useMemo } from "react";
import type { CrewBotRole } from "../../../../generated/CrewBotRole";
import { useFocusView } from "../../../../product/shell/focusView";
import { botTabId, useUi } from "../../../../product/state/ui";
import { useWorkspace } from "../../../../product/state/workspace";
import type { ChiefMessageMeta, NoticeItem } from "../../../../product/timeline/types";
import { Button } from "../../../../ui/controls";
import {
  BotFace,
  canonicalBotIdMatches,
  resolveConfiguredBotAvatar,
  resolveCrewSubagentBot,
  resolveEffectiveRoles,
  useCrewProfiles,
} from "../../../crew";
import { useThreadOfTimeline } from "../../timeline/timelineThread";
import { botFaceRoleOf } from "../botMapping";
import { useCrewQuoteContext } from "../direct/quoteContext";
import { openChiefActivity } from "./openChiefActivity";
import "./chiefComms.css";

const KNOWN_ROLES: readonly CrewBotRole[] = ["architect", "builder", "reviewer", "researcher", "designer", "tester", "custom"];
const VALID_WORKER_REF_RE = /^[A-Za-z0-9][A-Za-z0-9._:-]{0,63}$/;
const isChiefId = (id: string): boolean => {
  const lower = id.toLowerCase();
  return lower === "chief" || lower === "chief_of_staff";
};

function inferCrewRole(raw: string): CrewBotRole {
  const lower = raw.trim().toLowerCase();
  if (lower === "build") return "builder";
  if (lower === "chief") return "architect";
  if (lower === "design") return "designer";
  if (lower === "qa") return "tester";
  if (lower === "research") return "researcher";
  if (lower === "review") return "reviewer";
  return KNOWN_ROLES.includes(lower as CrewBotRole) ? (lower as CrewBotRole) : "custom";
}

/** Header micro-label (`update`) or decision pill (`question`); `final` and `fallback` stay clean. */
export function ChiefMessageHeader({ meta }: { meta: ChiefMessageMeta }) {
  if (meta.kind === "update") {
    return (
      <div className="chief-msg-head" data-find-skip>
        <span className="chief-micro-label">Update</span>
        {meta.headline ? <span className="chief-headline">{meta.headline}</span> : null}
      </div>
    );
  }
  if (meta.kind === "question") {
    return (
      <div className="chief-msg-head" data-find-skip>
        <span className="chief-decision-pill" data-decision-pill="true">
          <TriangleAlert size={13} aria-hidden />
          Needs your decision
        </span>
        {meta.headline ? <span className="chief-headline">{meta.headline}</span> : null}
      </div>
    );
  }
  return null;
}

/** Worker reference chips (interactive only when a session exists on this thread) and optional `fallback` footer. */
export function ChiefMessageFooter({ meta, runId }: { meta: ChiefMessageMeta; runId: string | null }) {
  const threadId = useThreadOfTimeline();
  const quoteContext = useCrewQuoteContext();
  const workspaceThreads = useWorkspace((state) => state.threads);
  const projectId = (threadId ? workspaceThreads[threadId]?.project_id : undefined) ?? quoteContext?.projectId;
  const globalProfile = useCrewProfiles((state) => state.global);
  const projectProfile = useCrewProfiles((state) => (projectId ? state.projects[projectId] : undefined));
  const roster = useMemo(() => resolveEffectiveRoles(globalProfile, projectProfile), [globalProfile, projectProfile]);

  const openWorker = (botId: string) => {
    if (threadId && useFocusView.getState().threadId === threadId) {
      useFocusView.getState().leave();
    }
    if (quoteContext?.openBotTab) quoteContext.openBotTab(botId);
    else useUi.getState().openPanelTab(botTabId(botId));
  };

  const resolvedRefs = useMemo(() => {
    const seen = new Set<string>();
    const out: {
      id: string;
      label: string;
      faceRole: ReturnType<typeof botFaceRoleOf>;
      avatar: ReturnType<typeof resolveConfiguredBotAvatar>;
      interactive: boolean;
    }[] = [];

    for (const raw of meta.workerRefs) {
      const trimmed = raw.trim();
      if (!VALID_WORKER_REF_RE.test(trimmed) || isChiefId(trimmed)) continue;
      const lower = trimmed.toLowerCase();
      const channelBot = quoteContext?.bots.find(
        (bot) => bot.bot_id.toLowerCase() === lower || canonicalBotIdMatches(bot.bot_id, trimmed),
      );
      const rosterEntry = channelBot
        ? null
        : roster.find((entry) => entry.id.toLowerCase() === lower || canonicalBotIdMatches(entry.id, trimmed));
      const resolvedId = channelBot?.bot_id ?? rosterEntry?.id ?? trimmed;
      const dedupeKey = resolvedId.toLowerCase();
      if (isChiefId(resolvedId) || seen.has(dedupeKey)) continue;
      seen.add(dedupeKey);

      const hasSubagentSession = Boolean(
        !channelBot && threadId && Object.values(workspaceThreads).some((candidate) => {
          if (
            candidate.lifecycle?.relation !== "subagent"
            || candidate.lifecycle?.parent_thread_id !== threadId
            || candidate.lifecycle?.archived_at
          ) return false;
          if (candidate.id === trimmed || candidate.id === resolvedId) return true;
          const resolved = resolveCrewSubagentBot(candidate.title, roster);
          return Boolean(
            resolved
            && !resolved.isChief
            && (resolved.botId.toLowerCase() === dedupeKey || canonicalBotIdMatches(resolved.botId, resolvedId)),
          );
        }),
      );
      const label = channelBot?.bot_name ?? rosterEntry?.name ?? resolvedId;
      const crewRole: CrewBotRole = channelBot?.role ?? inferCrewRole(rosterEntry?.role ?? resolvedId);
      const faceRole = botFaceRoleOf(crewRole, resolvedId);
      const avatar = resolveConfiguredBotAvatar(globalProfile, projectProfile, faceRole, resolvedId, {
        face_shape: channelBot?.face_shape,
        face_color: channelBot?.face_color,
        face_style: channelBot?.face_style ?? undefined,
        botName: label,
      });
      out.push({ id: resolvedId, label, faceRole, avatar, interactive: Boolean(channelBot) || hasSubagentSession });
    }
    return out;
  }, [meta.workerRefs, quoteContext?.bots, roster, threadId, workspaceThreads, globalProfile, projectProfile]);

  if (resolvedRefs.length === 0 && meta.kind !== "fallback") return null;

  return (
    <>
      {resolvedRefs.length > 0 ? (
        <div className="chief-worker-refs" data-worker-refs="true" data-find-skip>
          {resolvedRefs.map(({ id, label, faceRole, avatar, interactive }) => {
            const inner = (
              <>
                <BotFace
                  role={faceRole}
                  faceStyle={avatar.faceStyle}
                  shape={avatar.silhouetteShape}
                  color={avatar.colorHex}
                  phaseSeed={id}
                  size={16}
                  halo={false}
                  animated={false}
                />
                <span>{label}</span>
              </>
            );
            return interactive ? (
              <button
                key={id}
                type="button"
                className="chief-worker-chip"
                data-worker-ref={id}
                onClick={() => openWorker(id)}
              >
                {inner}
              </button>
            ) : (
              <span
                key={id}
                className="chief-worker-chip chief-worker-chip-static"
                data-worker-ref={id}
              >
                {inner}
              </span>
            );
          })}
        </div>
      ) : null}
      {meta.kind === "fallback" ? (
        <div className="chief-fallback-foot" data-fallback-footer="true" data-find-skip>
          <span>Captured from work log ·</span>
          <button
            type="button"
            className="chief-inline-link"
            onClick={() => openChiefActivity(threadId, runId)}
          >
            Inspect
          </button>
        </div>
      ) : null}
    </>
  );
}

/** Amber warning notice row (e.g. `crew.chief_empty_notice`). */
export function ChiefWarnNotice({ item }: { item: NoticeItem }) {
  const threadId = useThreadOfTimeline();
  const text = item.code === "crew.chief_empty_notice"
    ? item.text.replace(/\s*Open Activity to inspect\.?$/i, "")
    : item.text;
  return (
    <div
      className="notice-warn"
      role="status"
      data-notice-tone="warn"
      data-notice-kind={item.code ?? undefined}
      data-minimap={item.key}
    >
      <span className="notice-warn-copy">
        <TriangleAlert size={14} aria-hidden />
        <span>{text}</span>
      </span>
      {item.code === "crew.chief_empty_notice" ? (
        <span data-find-skip>
          <Button small tone="quiet" onClick={() => openChiefActivity(threadId, item.runId)}>
            Open Activity
          </Button>
        </span>
      ) : null}
    </div>
  );
}
