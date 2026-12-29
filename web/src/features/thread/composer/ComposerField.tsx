import type { ClipboardEvent, KeyboardEvent, RefObject } from "react";
import type { EngineStatus, Thread } from "../../../api/types";
import { useDockedThreadHeader } from "../../../product/shell/dockedThreadHeader";
import type { composerMarkup } from "./input/composerMarkup";

/** Persistent warning shown above the input whenever sending would decline a pending approval. */
export function pendingDeclineNotice(pendingCount: number, declineFeedback: boolean): string | null {
  if (pendingCount <= 0) return null;
  if (pendingCount > 1) {
    return `${pendingCount} pending requests — review each request before sending.`;
  }
  return declineFeedback
    ? "Sending declines the pending request with your reply as feedback."
    : "Sending declines the pending request and redirects the run.";
}

/** Accessible keyboard shortcut hint aligned with pending approval state. */
export function composerHelpText(pendingCount: number, declineFeedback: boolean): string {
  if (pendingCount > 1) {
    return "Review the pending requests before sending. Shift+Enter for a new line";
  }
  if (pendingCount === 1) {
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
