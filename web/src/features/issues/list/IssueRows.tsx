import { useRef, useState, type KeyboardEvent, type ReactNode } from "react";
import { LinkedThreadsChip } from "../linking/LinkedThreadsChip";
import { useIssueLinkIndex } from "../model/links";
import { TRACKER_NAMES, type IssueSummary } from "../contract";
import { safeHref } from "../../../lib/links";
import { useAsync } from "../../../lib/useAsync";
import { useUi } from "../../../product/state/ui";
import { Button } from "../../../ui/controls";
import { issuesApi, useApiVersion } from "../api";
import { StartThreadDialog } from "../linking/StartThreadDialog";
import { compactAge } from "../../../lib/format";
import { IssueGlyph } from "./IssueGlyph";
import { closedWords, ownStateName, refKey, stateWord } from "../model/model";

export function IssuesHead() {
  return (
    <div className="iss-head" aria-hidden>
      <span>Title and tracker</span>
      <span>Labels</span>
      <span>State</span>
      <span>Assignees</span>
      <span>Updated</span>
    </div>
  );
}

const initials = (login: string) => login.slice(0, 2).toUpperCase();

function Overflow({ kind, items }: { kind: "labels" | "assignees"; items: ReactNode[] }) {
  const [expanded, setExpanded] = useState(false);
  const extra = items.length - 3;
  const noun = extra === 1 ? kind.slice(0, -1) : kind;
  return (
    <>
      {expanded ? items : items.slice(0, 3)}
      {extra > 0 ? (
        <button type="button" className="iss-clear" aria-expanded={expanded}
          aria-label={expanded ? `Show less (${kind})` : `+${extra} more ${noun}`} onClick={() => setExpanded(!expanded)}>
          {expanded ? "Show less" : `+${extra}`}
        </button>
      ) : null}
    </>
  );
}

/** Check the latest links on demand before opening a draft, including work attached since the list loaded. */
function QuickStart({ issue, close }: { issue: IssueSummary; close(): void }) {
  const version = useApiVersion();
  const read = useAsync(`issues:quick-start:${version}:${refKey(issue)}`, (signal) => issuesApi().get(issue, signal));
  if (read.status === "ready") return <StartThreadDialog issue={read.data} onClose={close} />;
  return (
    <span className="iss-work">
      {read.status === "loading" ? <span role="status">Reading the issue…</span> : (
        <><span role="alert">Couldn’t read the issue. {read.error.message}</span><Button small onClick={() => void read.reload()}>Retry</Button></>
      )}
      <Button small onClick={close}>Cancel</Button>
    </span>
  );
}

function IssueWork({ issue, ids }: { issue: IssueSummary; ids: string[] | undefined }) {
  const [starting, setStarting] = useState(false);
  const pushToast = useUi((state) => state.pushToast);
  const href = safeHref(issue.url);
  const copy = async () => {
    if (!href) return;
    try {
      await navigator.clipboard.writeText(href);
      pushToast("Copied");
    } catch {
      pushToast("Couldn’t copy the issue link.");
    }
  };
  const tracker = TRACKER_NAMES[issue.tracker];
  const context = issue.scope ? `${issue.display_key} (${tracker}, ${issue.scope})` : `${issue.display_key} (${tracker})`;
  return (
    <span className="iss-work" onClick={(event) => event.stopPropagation()}>
      {ids?.length ? <LinkedThreadsChip action issue={{ linked_threads: ids }} /> : (
        <button className="iss-clear" type="button" aria-label={`Start a thread for ${context}`} onClick={() => setStarting(true)}>Start a thread</button>
      )}
      {href ? <button className="iss-clear" type="button" aria-label={`Copy link for ${context}`} onClick={() => void copy()}>Copy link</button> : null}
      {starting ? <QuickStart issue={issue} close={() => setStarting(false)} /> : null}
    </span>
  );
}

