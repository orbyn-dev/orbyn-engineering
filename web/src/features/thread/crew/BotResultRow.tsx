import { Check, ChevronRight, TriangleAlert } from "lucide-react";
import { useContext, useState } from "react";
import type { CrewBotRole } from "../../../generated/CrewBotRole";
import { botTabId, useUi } from "../../../product/state/ui";
import { useWorkspace } from "../../../product/state/workspace";
import { botReviewNotice } from "../../../product/timeline/botResult";
import type { BotResultItem } from "../../../product/timeline/types";
import { Button } from "../../../ui/controls";
import { Markdown } from "../../content";
import { BotFace, resolveConfiguredFaceStyle, resolveEffectiveRoles, useBotSessionFocus, useCrewProfiles } from "../../crew";
import { TimelineThread, useThreadOfTimeline } from "../timeline/timelineThread";
import { botFaceRoleOf } from "./botMapping";
import { AskChief } from "./AskChief";
import { quoteReplyToBot } from "./direct/directQuote";
import { liveBotTarget, useCrewQuoteContext } from "./direct/quoteContext";
import { roleLabelOf } from "./session/sessionFormat";
import "./crewThread.css";

const KNOWN_ROLES: readonly CrewBotRole[] = [
  "architect",
  "builder",
  "reviewer",
  "researcher",
  "designer",
  "tester",
  "custom",
];

const LONG_SUMMARY_CHARS = 240;

function toCrewBotRole(raw: string): CrewBotRole {
  const lower = raw.trim().toLowerCase() as CrewBotRole;
  return KNOWN_ROLES.includes(lower) ? lower : "custom";
}

function worktreeLabel(raw: string | null): string | null {
  if (!raw) return null;
  if (/^(\/|[A-Za-z]:[\\/])/.test(raw)) {
    return raw.split(/[\\/]/).filter(Boolean).pop() ?? raw;
  }
  return raw;
}

function splitLeadSummary(summary: string): { lead: string; isLong: boolean; lines: number } {
  const trimmed = summary.trim();
  const paragraphs = trimmed.split(/\n\s*\n/);
  const firstParagraph = paragraphs[0] ?? trimmed;
  const lineCount = trimmed.split("\n").length;
  const isLong = trimmed.length > LONG_SUMMARY_CHARS || paragraphs.length > 1 || lineCount > 4;
  if (!isLong) {
    return { lead: trimmed, isLong: false, lines: lineCount };
  }
  const lead =
    firstParagraph.length > LONG_SUMMARY_CHARS
      ? `${firstParagraph.slice(0, LONG_SUMMARY_CHARS).trimEnd()}…`
      : firstParagraph;
  return { lead, isLong: true, lines: lineCount };
}

/**
 * Structured timeline card for a terminal `crew.bot_result` event (`Done`, `Failed`, `Stopped`),
 * matching Pass 605 `#crew-thread-bot-results` and `#crew-thread-bot-results-narrow`.
 */
