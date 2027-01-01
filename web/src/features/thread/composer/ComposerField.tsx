import type { ClipboardEvent, KeyboardEvent, RefObject } from "react";
import type { EngineStatus, Thread } from "../../../api/types";
import type { ComposerChip } from "../../../product/composer/composerContext";
import { useDockedThreadHeader } from "../../../product/shell/dockedThreadHeader";
import type { composerMarkup } from "./input/composerMarkup";

export interface PendingDeclineDraft {
  hasTypedDraft?: boolean;
  chips?: readonly ComposerChip[];
  hasFiles?: boolean;
  hasTranscripts?: boolean;
  hasSnapshots?: boolean;
  steering?: boolean;
}

function declineContextFlags(draft?: PendingDeclineDraft) {
  const chips = draft?.chips ?? [];
  const hasTypedDraft = draft?.hasTypedDraft ?? true;
  const hasFiles = draft?.hasFiles ?? false;
  const hasTranscripts = draft?.hasTranscripts ?? false;
  const hasSnapshots = draft?.hasSnapshots ?? false;
  const steering = draft?.steering ?? false;
  const hasBlockedContext = chips.some((chip) => chip.kind === "terminal" || chip.kind === "review");
  const hasAttachments = chips.length > 0 || hasFiles || hasTranscripts || hasSnapshots;
  return { chips, hasTypedDraft, hasFiles, hasTranscripts, hasSnapshots, steering, hasBlockedContext, hasAttachments };
}

function describeAttached(chips: readonly ComposerChip[], hasFiles: boolean, hasTranscripts: boolean): string {
  const parts: string[] = [];
  if (chips.some((chip) => chip.kind === "citation")) parts.push("citations");
  if (chips.some((chip) => chip.kind !== "citation")) parts.push("attached chips");
  if (hasFiles) parts.push("attached files");
  if (hasTranscripts) parts.push("attached transcripts");
  if (parts.length === 0) return "";
  const joined = parts.length === 1 ? parts[0]! : `${parts.slice(0, -1).join(", ")} and ${parts.at(-1)}`;
  return `${joined[0]!.toUpperCase()}${joined.slice(1)}`;
}

/** Persistent warning shown above the input whenever sending would decline a pending approval. */
export function pendingDeclineNotice(
  pendingCount: number,
  declineFeedback: boolean,
  draft?: PendingDeclineDraft,
): string | null {
  if (pendingCount <= 0) return null;
  if (pendingCount > 1) return `${pendingCount} pending requests — review each request before sending.`;
  const { chips, hasTypedDraft, hasFiles, hasTranscripts, hasSnapshots, steering, hasBlockedContext, hasAttachments } =
    declineContextFlags(draft);
  if (!hasAttachments) {
    return declineFeedback
      ? "Sending declines the pending request with your reply as feedback."
      : "Sending declines the pending request and redirects the run.";
  }
  if (hasBlockedContext) {
    return hasTypedDraft
      ? "Remove attached terminal or review context before replying to an approval."
      : "Type a reply and remove attached terminal or review context before replying to an approval.";
  }
  if (hasSnapshots) return "Review the pending request before sending your snapshot.";
  const subject = describeAttached(chips, hasFiles, hasTranscripts);
  if (declineFeedback) {
    return hasTypedDraft
      ? `Sending declines the pending request with only your typed reply as feedback. ${subject} aren't sent as feedback and stay in your draft.`
      : `Type a reason to decline with feedback. ${subject} aren't sent as approval feedback and stay in your draft.`;
  }
  if (!hasTypedDraft) {
    return `Type a reply to decline the pending request and redirect the run. ${subject} stay in your draft until you send.`;
  }
  if (steering && (hasFiles || hasTranscripts)) {
    const kept = describeAttached([], hasFiles, hasTranscripts);
    return chips.length > 0
      ? `Sending declines the pending request and steers the run with your reply and attached chips. ${kept} stay in your draft when steering.`
      : `Sending declines the pending request and steers the run with only your typed reply. ${kept} stay in your draft when steering.`;
  }
  return "Sending declines the pending request and redirects the run with your reply and attached context.";
}

