import { ArrowLeft, ExternalLink as ExternalIcon, GitMerge, GitPullRequest, GitPullRequestClosed, GitPullRequestDraft } from "lucide-react";
import { useEffect, useLayoutEffect, useRef, useState, type FocusEvent } from "react";
import { useQueuePlace } from "../../../lib/useQueueReturn";
import { relativeTime, compactAge } from "../../../lib/format";
import { safeHref } from "../../../lib/links";
import { useWaited } from "../../../lib/motion";
import { useAsync } from "../../../lib/useAsync";
import { useLayoutWidth } from "../../../lib/useLayout";
import { routeHref } from "../../../product/state/route";
import { useWorkspace } from "../../../product/state/workspace";
import { PageBar } from "../../../product/ui/PageBar";
import { Button } from "../../../ui/controls";
import { viewportBounds } from "../../../ui/usePopover";
import { StatusPill, type StatusPillTone } from "../../../ui/native";
import { ApiFailure } from "../../../api/client";
import { Markdown } from "../../content";
import { issuesApi, useApiVersion, useEditOffered } from "../api";
import { activityEventWords, capped, closedWords, isIssueKey, isTracker, linkedChecksWord, pullWord, stateWord } from "../model/model";
import { TRACKER_NAMES, type IssueDetail as Detail, type LinkedPullRequest } from "../contract";
import { CommentBox } from "./IssueComment";
import { IssueTitle, PickerEditor, useDescriptionEditor, type EditProps, type IssueWriter, type TextEdit } from "./IssueEdit";
import { Person } from "../list/IssuePerson";
import { ReactionBar } from "./IssueReactions";
import { IssueStateButton } from "./IssueStateMenu";
import { LinkedThreadsChip } from "../linking/LinkedThreadsChip";
import { LinkThreadDialog } from "../linking/LinkThreadDialog";
import { reloadIssueLinks, useIssueThreads } from "../model/links";
import { RelatedIssuesSection } from "../matching/RelatedIssuesSection";
import { StartThreadDialog } from "../linking/StartThreadDialog";

const LINKED_FOCUS_MARGIN = { scrollMarginBlock: "12px" } as const;
const EMBEDDED_START_FOCUS_MARGIN = { scrollMarginBlock: "12px" } as const;
const STANDALONE_START_FOCUS_MARGIN = {
  scrollMarginTop: "calc(var(--titlebar-h, 44px) + 12px)",
  scrollMarginBottom: "12px",
} as const;

const FOCUS_OUTLINE_CLEARANCE_PX = 4;
const FOCUS_REVEAL_TARGET_PX = 12;

function overlappingHeaderBottom(element: HTMLElement, rect: DOMRect, viewportTop: number): number {
  let bottom = viewportTop;
  const candidates = document.querySelectorAll<HTMLElement>(
    '.titlebar[data-bar="float"] > :not(.titlebar-drag), .topbar, header, [data-sticky-header]',
  );
  for (const candidate of candidates) {
    if (candidate === element || candidate.contains(element)) continue;
    const style = getComputedStyle(candidate);
    if (style.display === "none" || style.visibility === "hidden") continue;
    const isFloatingBarItem = !!candidate.parentElement?.matches('.titlebar[data-bar="float"]');
    if (!isFloatingBarItem && style.position !== "fixed" && style.position !== "sticky") continue;
    const hdr = candidate.getBoundingClientRect();
    if (hdr.width <= 0 || hdr.height <= 0) continue;
    if (hdr.right <= rect.left || hdr.left >= rect.right) continue;
    const topEdge = isFloatingBarItem
      ? (candidate.parentElement?.getBoundingClientRect().top ?? hdr.top)
      : hdr.top;
    if (topEdge <= bottom + 1 && hdr.bottom > bottom) bottom = hdr.bottom;
  }
  return bottom;
}

function isFocusVisible(element: HTMLElement): boolean {
  try { return element.matches(":focus-visible"); } catch { return true; }
}

/**
 * Native Shift+Tab focus-scroll can align a button flush with its scrollport, viewport, or floating header under root
 * CSS `zoom`. Only nudge scroll when `element` currently owns keyboard-visible focus and its outline clearance is clipped.
 */