export function BotResultRow({ item }: { item: BotResultItem }) {
  const timelineThreadId = useContext(TimelineThread);
  const threadId = useThreadOfTimeline() ?? timelineThreadId;
  const quoteContext = useCrewQuoteContext();
  const parentThreadId = timelineThreadId ?? quoteContext?.threadId ?? null;
  const openPanelTab = useUi((state) => state.openPanelTab);
  const projectId = useWorkspace((state) => (threadId ? state.threads[threadId]?.project_id : undefined)) ?? quoteContext?.projectId;
  const [quoteError, setQuoteError] = useState<string | null>(null);
  const role = botFaceRoleOf(toCrewBotRole(item.role), item.botId);
  const faceStyle = useCrewProfiles((state) => {
    const profile = projectId ? state.projects[projectId] : undefined;
    const match = resolveEffectiveRoles(state.global, profile).find(
      (entry) => entry.id === item.botId || entry.name.toLowerCase() === item.botName.toLowerCase(),
    );
    return match?.faceStyle ?? resolveConfiguredFaceStyle(state.global, profile, role, item.botId);
  });
  const worktree = worktreeLabel(item.worktree);
  const cardClass =
    item.status === "Failed"
      ? "crew-rcard is-err"
      : item.status === "Stopped"
        ? "crew-rcard is-stopped"
        : "crew-rcard";

  const review = botReviewNotice(item);
  const reviewerOutput = item.role === "reviewer" && !!review;
  const summaryInfo = !reviewerOutput && item.summary ? splitLeadSummary(item.summary) : null;
  // What a person can quote from this reply: the visible result, never hidden raw review JSON.
  const replyText = (reviewerOutput && review
    ? [review.title, review.detail].filter(Boolean).join(" — ")
    : item.status === "Done"
      ? item.summary
      : item.error ?? item.summary)?.trim() ?? "";
  const quoteTarget = quoteContext ? liveBotTarget(quoteContext.bots, item.botId) : null;
  const quoteToThisBot = () => {
    if (!projectId || !parentThreadId || !replyText) return;
    // Without a live bot list (unit render), the reply itself proves the bot existed; with the list,
    // a missing or retired bot is refused honestly and nothing is opened or inserted.
    const targetAvailable = quoteContext ? quoteTarget?.available === true : true;
    const result = quoteReplyToBot({
      projectId,
      parentThreadId,
      targetBotId: item.botId,
      targetBotName: quoteTarget?.botName ?? item.botName,
      targetRole: roleLabelOf(item.role),
      targetAvailable,
      reply: {
        text: replyText,
        at: item.ts,
        authorId: item.botId,
        authorName: item.botName,
        authorRole: roleLabelOf(item.role),
      },
    });
    setQuoteError(result.ok ? null : result.message);
  };

  const openSession = () => {
    if (item.workerThreadId) {
      useBotSessionFocus.getState().focus({
        id: item.botId,
        role,
        ...(faceStyle ? { faceStyle } : {}),
        label: item.botName,
        threadId: parentThreadId,
        parentThreadId: parentThreadId ?? undefined,
        workerThreadId: item.workerThreadId,
        worktree: item.worktree,
        statusLabel: item.status,
        state: item.status === "Failed" ? "failed" : "idle",
      });
    }
    openPanelTab(botTabId(item.botId));
  };

  return (
    <article className={cardClass} aria-label={`${item.botName} result: ${item.status}`}>
      <header className="crew-rhd">
        <div className="crew-rwho">
          <BotFace
            role={role}
            faceStyle={faceStyle}
            phaseSeed={item.botId}
            state={item.status === "Failed" ? "failed" : "idle"}
            size={24}
            halo
            animated={false}
          />
          <span className="crew-rname">{item.botName}</span>
          {worktree ? <span className="crew-worktree-pill">{worktree}</span> : null}
        </div>
        <div className="crew-racts">
          {item.status === "Done" ? (
            <span className="crew-fpill crew-fpill-ok">
              <Check size={12} aria-hidden="true" />
              Done
            </span>
          ) : item.status === "Failed" ? (
            <span className="crew-fpill crew-fpill-err">
              <i className="crew-sdot crew-sdot-err crew-sdot-static" aria-hidden="true" />
              Failed
            </span>
          ) : (
            <span className="crew-fpill crew-fpill-idle">
              <i className="crew-sdot crew-sdot-muted crew-sdot-static" aria-hidden="true" />
              Stopped
            </span>
          )}
          {threadId ? <AskChief sourceId={item.workerThreadId} threadId={threadId} label={item.botName} detail={item.taskId} /> : null}
          {replyText && projectId && parentThreadId ? (
            <Button small tone="quiet" onClick={quoteToThisBot}>
              Quote to {item.botName}
            </Button>
          ) : null}
          <button
            type="button"
            className="crew-ropen"
            onClick={openSession}
          >
            <span>Open session</span>
            <ChevronRight size={12} aria-hidden="true" />
          </button>
        </div>
      </header>
      {quoteError ? <p className="crew-quote-error" role="alert">{quoteError}</p> : null}
      <div className="crew-rbody">
        {review?.title ? (
          <div className="crew-setup-banner" role="status" aria-label={review.title}>
            <TriangleAlert size={16} aria-hidden />
            <div className="crew-setup-banner-copy">
              <span className="crew-setup-banner-title">{review.title}</span>
              <span className="crew-setup-banner-sub">{review.detail}</span>
            </div>
          </div>
        ) : review ? <div className="crew-rlead">{review.detail}</div> : null}
        {reviewerOutput ? (
          <>
            {item.error && <div className="crew-rerr" role="alert">{item.error}</div>}
            {item.summary && <details className="crew-rdisc">
              <summary>
                <ChevronRight size={12} className="crew-rdisc-chv" aria-hidden />
                <span>Original summary</span>
              </summary>
              <div className="crew-rdisc-body">{item.summary}</div>
            </details>}
          </>
        ) : item.status === "Failed" ? (
          <div className="crew-rerr" role="alert">
            {item.error ?? item.summary ?? "Bot run failed."}
          </div>
        ) : item.status === "Stopped" ? (
          <p className="crew-rstop">{item.error ?? item.summary ?? "Stopped before finishing."}</p>
        ) : summaryInfo ? (
          summaryInfo.isLong ? (
            <>
              <div className="crew-rlead">
                <Markdown text={summaryInfo.lead} />
              </div>
              <details className="crew-rdisc">
                <summary>
                  <ChevronRight size={12} className="crew-rdisc-chv" aria-hidden="true" />
                  <span>Full summary</span>
                  <span className="crew-rdisc-meta">{summaryInfo.lines} lines</span>
                </summary>
                <div className="crew-rdisc-body">
                  <Markdown text={item.summary!} />
                </div>
              </details>
            </>
          ) : (
            <div className="crew-rlead">
              <Markdown text={summaryInfo.lead} />
            </div>
          )
        ) : (
          <p className="crew-rstop">Completed with no summary.</p>
        )}
      </div>
    </article>
  );
}
