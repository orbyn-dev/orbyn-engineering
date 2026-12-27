import { CircleDot, Eye } from "lucide-react";
import { useLayoutEffect, useRef, useState } from "react";
import type { Thread } from "../../../api/types";
import type { ThreadLinkSuggestion } from "../../../generated/ThreadLinkSuggestion";
import { useConnectionKind } from "../../../product/state/connection";
import { parseIssueSuggestion, useThreadLinkSuggestions } from "../../../product/state/linkSuggestions";
import { useUi } from "../../../product/state/ui";
import { DRow } from "../../../product/ui/DetailRows";
import { LinkSuggestionChips } from "../../../product/ui/LinkSuggestionChips";
import { useTrackers, issuesApi } from "../api";
import { TRACKER_NAMES, type IssueRef, type IssueTarget, type TrackerRow } from "../contract";
import { IssueGlyph } from "../list/IssueGlyph";
import { LinkIssueDialog } from "./LinkIssueDialog";
import { useThreadIssues } from "../model/links";
import { reasonOf, refKey, stateWord } from "../model/model";
import { useThreadIssueWatches } from "../model/watches";
import "../issues.css";

const ISSUE_WATCH_TIP = "Notifies you when this issue changes state or gets new comments.";

function resolveSuggestionTarget(suggestion: ThreadLinkSuggestion, rows: TrackerRow[] | null): IssueTarget | null {
  const { scope, key, inferredTracker } = parseIssueSuggestion(suggestion);
  if (!key) return null;
  const connected = rows?.filter((row) => row.connected) ?? [];
  if (inferredTracker) {
    const match = connected.find((row) => row.tracker === inferredTracker);
    const resolvedScope = scope ?? match?.scope ?? null;
    if (match && resolvedScope) return { tracker: inferredTracker, scope: resolvedScope, key };
  }
  if (scope) {
    const byScope = connected.find((row) => row.scope?.toLowerCase() === scope.toLowerCase());
    if (byScope) return { tracker: byScope.tracker, scope, key };
  }
  if (connected.length === 1) {
    const only = connected[0]!;
    const resolvedScope = scope ?? only.scope ?? null;
    if (resolvedScope) return { tracker: only.tracker, scope: resolvedScope, key };
  }
  return null;
}

function IssueLine({
  thread,
  issue,
  watching,
  rowRef,
  onToggleWatch,
  onOpen,
  onUnlinked,
}: {
  thread: Thread;
  issue: IssueRef;
  watching: boolean;
  rowRef?: (node: HTMLDivElement | null) => void;
  onToggleWatch(): Promise<void>;
  onOpen(): void;
  onUnlinked(hadFocus: boolean): Promise<void>;
}) {
  const pushToast = useUi((state) => state.pushToast);
  const offline = useConnectionKind() === "offline";
  const [busy, setBusy] = useState(false);
  const [watchBusy, setWatchBusy] = useState(false);
  // One click, one write: a second press while the first is in flight is not a second write, even before a render.
  const pending = useRef(false);
  const watchPending = useRef(false);
  const rootRef = useRef<HTMLDivElement | null>(null);
  const unlink = async () => {
    if (pending.current) return;
    pending.current = true;
    const active = document.activeElement;
    const hadFocus = !active || active === document.body || active === document.documentElement || Boolean(rootRef.current?.contains(active));
    setBusy(true);
    try {
      await issuesApi().unlink(thread.id, issue);
      await onUnlinked(hadFocus);
    } catch (failure) {
      pending.current = false;
      setBusy(false);
      pushToast(`Couldn’t unlink it. Nothing changed. ${reasonOf(failure)}`);
    }
  };
  const toggleWatch = async () => {
    if (watchPending.current) return;
    watchPending.current = true;
    setWatchBusy(true);
    try {
      await onToggleWatch();
    } catch (failure) {
      pushToast(`Couldn’t update watch. ${reasonOf(failure)}`);
    } finally {
      watchPending.current = false;
      setWatchBusy(false);
    }
  };
  return (
    <div className="iss-ditem" ref={(node) => { rootRef.current = node; rowRef?.(node); }}>
      <div className="iss-ditem-top">
        <button
          type="button"
          className="iss-ditem-open"
          aria-label={`${issue.display_key} ${issue.title}`}
          title={issue.title}
          onClick={onOpen}
        >
          <span className="t2 iss-dkey">{TRACKER_NAMES[issue.tracker]} · {issue.display_key}</span>
          <span className="pillx iss-dstate"><IssueGlyph state={issue.state} size={12} />{stateWord(issue.state)}</span>
        </button>
        <span className="iss-dacts">
          <button
            type="button"
            className="iss-watch-btn"
            aria-pressed={watching}
            aria-label={watching ? `Stop watching ${issue.display_key}` : `Watch ${issue.display_key}`}
            title={ISSUE_WATCH_TIP}
            disabled={offline || watchBusy}
            onClick={() => void toggleWatch()}
          >
            <Eye size={12} aria-hidden />
            <span>{watching ? "Watching" : "Watch"}</span>
          </button>
          <button
            type="button"
            className="iss-dunlink"
            aria-label={`Unlink ${issue.display_key}`}
            disabled={busy}
            onClick={() => void unlink()}
          >
            Unlink
          </button>
        </span>
      </div>
      <button type="button" className="iss-dtitle" title={issue.title} onClick={onOpen}>{issue.title}</button>
    </div>
  );
}