function ensureFocusOutlineClearance(element: HTMLElement): void {
  if (document.activeElement !== element || document.documentElement.dataset.input === "pointer") return;
  const style = getComputedStyle(element);
  if (style.outlineStyle === "none" && !isFocusVisible(element)) return;

  const { scale } = viewportBounds();
  const outlineViewportPx =
    style.outlineStyle === "none"
      ? 0
      : ((Number.parseFloat(style.outlineWidth) || 0) + (Number.parseFloat(style.outlineOffset) || 0)) * scale;
  const requiredClearance = Math.max(FOCUS_OUTLINE_CLEARANCE_PX, FOCUS_OUTLINE_CLEARANCE_PX * scale, outlineViewportPx);
  const targetClearance = Math.max(requiredClearance, FOCUS_REVEAL_TARGET_PX * scale);

  const rootScroller = (document.scrollingElement as HTMLElement | null) ?? document.documentElement;
  const innerContainers: HTMLElement[] = [];
  for (let node = element.parentElement; node && node !== rootScroller; node = node.parentElement) {
    const { overflowY } = getComputedStyle(node);
    if (overflowY === "auto" || overflowY === "scroll" || overflowY === "overlay") innerContainers.push(node);
  }

  const initialRect = element.getBoundingClientRect();
  if (initialRect.width === 0 && initialRect.height === 0) return;

  let rectTop = initialRect.top;
  let rectBottom = initialRect.bottom;
  const headerBottom = overlappingHeaderBottom(element, initialRect, 0);

  const allContainers = [...innerContainers, rootScroller];
  const viewportTop = Math.max(0, headerBottom);

  for (const container of allContainers) {
    const isRoot = container === rootScroller;
    const scrollScale = isRoot ? 1 : scale;
    const effectiveTop = isRoot
      ? viewportTop
      : Math.max(container.getBoundingClientRect().top + container.clientTop * scale, headerBottom);
    const topSpace = rectTop - effectiveTop;
    if (topSpace < requiredClearance && container.scrollTop > 0) {
      const step = Math.min(container.scrollTop, Math.ceil((targetClearance - topSpace) / scrollScale));
      if (step > 0) {
        container.scrollTop -= step;
        const deltaViewport = step * scrollScale;
        rectTop += deltaViewport;
        rectBottom += deltaViewport;
      }
    }
  }

  for (const container of allContainers) {
    const isRoot = container === rootScroller;
    const scrollScale = isRoot ? 1 : scale;
    const cRect = isRoot ? null : container.getBoundingClientRect();
    const containerTop = isRoot ? viewportTop : Math.max(cRect!.top + container.clientTop * scale, viewportTop);
    const innerBottom = !isRoot && container.clientHeight > 0
      ? cRect!.top + (container.clientTop + container.clientHeight) * scale
      : Number.POSITIVE_INFINITY;
    const containerBottom = isRoot
      ? window.innerHeight
      : Math.min(window.innerHeight, cRect!.bottom - container.clientTop * scale, innerBottom);
    const bottomSpace = containerBottom - rectBottom;
    if (bottomSpace < requiredClearance) {
      const maxScrollTop = Math.max(0, container.scrollHeight - container.clientHeight);
      const availableDown = Math.max(0, maxScrollTop - container.scrollTop);
      const maxHeadroom = Math.max(0, Math.floor((rectTop - (containerTop + requiredClearance)) / scrollScale));
      const step = Math.min(availableDown, maxHeadroom, Math.ceil((targetClearance - bottomSpace) / scrollScale));
      if (step > 0) {
        container.scrollTop += step;
        const deltaViewport = step * scrollScale;
        rectTop -= deltaViewport;
        rectBottom -= deltaViewport;
      }
    }
  }
}

