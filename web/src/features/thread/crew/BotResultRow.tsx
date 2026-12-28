import { Check, ChevronRight, Square, TriangleAlert, X } from "lucide-react";
import { useContext, useState, type CSSProperties } from "react";
import type { CrewBotRole } from "../../../generated/CrewBotRole";
import { botTabId, useUi } from "../../../product/state/ui";
import { useWorkspace } from "../../../product/state/workspace";
import { useConnection } from "../../../product/state/connection";
import { botReviewNotice, unknownWorkerFailure } from "../../../product/timeline/botResult";
import type { BotResultItem } from "../../../product/timeline/types";
import { Button } from "../../../ui/controls";
import { Markdown } from "../../content";
import { BotFace, canonicalBotIdMatches, resolveConfiguredBotAvatar, useBotSessionFocus, useCrewProfiles } from "../../crew";
import { TimelineThread, useThreadOfTimeline } from "../timeline/timelineThread";
import { botFaceRoleOf } from "./botMapping";
import { AskChief, canAskChief } from "./AskChief";
import { quoteReplyToBot } from "./direct/directQuote";
import { liveBotTarget, useCrewQuoteContext } from "./direct/quoteContext";
import { roleLabelOf } from "./session/sessionFormat";
import { renderBotMentions } from "./studio/BotMentionText";
import "./crewThread.css";
import "./studio/studioTimeline.css";

const KNOWN_ROLES: readonly CrewBotRole[] = [
  "architect",
  "builder",
  "reviewer",
  "researcher",
  "designer",
  "tester",
  "custom",
];

const DISPATCH_ROLE_TAG: Readonly<Record<CrewBotRole, string>> = {
  builder: "Code",
  reviewer: "Review",
  designer: "Design",
  tester: "QA",
  researcher: "Research",
  architect: "Architect",
  custom: "Crew",
};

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

function hasMatchingBacktickRun(text: string, from: number, ticks: number): boolean {
  let i = from;
  while (i < text.length) {
    if (text[i] === "`") {
      let run = 1;
      while (i + run < text.length && text[i + run] === "`") run += 1;
      if (run === ticks) return true;
      i += run;
    } else {
      i += 1;
    }
  }
  return false;
}

function stripLeadingBrokenFragment(text: string): string {
  // Never strip a valid opening code fence (e.g. ``` or ~~~).
  if (/^ {0,3}(?:`{3,}|~{3,})[ \t]*(?:\r?\n|$)/.test(text)) {
    return text.trimStart();
  }
  let out = text.trimStart();
  for (let pass = 0; pass < 4; pass++) {
    const prev = out;
    // Strip orphaned closing bold/italic delimiter at the start (followed by whitespace or punctuation,
    // never valid opening Markdown like `**Bold heading:** ...`).
    out = out.replace(/^(?:\*\*|__)(?=[\s.,;:!?)\]]|$)/, "").trimStart();
    // Strip orphaned closing backtick(s) only when NOT a code fence (1-2 ticks) and unmatched later in `out`.
    const tickMatch = /^(`{1,2})(?=[\s.,;:!?)\]]|$)/.exec(out);
    if (tickMatch && !hasMatchingBacktickRun(out, tickMatch[1]!.length, tickMatch[1]!.length)) {
      out = out.slice(tickMatch[1]!.length).trimStart();
    }
    // Strip orphaned closing brackets/parens or stray separators before prose.
    out = out.replace(/^[)\],;:]+(?=\s|$)/, "").trimStart();
    if (out === prev) break;
  }
  return out;
}