/**
 * The Details card's Issues row, under Pull requests: one line per linked issue with its state as a shape and a word, the key, the
 * title and the tracker, and Watch / Unlink on the line (Unlink removes the link from this thread only and leaves the issue alone).
 * Pressing a line opens the issue beside the thread. Unlinked issue URLs observed during a run appear as suggestion chips.
 */
export function IssuesRow({ thread, onOpened }: { thread: Thread; onOpened?(): void }) {
  const { issues, reload, unlinked } = useThreadIssues(thread.id);
  const { isWatching, setWatching, reload: reloadWatches } = useThreadIssueWatches(thread.id);
  const { suggestions, reload: reloadSuggestions, dismiss } = useThreadLinkSuggestions(thread.id);
  const { rows } = useTrackers();
  const openFileTab = useUi((state) => state.openFileTab);
  const pushToast = useUi((state) => state.pushToast);
  const [linking, setLinking] = useState<string | null>(null);
  const rowRefs = useRef(new Map<string, HTMLDivElement>());
  const linkButtonRef = useRef<HTMLButtonElement>(null);
  const activeThreadIdRef = useRef(thread.id);
  activeThreadIdRef.current = thread.id;
  const pendingUnlinkRef = useRef<{ removedKey: string; fallbackKey: string | null } | null>(null);

  useLayoutEffect(() => { pendingUnlinkRef.current = null; }, [thread.id]);

  useLayoutEffect(() => {
    const pending = pendingUnlinkRef.current;
    if (!pending || issues.some((issue) => refKey(issue) === pending.removedKey)) return;
    pendingUnlinkRef.current = null;
    const active = document.activeElement;
    if (active && active !== document.body && active !== document.documentElement) return;
    const fallbackRow = pending.fallbackKey ? rowRefs.current.get(pending.fallbackKey) : undefined;
    const target =
      fallbackRow?.querySelector<HTMLElement>("button.iss-dunlink:not(:disabled)") ??
      fallbackRow?.querySelector<HTMLElement>("button:not(:disabled)") ??
      linkButtonRef.current;
    target?.focus({ preventScroll: true });
  }, [issues]);

  const linkedKeys = new Set(issues.map((issue) => `${issue.scope}#${issue.key}`.toLowerCase()));
  const issueSuggestions = suggestions.filter(
    (item) => item.kind === "issue" && !linkedKeys.has(item.target_key.toLowerCase()),
  );

  if (rows === null && issues.length === 0 && issueSuggestions.length === 0) return null;

  const acceptSuggestion = async (suggestion: ThreadLinkSuggestion) => {
    const target = resolveSuggestionTarget(suggestion, rows);
    if (!target) {
      const parsed = parseIssueSuggestion(suggestion);
      setLinking(parsed.key ? `#${parsed.key}` : suggestion.url);
      return;
    }
    try {
      await issuesApi().link(thread.id, target);
      await Promise.all([reload(), reloadSuggestions()]);
    } catch {
      const parsed = parseIssueSuggestion(suggestion);
      setLinking(parsed.key ? `#${parsed.key}` : suggestion.url);
    }
  };

  const dismissSuggestion = async (suggestion: ThreadLinkSuggestion) => {
    try {
      await dismiss({ kind: suggestion.kind, target_key: suggestion.target_key });
    } catch (failure) {
      pushToast(`Couldn’t dismiss suggestion. ${reasonOf(failure)}`);
    }
  };

  const icon = <CircleDot size={16} aria-hidden />;
  const link = <button ref={linkButtonRef} type="button" className="iss-dlink" aria-haspopup="dialog" onClick={() => setLinking("")}>Link an issue…</button>;
  return (
    <>
      {issues.length === 0 ? (
        <DRow icon={icon} label="Issues" value={<span className="t3">None linked</span>} sub={<span className="dlinks">{link}</span>} />
      ) : (
        <>
          <DRow icon={icon} label="Issues" value={issues.length > 1 ? link : undefined} />
          <div className="iss-dlist">
            {issues.map((issue, index) => {
              const key = refKey(issue);
              return (
                <IssueLine
                  key={key}
                  thread={thread}
                  issue={issue}
                  watching={isWatching(issue)}
                  rowRef={(node) => {
                    if (node) rowRefs.current.set(key, node);
                    else rowRefs.current.delete(key);
                  }}
                  onToggleWatch={() => setWatching(issue, !isWatching(issue))}
                  onUnlinked={async (hadFocus) => {
                    if (hadFocus && activeThreadIdRef.current === thread.id) {
                      const sibling = issues[index + 1] ?? issues[index - 1] ?? null;
                      pendingUnlinkRef.current = { removedKey: key, fallbackKey: sibling ? refKey(sibling) : null };
                    }
                    unlinked(issue);
                    await reloadWatches();
                  }}
                  onOpen={() => { openFileTab({ kind: "issue", tracker: issue.tracker, scope: issue.scope, key: issue.key }); onOpened?.(); }}
                />
              );
            })}
          </div>
        </>
      )}
      <LinkSuggestionChips suggestions={issueSuggestions} onLink={acceptSuggestion} onDismiss={dismissSuggestion} />
      {linking !== null ? (
        <LinkIssueDialog
          thread={thread}
          initialQuery={linking}
          onClose={() => {
            setLinking(null);
            void reloadSuggestions();
          }}
        />
      ) : null}
    </>
  );
}