function LinkedThreads({ issue, link, onLinked }: { issue: Detail; link(threadId: string): Promise<boolean>; onLinked(): void }) {
  const { threadIds, loaded, failed, retry } = useIssueThreads(issue);
  const threads = useWorkspace((state) => state.threads);
  const [linking, setLinking] = useState(false);
  const known = threadIds.flatMap((id) => (threads[id] ? [threads[id]] : []));
  const cardRef = useRef<HTMLElement>(null);
  const headingRef = useRef<HTMLHeadingElement>(null);
  const firstLinkRef = useRef<HTMLAnchorElement>(null);
  const retryRef = useRef<HTMLButtonElement>(null);
  const wasFailedRef = useRef(failed);
  const prevKnownCountRef = useRef(known.length);
  const pendingRetryFocusRef = useRef(false);
  const firstKnownId = known[0]?.id ?? null;
  const issueId = `${issue.tracker}\0${issue.scope}\0${issue.key}`;
  const prevIssueRef = useRef(issueId);

  useLayoutEffect(() => {
    if (prevIssueRef.current !== issueId) {
      prevIssueRef.current = issueId;
      pendingRetryFocusRef.current = false;
      wasFailedRef.current = failed;
      prevKnownCountRef.current = known.length;
      return;
    }
    const prevKnownCount = prevKnownCountRef.current;
    prevKnownCountRef.current = known.length;
    const revealCardFocus = () => {
      const focused = document.activeElement;
      if (focused instanceof HTMLElement && cardRef.current?.contains(focused) && !focused.closest("dialog")) {
        focused.scrollIntoView?.({ block: "nearest" });
      }
    };
    const active = document.activeElement;
    const lost = !active || active === document.body || active === document.documentElement;
    if (failed) {
      wasFailedRef.current = true;
      if (pendingRetryFocusRef.current && lost) {
        retryRef.current?.focus({ preventScroll: true });
      }
      if (known.length > prevKnownCount) {
        revealCardFocus();
      }
      return;
    }
    const wasFailed = wasFailedRef.current;
    if (wasFailed && loaded) {
      wasFailedRef.current = false;
      const shouldRestore = pendingRetryFocusRef.current;
      pendingRetryFocusRef.current = false;
      if (shouldRestore && lost) {
        const target = firstKnownId ? firstLinkRef.current : headingRef.current;
        target?.focus({ preventScroll: true });
      }
    }
    if (!loaded || (known.length <= prevKnownCount && !wasFailed)) return;
    // Keep a focused card control (such as Link to a thread… after tabbing away from Retry) in view when returning links expand the card.
    revealCardFocus();
  }, [issueId, failed, loaded, firstKnownId, known.length]);

  const retryButtonProps = {
    ref: retryRef,
    style: LINKED_FOCUS_MARGIN,
    onFocus: () => {
      pendingRetryFocusRef.current = true;
    },
    onBlur: () => {
      if (retryRef.current?.isConnected) pendingRetryFocusRef.current = false;
    },
    onClick: () => {
      pendingRetryFocusRef.current = document.activeElement === retryRef.current;
      void retry();
    },
  };

  return (
    <section ref={cardRef} className="iss-card" role="group" aria-label="Linked threads">
      <h2 ref={headingRef} tabIndex={-1} style={LINKED_FOCUS_MARGIN}>Linked threads</h2>
      {known.length === 0 && failed ? (
        // The thread links are their own read: only this card says it failed, and the facts and the pull requests stay.
        <div className="iss-start-fail" role="alert">
          <span className="iss-quiet">Couldn’t read the linked threads. Nothing changed.</span>
          <Button {...retryButtonProps}>Retry</Button>
        </div>
      ) : known.length === 0 ? <p className="iss-quiet">{loaded ? "No thread is linked to this issue yet." : ""}</p> : (
        <ul className="iss-threads">
          {known.map((thread, index) => (
            <li key={thread.id}>
              <a ref={index === 0 ? firstLinkRef : undefined} href={routeHref({ name: "thread", id: thread.id })} style={LINKED_FOCUS_MARGIN}>
                <b>{thread.title}</b>
                <span className="iss-quiet">{thread.active_run ? "Running" : compactAge(thread.updated_at)}</span>
                <span className="iss-quiet">{[thread.engine, thread.worktree?.branch].filter(Boolean).join(" · ")}</span>
              </a>
            </li>
          ))}
        </ul>
      )}
      {failed && known.length > 0 ? (
        // The read after a link failed while the card still lists what it knew: the header counts the linked threads from
        // the issue's own read and can already show the new one, so the card says it is behind and Retry reads it again
        // (the link write itself already succeeded and is not repeated).
        <div className="iss-start-fail" role="alert">
          <span className="iss-quiet">Couldn’t refresh the linked threads. The list may be out of date.</span>
          <Button {...retryButtonProps}>Retry</Button>
        </div>
      ) : null}
      <div className="iss-thread-acts">
        <Button style={LINKED_FOCUS_MARGIN} onClick={() => setLinking(true)}>Link to a thread…</Button>
      </div>
      {linking ? <LinkThreadDialog issue={issue} link={link} onClose={() => setLinking(false)} onLinked={onLinked} /> : null}
    </section>
  );
}