/** Accessible keyboard shortcut hint aligned with pending approval state. */
export function composerHelpText(
  pendingCount: number,
  declineFeedback: boolean,
  draft?: PendingDeclineDraft,
): string {
  if (pendingCount > 1) return "Review the pending requests before sending. Shift+Enter for a new line";
  if (pendingCount === 1) {
    const { hasTypedDraft, hasSnapshots, hasBlockedContext, hasAttachments } = declineContextFlags(draft);
    if (hasBlockedContext) {
      return "Remove attached terminal or review context before replying to an approval. Shift+Enter for a new line";
    }
    if (hasSnapshots) {
      return "Review the pending request or remove the snapshot before sending. Shift+Enter for a new line";
    }
    if (hasAttachments && !hasTypedDraft) {
      return declineFeedback
        ? "Type a reason to decline and reply with feedback, Shift+Enter for a new line"
        : "Type a reply to decline and redirect, Shift+Enter for a new line";
    }
    return declineFeedback
      ? "Enter to decline and reply with feedback, Shift+Enter for a new line"
      : "Enter to decline and redirect, Shift+Enter for a new line";
  }
  return "Enter to send, Shift+Enter for a new line";
}

/** The text area over its styled mirror. */
export function ComposerField({
  field,
  mirror,
  thread,
  engine,
  draft,
  styled,
  layout,
  compacting,
  serviceDown,
  pendingHere,
  suggestOpen = false,
  listboxId,
  activeOptionId,
  setDraft,
  setCaret,
  setHighlight,
  setMenuDismissed,
  onKeyDown,
  onPaste,
}: {
  field: RefObject<HTMLTextAreaElement | null>;
  mirror: RefObject<HTMLDivElement | null>;
  thread: Thread;
  engine: EngineStatus | null;
  draft: string;
  styled: ReturnType<typeof composerMarkup> | null;
  layout: string;
  compacting: boolean;
  serviceDown: boolean;
  pendingHere: readonly unknown[];
  suggestOpen?: boolean;
  listboxId?: string;
  activeOptionId?: string;
  setDraft(threadId: string, text: string): void;
  setCaret(caret: number): void;
  setHighlight(index: number): void;
  setMenuDismissed(dismissed: boolean): void;
  onKeyDown(event: KeyboardEvent<HTMLTextAreaElement>): void;
  onPaste(event: ClipboardEvent<HTMLTextAreaElement>): void;
}) {
  const docked = Boolean(useDockedThreadHeader()?.active);

  return (
    <div className="composer-field">
    {styled ? (
      <div ref={mirror} className="composer-mirror" aria-hidden>
        {styled.map((span, at) => (
          <span key={at} data-md={span.kind === "text" ? undefined : span.kind}>
            {span.text}
          </span>
        ))}
        {"\n"}
      </div>
    ) : null}
    <textarea
      ref={field}
      data-styled={styled ? true : undefined}
      onScroll={(event) => {
        if (mirror.current) mirror.current.scrollTop = event.currentTarget.scrollTop;
      }}
      rows={1}
      value={draft}
      onChange={(event) => {
        setDraft(thread.id, event.target.value);
        setCaret(event.target.selectionStart);
        setHighlight(0);
        setMenuDismissed(false);
      }}
      onSelect={(event) => setCaret(event.currentTarget.selectionStart)}
      onKeyDown={onKeyDown}
      onPaste={onPaste}
      dir="auto"
      aria-label={`Message ${thread.title}`}
      aria-describedby={thread.lifecycle?.relation === "side_chat" ? "side-composer-help" : "composer-help"}
      aria-autocomplete="list"
      aria-expanded={suggestOpen}
      aria-controls={suggestOpen ? listboxId : undefined}
      aria-activedescendant={activeOptionId}
      placeholder={
        compacting
          ? "Waiting for compact to finish"
          : serviceDown
          ? "Draft saved. Waiting for Orbyn."
          : pendingHere.length > 1
          ? "Review the pending requests before sending"
          : pendingHere.length === 1
          ? engine?.capabilities.decline_feedback
            ? "Type a reply to decline with feedback"
            : "Reply to decline and redirect"
          : layout === "phone" || docked
          ? "Ask anything…"
          : "Ask anything. @ files, $ skills, / commands"
      }
      data-autofocus={layout === "phone" ? undefined : true}
    />
    </div>
  );
}
