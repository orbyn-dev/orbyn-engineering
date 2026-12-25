import { useContext, type CSSProperties, type ReactNode } from "react";
import { useWorkspace } from "../../../../product/state/workspace";
import { BotFace, resolveConfiguredBotAvatar, useCrewProfiles, type BotRole } from "../../../crew";
import { TimelineThread, useThreadOfTimeline } from "../../timeline/timelineThread";
import "./studioTimeline.css";

const MENTION_ROLE_BY_NAME: Readonly<Record<string, BotRole>> = {
  chief: "chief_of_staff",
  architect: "chief_of_staff",
  builder: "builder",
  reviewer: "reviewer",
  designer: "designer",
  qa: "qa",
  tester: "qa",
  researcher: "researcher",
};

/**
 * Matches either:
 * 1) an inline backtick span or URL (left untouched), or
 * 2) an explicit `@Role` handoff mention for a known Crew specialist role.
 *
 * Rejects email addresses (`user@builder.com`), path segments (`/@Builder`),
 * file names (`@Builder.ts`), and longer identifiers (`@BuilderOps`).
 */
const SKIP_OR_MENTION_RE =
  /(`[^`]+`|https?:\/\/[^\s<>()]+)|(?<![A-Za-z0-9._%+\-/])@(Chief|Architect|Builder|Reviewer|Designer|QA|Tester|Researcher)(?![A-Za-z0-9_-]|\.[A-Za-z0-9])/gi;

export function roleForBotMention(name: string): BotRole | null {
  return MENTION_ROLE_BY_NAME[name.toLowerCase()] ?? null;
}

function BotMentionChip({ role, token }: { role: BotRole; token: string }) {
  const timelineThreadId = useContext(TimelineThread);
  const threadId = useThreadOfTimeline() ?? timelineThreadId;
  const projectId = useWorkspace((state) => (threadId ? state.threads[threadId]?.project_id : undefined));
  const globalProfile = useCrewProfiles((state) => state.global);
  const projectProfile = useCrewProfiles((state) => (projectId ? state.projects[projectId] : undefined));
  const avatar = resolveConfiguredBotAvatar(globalProfile, projectProfile, role, undefined, {
    botName: token,
  });
  return (
    <span
      className="studio-bot-mention"
      data-handoff-chip={role}
      style={{ "--studio-mention-accent": avatar.colorHex } as CSSProperties}
    >
      <span className="studio-bot-mention-face" aria-hidden="true">
        <BotFace
          role={role}
          faceStyle={avatar.faceStyle}
          shape={avatar.silhouetteShape}
          color={avatar.colorHex}
          size={16}
          halo={false}
          phaseSeed={role}
        />
      </span>
      <span className="studio-bot-mention-label">@{token}</span>
    </span>
  );
}

/**
 * Splits a plain text segment into plain strings and inline `@Bot` mini-avatar
 * handoff chips. Preserves exact `textContent`, leaving URLs and inline code
 * untouched. Safe to pass directly into `<Markdown renderText={renderBotMentions} />`.
 */
export function renderBotMentions(text: string, keyPrefix = "bm"): ReactNode {
  if (!text.includes("@")) return text;
  SKIP_OR_MENTION_RE.lastIndex = 0;

  let out: ReactNode[] | null = null;
  let lastIndex = 0;
  let match: RegExpExecArray | null;
  let count = 0;

  while ((match = SKIP_OR_MENTION_RE.exec(text)) !== null) {
    const skipped = match[1];
    const roleToken = match[2];
    if (skipped || !roleToken) continue;

    const role = roleForBotMention(roleToken);
    if (!role) continue;

    out ??= [];
    if (match.index > lastIndex) {
      out.push(text.slice(lastIndex, match.index));
    }

    const chipKey = `${keyPrefix}-m${count++}`;
    out.push(<BotMentionChip key={chipKey} role={role} token={roleToken} />);
    lastIndex = match.index + match[0].length;
  }

  if (!out) return text;
  if (lastIndex < text.length) {
    out.push(text.slice(lastIndex));
  }
  return out;
}

/** Inline text renderer turning explicit `@Builder` / `@Reviewer` / etc. mentions into mini-avatar handoff chips. */
export function BotMentionText({ text }: { text: string }) {
  return <>{renderBotMentions(text)}</>;
}