const PULL_ICON = { merged: GitMerge, closed: GitPullRequestClosed, draft: GitPullRequestDraft, open: GitPullRequest } as const;

/**
 * One pull request the tracker reports against the issue. Its words are the tracker's text, capped; only a plain https address is
 * opened. Its checks are the same counts the pull request list carries, in that list's words; absent checks are unknown and draw
 * nothing, never "No checks".
 */
function PullRow({ pull }: { pull: LinkedPullRequest }) {
  const href = safeHref(pull.url);
  const word = pullWord(pull);
  const checks = linkedChecksWord(pull.checks);
  const Icon = PULL_ICON[pull.state === "open" && pull.is_draft ? "draft" : pull.state];
  const body = (
    <>
      <span className="iss-pr-line">
        <Icon size={14} aria-hidden />
        <b>{capped(pull.title, 200)}</b>
        {word ? <span className="iss-pr-state">{word}</span> : null}
      </span>
      <span className="iss-pr-sub">
        <span>#{pull.number}</span>
        <span>{capped(pull.repository, 80)}</span>
        {pull.closes_issue ? <span>Closes this issue</span> : null}
        {checks ? (
          <span className="iss-pr-checks" data-tone={checks.tone}>
            <span className="sr-only">Checks </span>
            {checks.label}
          </span>
        ) : null}
      </span>
    </>
  );
  return <li>{href ? <a href={href} target="_blank" rel="noopener noreferrer">{body}</a> : <span className="iss-pr-plain">{body}</span>}</li>;
}

/** What the tracker reports of its own accord, in its order. A link's checks are drawn when the tracker reported them; unknown draws nothing. */
function LinkedPullRequests({ pulls }: { pulls: LinkedPullRequest[] }) {
  // Shown only when the tracker reports a pull request: an empty card on every issue says nothing.
  if (pulls.length === 0) return null;
  return (
    <section className="iss-card" role="group" aria-label="Linked pull requests">
      <h2>{`Linked pull requests · ${pulls.length}`}</h2>
      <ul className="iss-prs">{pulls.map((pull, at) => <PullRow key={`${at}:${pull.repository}#${pull.number}`} pull={pull} />)}</ul>
    </section>
  );
}

function Entry({ issue }: { issue: Detail }) {
  return (
    <article className="iss-entry">
      <header>{issue.author ? <Person login={issue.author.login} /> : <span className="iss-quiet">Unknown author</span>}<span className="iss-quiet">opened {relativeTime(issue.created_at).toLowerCase()}</span></header>
      {/* Escaped Markdown through the app's safe renderer: no HTML, and remote images stay links. */}
      <div className="iss-body"><Markdown text={issue.body} remoteImages="link" /></div>
    </article>
  );
}

/** The post with the description editor and the reaction bar: the header's pencil, and the editor in place of the text while it is open. */
function EditableEntry({ issue, edit }: { issue: Detail; edit: TextEdit }) {
  const { pencil, editor, editing } = useDescriptionEditor(edit);
  return (
    <article className="iss-entry">
      <header>{issue.author ? <Person login={issue.author.login} /> : <span className="iss-quiet">Unknown author</span>}<span className="iss-quiet">opened {relativeTime(issue.created_at).toLowerCase()}</span>{pencil}</header>
      {editing ? editor : <div className="iss-body"><Markdown text={issue.body} remoteImages="link" /></div>}
      <ReactionBar issue={issue} write={edit.write} writing={edit.writing} />
    </article>
  );
}

/** The issue's own state changes, oldest first, as one quiet row each: a dot, the sentence, then the time on the right. */
function Activity({ events }: { events: Detail["activity"] }) {
  if (!events || events.length === 0) return null;
  return (
    <ul className="iss-activity" aria-label="Activity">
      {events.map((event, at) => (
        <li key={`${at}:${event.kind}:${event.at}`} className="iss-activity-row">
          <span className="iss-activity-words">{activityEventWords(event)}</span>
          <span className="iss-activity-age">{relativeTime(event.at).toLowerCase()}</span>
        </li>
      ))}
    </ul>
  );
}