export function IssueRows({ issues, onOpen, active }: { active?: string; issues: IssueSummary[]; onOpen(issue: IssueSummary): void }) {
  const links = useIssueLinkIndex();
  const listRef = useRef<HTMLUListElement>(null);

  const onListKeyDown = (event: KeyboardEvent<HTMLUListElement>) => {
    const target = event.target as HTMLElement | null;
    if (target?.closest("input, textarea, select, [contenteditable='true'], [role='dialog']")) return;
    if (event.key !== "ArrowDown" && event.key !== "ArrowUp") return;
    const buttons = listRef.current?.querySelectorAll<HTMLButtonElement>(".iss-open");
    if (!buttons || buttons.length === 0) return;
    const current = Array.from(buttons).findIndex((btn) => btn === document.activeElement || btn.closest("li")?.contains(document.activeElement));
    if (current < 0) return;
    event.preventDefault();
    const next = event.key === "ArrowDown" ? Math.min(current + 1, buttons.length - 1) : Math.max(current - 1, 0);
    buttons[next]?.focus();
  };

  return (
    <ul ref={listRef} className="iss-rows" aria-label="Issues" onKeyDown={onListKeyDown}>
      {issues.map((issue) => (
        <li key={refKey(issue)} data-selected={active === JSON.stringify([issue.tracker, issue.scope, issue.key]) || undefined} onClick={(event) => {
          if (!(event.target as HTMLElement).closest("button, a, [role=dialog]")) onOpen(issue);
        }}>
          <span className="iss-cell-title">
            <button type="button" className="iss-open" aria-current={active === JSON.stringify([issue.tracker, issue.scope, issue.key]) || undefined} data-queue-key={refKey(issue)} onClick={() => onOpen(issue)}>{issue.title}</button>
            <span className="iss-sub">{issue.display_key} · {TRACKER_NAMES[issue.tracker]}{issue.author ? ` · opened by ${issue.author.login}` : ""}{closedWords(issue) ? ` · ${closedWords(issue)}` : ""}</span>
            {links && (!active || links.get(refKey(issue))?.length) ? <IssueWork issue={issue} ids={links.get(refKey(issue))} /> : null}
          </span>
          <span className="iss-labels">
            <Overflow kind="labels" items={issue.labels.map((label, at) => <span key={`${at}:${label.name}`} className="iss-label">{label.name}</span>)} />
          </span>
          <span className="iss-state"><IssueGlyph state={issue.state} />{stateWord(issue.state)}{ownStateName(issue.state) ? <span className="iss-state-name"> · {ownStateName(issue.state)}</span> : null}</span>
          <span className="iss-people">
            {issue.assignees.length === 0 ? <span className="iss-quiet">None</span> : (
              <Overflow kind="assignees" items={issue.assignees.map((who) => (
                <span key={who.login} className="iss-avatar" title={who.login}>
                  <span aria-hidden>{initials(who.login)}</span><span className="sr-only">{who.login}</span>
                </span>
              ))} />
            )}
          </span>
          <time className="iss-age" dateTime={issue.updated_at}>{compactAge(issue.updated_at)}</time>
        </li>
      ))}
    </ul>
  );
}

export function IssuesSkeleton() {
  return (
    <ul className="iss-skel" aria-hidden>
      {Array.from({ length: 6 }, (_, at) => (
        <li key={at}>
          <span className="iss-bar" style={{ width: `${55 + ((at * 13) % 30)}%`, height: 12 }} />
          <span className="iss-bar" style={{ width: 70, height: 10 }} />
          <span className="iss-bar" style={{ width: 48, height: 10 }} />
          <span className="iss-bar" style={{ width: 28, height: 18, borderRadius: 9 }} />
          <span className="iss-bar" style={{ width: 24, height: 10 }} />
        </li>
      ))}
    </ul>
  );
}

/**
 * The one row after the last issue of the whole list while any tracker has more: one click asks for the next page, and a second click
 * while it loads does nothing. When a page failed, a line next to the button says what failed in the service's words; the button is the retry.
 */
export function LoadMoreRow({ busy, failure, onLoad }: { busy: boolean; failure?: string | null; onLoad(): void }) {
  return (
    <div className="iss-more">
      <button type="button" className="iss-state-btn" aria-busy={busy || undefined} onClick={() => { if (!busy) onLoad(); }}>
        {busy ? <i className="iss-spin spin" aria-hidden /> : null}Load more
      </button>
      {failure ? <span className="iss-more-fail" role="alert">{failure}</span> : null}
    </div>
  );
}