function truncateMarkdownLead(text: string, maxChars: number): string {
  if (text.length <= maxChars) return text;

  let inCode = false;
  let codeTicks = 0;
  let inBold = false;
  let bracketDepth = 0;
  let inLinkUrl = false;
  let linkParenDepth = 0;
  let parenDepth = 0;

  let lastCleanCut = 0;
  let lastWordCut = 0;
  let boldOpenAtLastWord = false;
  let lastAnyWordCut = 0;
  let boldOpenAtAnyWord = false;

  const limit = Math.min(text.length, maxChars);
  let i = 0;
  while (i <= limit) {
    const ch = i < text.length ? text[i]! : " ";

    if (/\s/.test(ch)) {
      if (!inCode && bracketDepth === 0 && !inLinkUrl) {
        if (!inBold && parenDepth === 0) {
          lastCleanCut = i;
        }
        if (parenDepth === 0) {
          lastWordCut = i;
          boldOpenAtLastWord = inBold;
        }
        lastAnyWordCut = i;
        boldOpenAtAnyWord = inBold;
      }
      i += 1;
      continue;
    }

    if (i === limit) break;

    if (ch === "`") {
      let ticks = 1;
      while (i + ticks < text.length && text[i + ticks] === "`") {
        ticks += 1;
      }
      if (!inCode) {
        inCode = true;
        codeTicks = ticks;
      } else if (ticks === codeTicks) {
        inCode = false;
        codeTicks = 0;
      }
      i += ticks;
      continue;
    }

    if (inCode) {
      i += 1;
      continue;
    }

    if (ch === "\\" && i + 1 < text.length) {
      i += 2;
      continue;
    }

    if (inLinkUrl) {
      if (ch === "(") {
        linkParenDepth += 1;
      } else if (ch === ")") {
        linkParenDepth -= 1;
        if (linkParenDepth <= 0) {
          inLinkUrl = false;
          linkParenDepth = 0;
        }
      }
      i += 1;
      continue;
    }

    if (ch === "[") {
      bracketDepth += 1;
      i += 1;
      continue;
    }

    if (bracketDepth > 0 && ch === "]") {
      bracketDepth -= 1;
      if (bracketDepth === 0 && i + 1 < text.length && text[i + 1] === "(") {
        inLinkUrl = true;
        linkParenDepth = 1;
        i += 2;
        continue;
      }
      i += 1;
      continue;
    }

    if (ch === "*" && text[i + 1] === "*") {
      inBold = !inBold;
      i += 2;
      continue;
    }

    if (ch === "(") {
      parenDepth += 1;
      i += 1;
      continue;
    }
    if (ch === ")" && parenDepth > 0) {
      parenDepth -= 1;
      i += 1;
      continue;
    }

    i += 1;
  }

  let cut = lastCleanCut;
  let closeBold = false;
  if (cut === 0 && lastWordCut > 0) {
    cut = lastWordCut;
    closeBold = boldOpenAtLastWord;
  } else if (cut === 0 && lastAnyWordCut > 0) {
    cut = lastAnyWordCut;
    closeBold = boldOpenAtAnyWord;
  }

  let prefix: string;
  if (cut > 0) {
    prefix = text.slice(0, cut).replace(/[\s(,:;\-–—]+$/, "");
    if (closeBold) {
      prefix = `${prefix}**`;
    }
  } else {
    let end = Math.min(text.length, maxChars);
    if (end > 0 && end < text.length) {
      const prevCode = text.charCodeAt(end - 1);
      const nextCode = text.charCodeAt(end);
      if (prevCode >= 0xd800 && prevCode <= 0xdbff && nextCode >= 0xdc00 && nextCode <= 0xdfff) {
        end -= 1;
      }
    }
    prefix = text.slice(0, end).replace(/[\s(,:;\-–—]+$/, "");
    if (inCode) prefix = `${prefix}${"`".repeat(codeTicks)}`;
    if (inBold) prefix = `${prefix}**`;
  }

  return `${prefix}…`;
}

export function splitLeadSummary(summary: string): { lead: string; isLong: boolean; lines: number } {
  const trimmed = stripLeadingBrokenFragment(summary.trim());
  const paragraphs = trimmed.split(/\n\s*\n/);
  const firstParagraph = paragraphs[0] ?? trimmed;
  const lineCount = trimmed.split("\n").length;
  const isLong = trimmed.length > LONG_SUMMARY_CHARS || paragraphs.length > 1 || lineCount > 4;
  if (!isLong) {
    return { lead: trimmed, isLong: false, lines: lineCount };
  }
  const lead =
    firstParagraph.length > LONG_SUMMARY_CHARS
      ? truncateMarkdownLead(firstParagraph, LONG_SUMMARY_CHARS)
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
  const crewRole = toCrewBotRole(item.role);
  const role = botFaceRoleOf(crewRole, item.botId);
  const rawRoleTag = DISPATCH_ROLE_TAG[crewRole];
  const roleTag = rawRoleTag.toLowerCase() === item.botName.trim().toLowerCase() ? null : rawRoleTag;
  const globalProfile = useCrewProfiles((state) => state.global);
  const projectProfile = useCrewProfiles((state) => (projectId ? state.projects[projectId] : undefined));
  const lowerBotId = item.botId.trim().toLowerCase();
  const channelBot = quoteContext?.bots.find(
    (bot) => bot.bot_id.toLowerCase() === lowerBotId || canonicalBotIdMatches(bot.bot_id, item.botId),
  );
  const failure = item.status === "Failed" ? item.failure ?? unknownWorkerFailure : null;
  const canInspect = useWorkspace((state) => Boolean(failure && parentThreadId && projectId &&
    state.threads[parentThreadId]?.project_id === projectId && item.workerThreadId &&
    !state.missingThreads[item.workerThreadId] && canAskChief(state, parentThreadId, projectId, item.workerThreadId)));
  const connected = useConnection((state) => !state.remote && !state.offline && !state.serviceDown);
  const sameAttempt = connected && canInspect && quoteContext?.threadId === parentThreadId &&
    quoteContext?.projectId === projectId && channelBot?.thread_id === parentThreadId &&
    channelBot?.bot_id === item.botId && channelBot.state !== "retired" &&
    channelBot.worker_thread_id === item.workerThreadId && channelBot.attempt_id === item.taskId &&
    (!channelBot.active_task_id || channelBot.active_task_id === item.taskId);
  const avatar = resolveConfiguredBotAvatar(globalProfile, projectProfile, role, channelBot?.bot_id ?? item.botId, {
    face_shape: channelBot?.face_shape,
    face_color: channelBot?.face_color,
    face_style: channelBot?.face_style ?? undefined,
    botName: channelBot?.bot_name ?? item.botName,
  });
  const faceStyle = avatar.faceStyle;
  const worktree = worktreeLabel(failure ? (sameAttempt ? channelBot.worktree ?? null : null) : item.worktree);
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

  const openSession = (event: React.MouseEvent<HTMLButtonElement>) => {
    const trigger = event.currentTarget;
    const row = trigger.closest("article");
    if (failure && !sameAttempt) return;
    if (item.workerThreadId) {
      useBotSessionFocus.getState().focus({
        id: item.botId,
        role,
        ...(faceStyle ? { faceStyle } : {}),
        shape: avatar.shape,
        color: avatar.color,
        label: item.botName,
        threadId: parentThreadId,
        parentThreadId: parentThreadId ?? undefined,
        workerThreadId: item.workerThreadId,
        worktree: failure ? channelBot?.worktree : item.worktree,
        ...(failure && projectId && { recovery: {
          layoutKey: useUi.getState().layoutKey, projectId, attemptId: item.taskId,
          returnFocus: () => (trigger.isConnected ? trigger : row)?.focus({ preventScroll: true }),
        } }),
        statusLabel: item.status,
        state: item.status === "Failed" ? "failed" : "idle",
      });
    }
    if (failure) useUi.getState().openRecoveryTab(botTabId(item.botId));
    else openPanelTab(botTabId(item.botId));
  };

  const attention = Boolean(review?.title) || item.status === "Failed";
  const cardAccentStyle =
    item.status === "Done"
      ? ({ "--studio-role-accent": avatar.colorHex } as CSSProperties)
      : undefined;

  return (
    <article
      className={cardClass}
      tabIndex={failure ? -1 : undefined}
      data-studio-dispatch="true"
      data-role={role}
      data-status={item.status.toLowerCase()}
      data-attention={attention ? "true" : undefined}
      style={cardAccentStyle}
      aria-label={`${item.botName} result: ${item.status}`}
    >
      <header className="crew-rhd studio-dc-head">
        <div className="crew-rwho studio-dc-who">
          <BotFace
            role={role}
            faceStyle={faceStyle}
            shape={avatar.silhouetteShape}
            color={avatar.colorHex}
            phaseSeed={item.botId}
            state={item.status === "Failed" ? "failed" : "idle"}
            size={24}
            halo={false}
            animated={false}
          />
          <span className="crew-rname">{item.botName}</span>
          {roleTag ? <span className="studio-role-tag">{roleTag}</span> : null}
          {item.status === "Done" ? (
            <span className="crew-fpill crew-fpill-ok" data-non-color-status="done">
              <Check size={12} aria-hidden="true" />
              Done
            </span>
          ) : item.status === "Failed" ? (
            <span className="crew-fpill crew-fpill-err" data-non-color-status="failed">
              <X size={12} aria-hidden="true" />
              Failed
            </span>
          ) : (
            <span className="crew-fpill crew-fpill-idle" data-non-color-status="stopped">
              <Square size={10} aria-hidden="true" />
              Stopped
            </span>
          )}
        </div>
        {worktree ? <span className="crew-worktree-pill studio-dc-meta">{worktree}</span> : null}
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
        {failure ? (
          <div className="crew-rerr" role="alert">{failure.cause}</div>
        ) : reviewerOutput ? (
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
        ) : item.status === "Stopped" ? (
          <p className="crew-rstop">{item.error ?? item.summary ?? "Stopped before finishing."}</p>
        ) : summaryInfo ? (
          summaryInfo.isLong ? (
            <>
              <div className="crew-rlead">
                <Markdown text={summaryInfo.lead} renderText={renderBotMentions} />
              </div>
              <details className="crew-rdisc">
                <summary>
                  <ChevronRight size={12} className="crew-rdisc-chv" aria-hidden="true" />
                  <span>Full summary</span>
                  <span className="crew-rdisc-meta">{summaryInfo.lines} lines</span>
                </summary>
                <div className="crew-rdisc-body">
                  <Markdown text={item.summary!} renderText={renderBotMentions} />
                </div>
              </details>
            </>
          ) : (
            <div className="crew-rlead">
              <Markdown text={summaryInfo.lead} renderText={renderBotMentions} />
            </div>
          )
        ) : (
          <p className="crew-rstop">Completed with no summary.</p>
        )}
      </div>
      <footer className="studio-dc-foot crew-racts">
        {failure && sameAttempt && failure.detail && (
          <details key={item.key} className="crew-rdisc">
            <summary>Details</summary>
            <div className="crew-rdisc-body">{failure.detail}</div>
          </details>
        )}
        {failure && !sameAttempt && <span className="crew-rstop">Session unavailable.</span>}
        {!failure && threadId ? <AskChief sourceId={item.workerThreadId} threadId={threadId} label={item.botName} detail={item.taskId} /> : null}
        {!failure && replyText && projectId && parentThreadId ? (
          <Button small tone="quiet" onClick={quoteToThisBot}>
            Quote to {item.botName}
          </Button>
        ) : null}
        {(!failure || sameAttempt) && <button
          type="button"
          className="crew-ropen"
          onClick={openSession}
        >
          <span>Open session</span>
          <ChevronRight size={12} aria-hidden="true" />
        </button>}
      </footer>
    </article>
  );
}