/** `page` is the issue as a page: it adds the description pencil (Planned until the service offers editing) and the linked pull requests after the description; the panel tab does not. */
export function Body({ issue, page = false, edit }: { issue: Detail; page?: boolean; edit?: TextEdit }) {
  const content = (
    <>
      {page && edit ? <EditableEntry issue={issue} edit={edit} /> : <Entry issue={issue} />}
      {page ? <LinkedPullRequests pulls={issue.linked_pull_requests} /> : null}
      <Activity events={issue.activity} />
      {issue.comments.map((comment) => (
        <article key={comment.id} className="iss-entry">
          <header>{comment.author ? <Person login={comment.author.login} /> : <span className="iss-quiet">Unknown author</span>}<span className="iss-quiet">{relativeTime(comment.created_at).toLowerCase()}</span></header>
          <div className="iss-body"><Markdown text={comment.body} remoteImages="link" /></div>
        </article>
      ))}
    </>
  );
  return page ? content : <div className="iss-main">{content}</div>;
}

/** The issue's facts. `host` is the host the tracker reports for its connection, shown as text only when there is one. */
function Facts({ issue, edit, host }: { issue: Detail; edit: EditProps; host?: string | null }) {
  return (
    <section className="iss-card" role="group" aria-label="Facts">
      <dl>
        <dt>State</dt><dd><IssueStateButton issue={issue} write={edit.write} writing={edit.writing} /></dd>
        <dt>Tracker</dt><dd>{TRACKER_NAMES[issue.tracker]}</dd>
        {host ? <><dt>Host</dt><dd>{host}</dd></> : null}
        <dt>Author</dt><dd>{issue.author?.login ?? "Unknown"}</dd>
        <dt>Assignees</dt><dd>{issue.assignees.length === 0 ? <span className="iss-quiet">None</span> : issue.assignees.map((who) => <Person key={who.login} login={who.login} />)}<PickerEditor kind="assignees" {...edit} /></dd>
        <dt>Labels</dt><dd>{issue.labels.length === 0 ? <span className="iss-quiet">None</span> : issue.labels.map((label, at) => <span key={`${at}:${label.name}`} className="iss-label">{label.name}</span>)}<PickerEditor kind="labels" {...edit} /></dd>
        <dt>Opened</dt><dd>{relativeTime(issue.created_at).toLowerCase()}</dd>
        {closedWords(issue) ? <><dt>Closed</dt><dd>{relativeTime(issue.closed_at!).toLowerCase()}</dd></> : null}
        <dt>Updated</dt><dd>{relativeTime(issue.updated_at).toLowerCase()}</dd>
      </dl>
    </section>
  );
}

// Keep a pending write in the queue while the detail is unmounted. A returning
// screen reads the tracker again instead of accepting the old screen's snapshot.
const issueWrites = () => new Map<string, { onReturn?: () => void }>();

