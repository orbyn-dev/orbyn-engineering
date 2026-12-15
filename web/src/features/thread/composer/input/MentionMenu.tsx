import "./mentionMenu.css";
import { Users } from "lucide-react";
import type { ReactNode } from "react";
import { closingProps, Presence } from "../../../../ui/Presence";
import type { Trigger } from "../../../../product/composer/skillMention";
import { BotFace, type BotRole } from "../../../crew";

export interface Suggestion {
  value: string;
  detail: string | null;
  /** What goes in the prompt, when it isn't the trigger and the value. */
  insert?: string;
  /** A thread this row picks: it waits above the draft as a chip, not inline text. */
  thread?: { id: string; title: string };
  /** A pull request this row picks: it waits above the draft as a chip, not inline text. */
  pull?: { number: number; title: string; url: string };
  /** A Crew bot mention row (`@Builder`, `@Reviewer`, `@Researcher`, `@everyone`). */
  bot?: { role: BotRole | "everyone" };
}

/** The name with its matched query marked once, as the frame draws it. */
function marked(value: string, mark: string | undefined): ReactNode {
  if (!mark) return value;
  const at = value.toLowerCase().indexOf(mark.toLowerCase());
  if (at < 0) return value;
  return (
    <>
      {value.slice(0, at)}
      <b>{value.slice(at, at + mark.length)}</b>
      {value.slice(at + mark.length)}
    </>
  );
}

/** The @ and # suggestions above the composer. Leaves by fading, so it takes its rows as a snapshot. */
export function MentionMenu({
  listboxId,
  matches,
  active,
  marker,
  mark,
  closing,
  onHighlight,
  onPick,
}: {
  listboxId?: string;
  matches: Suggestion[];
  active: number;
  marker: string;
  /** The typed query, marked inside each name where it appears. */
  mark?: string;
  closing?: boolean;
  onHighlight?(index: number): void;
  onPick(suggestion: Suggestion): void;
}) {
  return (
    <ul id={closing ? undefined : listboxId} className="mention-menu" role="listbox" aria-label="Suggestions" {...closingProps(closing)}>
      {matches.map((suggestion, at) => {
        const keyKind = suggestion.bot ? "bot" : suggestion.thread ? "thread" : suggestion.pull ? "pull" : "item";
        return (
        <li id={!closing && listboxId ? `${listboxId}-opt-${at}` : undefined} key={`${keyKind}:${suggestion.value}`} role="option" aria-selected={at === active}>
          <button
            type="button"
            tabIndex={-1}
            onMouseEnter={() => onHighlight?.(at)}
            onMouseDown={(event) => event.preventDefault()}
            onClick={() => onPick(suggestion)}
          >
            <span className="mention-name">
              {suggestion.bot ? (
                <span className="crew-mention-icon" aria-hidden="true">
                  {suggestion.bot.role === "everyone" ? (
                    <Users size={15} aria-hidden />
                  ) : (
                    <BotFace role={suggestion.bot.role} size={16} animated={false} />
                  )}
                </span>
              ) : null}
              {marker}
              {marked(suggestion.value, mark)}
            </span>
            {suggestion.detail ? <span className="mention-detail">{suggestion.detail}</span> : null}
          </button>
        </li>
        );
      })}
    </ul>
  );
}

/** x-chat-slash-none: a typed / name that matches no command says so and that Enter sends it as text. */
export function NoSlashMatch({ id, name }: { id?: string; name: string }) {
  return (
    <div id={id} className="mention-menu mention-none" role="status">
      <span className="mention-none-head">Commands</span>
      <span>No command called /{name}</span>
      <span className="mention-none-hint">Press Enter to send it as text.</span>
    </div>
  );
}

function groupHeading(triggerChar: string): string {
  switch (triggerChar) {
    case "/":
      return "Commands";
    case "$":
      return "Skills";
    case "#":
      return "Pull requests";
    default:
      return "Mentions";
  }
}

function emptyMessage(triggerChar: string, query: string): string {
  switch (triggerChar) {
    case "$":
      return query ? `No skills match “${query}”.` : "No skills available.";
    case "#":
      return query ? `No pull requests match #${query}.` : "No open pull requests.";
    case "/":
      return "No commands available.";
    default:
      return query ? `No files or threads match “${query}”.` : "No files or threads found.";
  }
}

/** Loading, empty/no-match, and error states for the suggestion menu (x-chat-suggest). */
export function SuggestStatus({
  id,
  kind,
  triggerChar,
  query,
}: {
  id?: string;
  kind: "loading" | "empty" | "error";
  triggerChar: string;
  query: string;
}) {
  const heading = groupHeading(triggerChar);
  if (kind === "loading") {
    return (
      <div id={id} className="mention-menu mention-none mention-loading" role="status" aria-busy="true">
        <span className="mention-none-head">{heading}</span>
        <span>Loading suggestions…</span>
      </div>
    );
  }
  if (kind === "error") {
    return (
      <div id={id} className="mention-menu mention-none mention-error" role="status">
        <span className="mention-none-head">{heading}</span>
        <span>Couldn’t load suggestions.</span>
        <span className="mention-none-hint">Press Escape to dismiss.</span>
      </div>
    );
  }
  return (
    <div id={id} className="mention-menu mention-none" role="status">
      <span className="mention-none-head">{heading}</span>
      <span>{emptyMessage(triggerChar, query)}</span>
      <span className="mention-none-hint">Press Escape to dismiss.</span>
    </div>
  );
}

/** Renders the active suggestion listbox or its loading/empty/error status above the composer. */
export function SuggestionPopover({
  listboxId,
  trigger,
  status,
  matches,
  active,
  onHighlight,
  onPick,
}: {
  listboxId: string;
  trigger: Trigger | null;
  status: "idle" | "loading" | "ready" | "error";
  matches: Suggestion[];
  active: number;
  onHighlight(index: number): void;
  onPick(suggestion: Suggestion): void;
}) {
  const menuOpen = trigger !== null && matches.length > 0;
  const noSlashMatch = trigger?.char === "/" && trigger.query !== "" && status === "ready" && matches.length === 0 ? trigger.query : null;
  const statusKind = !menuOpen && trigger !== null && noSlashMatch === null && (status === "loading" || status === "error" || status === "ready")
    ? (status === "ready" ? "empty" : status)
    : null;
  return (
    <>
      <Presence>
        {menuOpen ? (
          <MentionMenu
            listboxId={listboxId}
            matches={matches}
            active={active}
            marker={trigger.char}
            mark={trigger.char === "@" ? trigger.query : undefined}
            onHighlight={onHighlight}
            onPick={onPick}
          />
        ) : null}
      </Presence>
      {noSlashMatch !== null ? <NoSlashMatch id={listboxId} name={noSlashMatch} /> : null}
      {statusKind !== null && trigger !== null ? (
        <SuggestStatus id={listboxId} kind={statusKind} triggerChar={trigger.char} query={trigger.query} />
      ) : null}
    </>
  );
}