/** One issue as a page. Start a thread is a click; the state, description, labels and assignees are written only when the service offers them, one write at a time. */
export function IssueDetail({ tracker, scope, issueKey, host, cacheScope }: { cacheScope?: string; tracker: string; scope: string; issueKey: string; host?: string | null }) {
  const version = useApiVersion();
  const phone = useLayoutWidth() === "phone";
  const [starting, setStarting] = useState(false);
  const pointerFocusRef = useRef(false);
  useEffect(() => {
    const clear = () => { pointerFocusRef.current = false; };
    window.addEventListener("pointerup", clear, true);
    window.addEventListener("keydown", clear, true);
    return () => {
      window.removeEventListener("pointerup", clear, true);
      window.removeEventListener("keydown", clear, true);
    };
  }, []);
  const startThreadFocusProps = {
    onPointerDown: () => { pointerFocusRef.current = true; },
    onMouseDown: () => { pointerFocusRef.current = true; },
    onBlur: () => { pointerFocusRef.current = false; },
    onFocus: (event: FocusEvent<HTMLButtonElement>) => {
      const fromPointer = pointerFocusRef.current;
      pointerFocusRef.current = false;
      if (!fromPointer) ensureFocusOutlineClearance(event.currentTarget);
    },
  };
  const offered = useEditOffered();
  const embedded = !!cacheScope;
  const detailKey = "issues:detail:" + JSON.stringify([cacheScope, version, host, tracker, scope, issueKey]);
  const matches = (issue: Detail) => issue.tracker === tracker && issue.scope === scope && issue.key === issueKey;
  const activeKey = useRef<string | null>(detailKey);
  const metadata = useRef<{ key: string; states: Detail["states"]; reactions: Detail["reactions"] } | null>(null);
  const metadataRead = useRef(0);
  const read = useAsync(detailKey, async (signal) => {
    if (!isTracker(tracker) || !isIssueKey(issueKey)) throw new ApiFailure("not_found", "No such tracker.", 404);
    const generation = ++metadataRead.current;
    const next = await issuesApi().get({ tracker, scope, key: issueKey }, signal);
    if (!matches(next)) throw new ApiFailure("wrong_issue", "This answer belongs to another issue.", 409);
    const held = metadata.current?.key === detailKey ? metadata.current : null;
    const merged = { ...next, states: next.states ?? held?.states, reactions: next.reactions ?? held?.reactions };
    // A stale read or a previous connection must not replace current issue metadata.
    if (generation === metadataRead.current && activeKey.current === detailKey) {
      metadata.current = { key: detailKey, states: merged.states, reactions: merged.reactions };
    }
    return merged;
  }, { keep: embedded });
  const waited = useWaited(read.status === "loading");
  // One write at a time on this page, whichever control makes it: a second click, or another control, while one is in flight is
  // refused and calls nothing. The answer is the updated issue and replaces what is shown; the fields a write leaves out are kept.
  const writes = useQueuePlace(issueWrites);
  const writeKey = JSON.stringify([version, host, tracker, scope, issueKey]);
  const [writing, setWriting] = useState(() => writes.has(writeKey));
  const { reloadNow } = read;
  useLayoutEffect(() => {
    activeKey.current = detailKey;
    const pending = writes.get(writeKey);
    setWriting(!!pending);
    if (pending) pending.onReturn = () => {
      setWriting(false);
      void reloadNow();
    };
    return () => {
      activeKey.current = null;
      if (pending) delete pending.onReturn;
    };
  }, [detailKey, writeKey, writes, reloadNow]);
  const finishWrite = () => {
    const pending = writes.get(writeKey);
    writes.delete(writeKey);
    if (activeKey.current === detailKey) setWriting(false);
    pending?.onReturn?.();
  };
  const shown = useRef(read.data);
  shown.current = read.data;
  const write: IssueWriter = async (call) => {
    if (writes.has(writeKey)) return null;
    writes.set(writeKey, {});
    setWriting(true);
    try {
      const next = await call();
      if (!matches(next)) throw new ApiFailure("wrong_issue", "Couldn’t confirm the updated issue.", 409);
      // States and the reaction counts come from some answers only (a plain detail read carries no reactions), so a write must not
      // empty what the page already showed: the bar would blink off after an unrelated edit.
      const previous = activeKey.current === detailKey ? shown.current : null;
      const merged = { ...next, states: next.states ?? previous?.states, reactions: next.reactions ?? previous?.reactions };
      if (activeKey.current === detailKey) {
        metadataRead.current += 1;
        metadata.current = { key: detailKey, states: merged.states, reactions: merged.reactions };
        read.setData(merged);
      }
      void reloadIssueLinks(version);
      return next;
    } finally {
      finishWrite();
    }
  };
  // The card's link is a write on this page too: it takes the same guard, then reads the links again from a read that starts
  // after the write, so the card lists the thread the tracker now holds rather than an answer read before it.
  const linkThread = async (threadId: string): Promise<boolean> => {
    const target = read.data;
    if (!target || writes.has(writeKey)) return false;
    writes.set(writeKey, {});
    setWriting(true);
    try {
      await issuesApi().link(threadId, target);
      // The write confirmed this link even if the later detail read fails. Merge into the current
      // issue, not the pre-write snapshot, and never copy another issue's fields after navigation.
      const current = shown.current;
      if (activeKey.current === detailKey && current && current.tracker === target.tracker && current.scope === target.scope && current.key === target.key) {
        metadataRead.current += 1;
        read.setData({ ...current, linked_threads: [...new Set([...current.linked_threads, threadId])] });
      }
      await reloadIssueLinks(version, { afterWrite: true });
      return true;
    } finally {
      finishWrite();
    }
  };
  const back = <a className="iss-back" href={routeHref({ name: "issues" })}><ArrowLeft size={14} aria-hidden />Back to Issues</a>;
  const issue = read.status === "ready" && matches(read.data) ? read.data : null;
  const href = issue ? safeHref(issue.url) : null;
  const display = issue?.display_key ?? (/^\d+$/.test(issueKey) ? `#${issueKey}` : issueKey);
  const headerActions = issue ? (
    embedded ? (
      <>
        {href ? <a className="btn btn-secondary btn-small" href={href} target="_blank" rel="noopener noreferrer"><ExternalIcon size={13} aria-hidden />Open on {TRACKER_NAMES[issue.tracker]}</a> : null}
        <Button small tone="primary" style={EMBEDDED_START_FOCUS_MARGIN} {...startThreadFocusProps} onClick={() => setStarting(true)}>Start a thread</Button>
      </>
    ) : issue.linked_threads.length > 0 ? <LinkedThreadsChip issue={issue} /> : undefined
  ) : undefined;
  return (
    <>
      <PageBar back={embedded ? undefined : { name: "issues" }} actions={headerActions}>
        {issue ? <IssueTitle issue={issue} writeKey={writeKey} refreshing={read.refreshing} offered={offered} write={write} writing={writing} /> : <h1 tabIndex={-1} data-page-title>{embedded ? `Issue ${display}` : "Issue"}</h1>}
        {issue ? (
          <span className="page-sub iss-page-sub">
            <span className="page-sub-item iss-sub-meta" title={`${issue.display_key} · ${TRACKER_NAMES[issue.tracker]} · ${issue.scope}`}>
              {issue.display_key} · {TRACKER_NAMES[issue.tracker]} · {issue.scope}
            </span>
            <StatusPill
              tone={(issue.state.category === "open" ? "working" : issue.state.close_reason === "not_planned" ? "idle" : "done") as StatusPillTone}
              label={stateWord(issue.state)}
            />
            {closedWords(issue) ? <span className="page-sub-item">{closedWords(issue)}</span> : null}
          </span>
        ) : null}
      </PageBar>
      <div className="iss-detail">
        {phone || embedded ? null : back}
        {read.status === "loading" ? (
          waited ? <div className="iss-detail-skel" aria-hidden><span className="iss-bar" style={{ width: "50%", height: 16 }} /><span className="iss-bar" style={{ width: "90%", height: 12 }} /><span className="iss-bar" style={{ width: "80%", height: 12 }} /></div> : null
        ) : read.status === "error" ? (
          <IssueLoadError error={read.error} display={display} tracker={tracker} onRetry={() => void read.reload()} />
        ) : null}
        <div className="iss-cols">
          <div className="iss-left">
            {read.status === "ready" && !embedded ? (
              <div className="iss-actions">
                {href ? <a className="btn btn-secondary" href={href} target="_blank" rel="noopener noreferrer"><ExternalIcon size={14} aria-hidden />Open on {TRACKER_NAMES[read.data.tracker]}</a> : null}
                <Button tone="primary" style={STANDALONE_START_FOCUS_MARGIN} {...startThreadFocusProps} onClick={() => setStarting(true)}>Start a thread</Button>
              </div>
            ) : null}
            <div className="iss-main">
              {read.status === "ready" ? (
                <Body issue={read.data} page edit={{ issue: read.data, offered, write, writing, writeKey, refreshing: read.refreshing }} />
              ) : null}
              <CommentBox
                key={writeKey}
                issue={issue}
                refreshing={read.refreshing}
                failed={read.status === "error" ? (read.error.status === 404 ? "missing" : "retry") : null}
                draftKey={writeKey}
                write={write}
                writing={writing}
              />
            </div>
          </div>
          {read.status === "ready" ? (
            <aside className="iss-right">
              <Facts issue={read.data} edit={{ issue: read.data, offered, write, writing }} host={host} />
              <LinkedThreads issue={read.data} link={linkThread} onLinked={() => { void read.refreshQuietly(); }} />
              <RelatedIssuesSection issue={read.data} />
            </aside>
          ) : null}
        </div>
      </div>
      {starting && issue ? <StartThreadDialog issue={issue} onClose={() => setStarting(false)} /> : null}
    </>
  );
}

export function IssueLoadError({
  error,
  display,
  tracker,
  onRetry,
}: {
  error: ApiFailure;
  display: string;
  tracker: string;
  onRetry(): void;
}) {
  return (
    <div className="iss-block" role="alert">
      {error.status === 404 ? <h2>{`No issue ${display} on ${isTracker(tracker) ? TRACKER_NAMES[tracker] : "that tracker"}.`}</h2> : <><h2>Couldn’t load this issue</h2><p>Nothing changed.</p></>}
      {error.status === 404 ? null : <div className="iss-block-actions"><Button tone="primary" onClick={onRetry}>Retry</Button></div>}
    </div>
  );
}
