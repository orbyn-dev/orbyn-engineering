import { Check, CloudOff, GitPullRequest, Plus, RefreshCw, TriangleAlert, X } from "lucide-react";
import { useEffect, useLayoutEffect, useRef, useState, type FormEvent, type KeyboardEvent } from "react";
import { useCommand } from "../../../product/shell/shortcuts";
import { ApiFailure } from "../api";
import { pullsApi } from "../api";
import type { Thread } from "../../../api/types";
import { useWaited } from "../../../lib/motion";
import { toFailure } from "../../../lib/useAsync";
import { useLayoutWidth } from "../../../lib/useLayout";
import { useNow } from "../../../lib/useNow";
import { useConnection, useConnectionKind } from "../../../product/state/connection";
import { navigate } from "../../../product/state/route";
import { useUi } from "../../../product/state/ui";
import { useWorkspace } from "../../../product/state/workspace";
import { Button, IconButton } from "../../../ui/controls";
import { DRow } from "../../../product/ui/DetailRows";
import { LinkSuggestionChips } from "../../../product/ui/LinkSuggestionChips";
import { parsePullSuggestionNumber, useThreadLinkSuggestions } from "../../../product/state/linkSuggestions";
import type { ThreadLinkSuggestion } from "../../../generated/ThreadLinkSuggestion";
import { captureFocusReturn } from "../../../ui/focusReturn";
import { ToolbarPopover, mergeableKey, repoKey, rowKey, useThreadPullEntry, useThreadPulls, type PullRow } from "../../pulls";
import { useThreadRepos } from "../../repos";
import { GitActionDialog, useGitAvailable } from "../../panels";
import { createPullRequestPlan } from "../../../product/git/plans";
import { checksSummary, chipDot, chipLabel, forgeName, numberLabel, readyToMerge, stateWord, WATCH_TIP } from "../../../product/pulls/labels";
import { PullStepWatch, useStepWatches } from "../../crew";
import type { StepWatch } from "../../../generated/StepWatch";
import { PullRepoFailures } from "./PullRepoFailures";
import "./pullChip.css";
import { agoWords } from "../../../lib/format";

/** Reads the thread's linked pull requests once it shows, and again whenever it changes. */
function useLinked(thread: Thread) {
  const load = useThreadPulls((state) => state.load);
  const syncRepos = useThreadPulls((state) => state.syncRepos);
  const retain = useThreadPulls((state) => state.retain);
  const { id, project_id: projectId } = thread;
  // The entry stays while any consumer (the chip, the details row) shows it, and goes with the last.
  useEffect(() => retain(id), [retain, id]);
  // A list still on its way reads the primary alone, exactly as a thread in one repository always has.
  const { repos, settled } = useThreadRepos(id);
  useEffect(() => {
    void load({ id, project_id: projectId }, true);
  }, [load, id, projectId]);
  useEffect(() => {
    if (settled) void syncRepos({ id, project_id: projectId }, repos);
  }, [syncRepos, settled, repos, id, projectId]);
  return useThreadPullEntry(thread.id);
}

function Skeleton() {
  return (
    <div className="pr-row" data-skeleton aria-busy="true">
      <span className="pr-title">
        <span className="pr-skel" style={{ width: 220, height: 12 }} />
      </span>
      <span className="pr-watch">
        <span className="pr-skel" style={{ width: 30, height: 18, borderRadius: 9 }} />
      </span>
      <span className="pr-meta">
        <span className="pr-skel" style={{ width: 170, height: 10 }} />
      </span>
    </div>
  );
}

/** A pull request number typed in: links it to the thread, or says there is no such one. */
export function LinkForm({ thread, host = "The host", onDone, onCancel }: { thread: Thread; host?: string; onDone(): void; onCancel(): void }) {
  const load = useThreadPulls((state) => state.load);
  const [value, setValue] = useState("");
  const [error, setError] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);
  const [failed, setFailed] = useState(false);
  const submit = (event: FormEvent) => {
    event.preventDefault();
    const number = Number(/^#?(\d{1,16})$/.exec(value.trim())?.[1]);
    if (!Number.isSafeInteger(number) || number < 1) {
      setError("Enter a pull request number.");
      return;
    }
    setBusy(true);
    setError(null);
    pullsApi.link(thread.id, number).then(
      () => {
        void load(thread);
        onDone();
      },
      (failure: unknown) => {
        setBusy(false);
        // A 404 says there is no such pull request. Another 4xx is the service's own answer and is shown as it is;
        // only a server error or no answer at all reads as the host not answering, which Retry can help.
        const status = failure instanceof ApiFailure ? failure.status : 0;
        const refused = status >= 400 && status < 500 && status !== 404 && status !== 408 && status !== 429;
        setFailed(status !== 404 && !refused);
        setError(status === 404 ? `No pull request #${number} in this repository.` : refused ? toFailure(failure).message : `${host} didn’t answer.`);
      },
    );
  };
  return (
    <form className="pr-link-form" onSubmit={submit}>
      <div className="pr-head">Link a pull request</div>
      <label className="pr-link-label">
        <span>Pull request number</span>
        <span className="pr-link-field" data-invalid={error ? "" : undefined}>
          <span aria-hidden>#</span>
          <input aria-label="Pull request number" inputMode="numeric" maxLength={17} value={value} autoFocus onChange={(event) => setValue(event.target.value)} />
        </span>
      </label>
      {error ? (
        <p className="pr-link-error" role="alert">
          {error}
        </p>
      ) : null}
      <div className="pr-link-acts">
        <Button small onClick={onCancel}>
          Cancel
        </Button>
        <Button type="submit" small tone="primary" disabled={busy}>
          {failed ? "Retry" : "Link"}
        </Button>
      </div>
    </form>
  );
}

function Row({ thread, row, onOpen, stepWatch, canWatch, keepOpenWhenEmpty }: { thread: Thread; row: PullRow; onOpen(): void; stepWatch?: StepWatch; canWatch: boolean; keepOpenWhenEmpty?: boolean }) {
  const { pull, repo } = row;
  const entry = useThreadPullEntry(thread.id);
  const setWatch = useThreadPulls((state) => state.setWatch);
  const pushToast = useUi((state) => state.pushToast);
  const offline = useConnectionKind() === "offline";
  const load = useThreadPulls((state) => state.load);
  const word = stateWord(pull);
  const ready = readyToMerge(pull, entry.mergeable[mergeableKey(repo, pull.number)]);
  const summary = checksSummary(pull);
  const project = useWorkspace((state) => state.projects.data?.find((one) => one.id === thread.project_id)?.name);
  const watching = (entry.watchedByRepo[repoKey(repo)] ?? []).includes(pull.number);
  const repoId = repo.primary ? undefined : repo.id;
  const name = repo.name ? `${repo.name} ` : "";
  const unlink = async (from: HTMLElement) => {
    // Focus goes to the next row's first control, else the previous row's, else "Link a pull request…";
    // when the last row unmounts the header chip itself, focus returns to a stable header control.
    const row = from.closest(".pr-row");
    const sibling = (step: "nextElementSibling" | "previousElementSibling") =>
      row?.[step]?.matches(".pr-row") ? row[step]!.querySelector<HTMLElement>(".pr-open") : null;
    const last = (entry.pulls?.length ?? 0) <= 1;
    const target = last && !keepOpenWhenEmpty
      ? document.querySelector<HTMLElement>("[data-details-toggle], [aria-label='Thread menu']")
      : (sibling("nextElementSibling") ?? sibling("previousElementSibling") ?? row?.closest(".pr-pop")?.querySelector<HTMLElement>(".pr-link") ?? null);
    // Inside an open list the shared rule would refuse the target, so a row or "Link…" takes focus directly.
    const inside = target !== null && !!target.closest(".pr-pop");
    const back = inside ? null : captureFocusReturn(target);
    try {
      await (repoId === undefined ? pullsApi.unlink(thread.id, pull.number) : pullsApi.unlink(thread.id, pull.number, repoId));
      await load(thread);
      if (back) back.restore();
      else target?.focus();
    } catch (failure) {
      pushToast(`Couldn't do that. ${toFailure(failure).message}`);
    }
  };
  return (
    <div className="pr-row">
      <button
        type="button"
        className="pr-open"
        aria-label={`${name}${numberLabel(pull)} ${pull.title}`}
        onClick={() => {
          onOpen();
          const detailRepoId = "detailRepoId" in repo ? repo.detailRepoId : repoId;
          navigate({ name: "pulls", project: thread.project_id, number: pull.number, ...(detailRepoId === undefined ? {} : { repo: detailRepoId }) });
        }}
      >
        <span className="pr-title">
          <span className="pr-num">{name}{numberLabel(pull)}</span>
          <b>{pull.title}</b>
        </span>
        <span className="pr-meta">
          {word ? <span className="pr-state">{word}</span> : <span className="pr-quiet">Draft</span>}
          {ready ? <span className="pr-ready">Ready to merge</span> : null}
          {summary ? (
            <span className="pr-checks" data-tone={summary.tone}>
              {summary.tone === "pass" ? <Check size={12} aria-hidden /> : null}
              {summary.tone === "fail" ? <X size={12} aria-hidden /> : null}
              {summary.tone === "running" ? <i className="spin" aria-hidden /> : null}
              {summary.text}
            </span>
          ) : null}
          <span className="pr-branch">{[project, pull.head].filter(Boolean).join(" · ")}</span>
        </span>
      </button>
      <label className="pr-watch" data-disabled={offline || !!stepWatch || undefined} title={stepWatch ? "Stop watching checks before turning on Watch." : WATCH_TIP}>
        <span>Watch</span>
        <input
          type="checkbox"
          role="switch"
          aria-label={`Watch ${name}${numberLabel(pull)}`}
          checked={watching}
          disabled={offline || !!stepWatch}
          onChange={(event) => {
            setWatch(thread.id, pull.number, event.target.checked, repoId).catch((failure: unknown) =>
              pushToast(`Couldn't do that. ${toFailure(failure).message}`),
            );
          }}
        />
      </label>
      <button type="button" className="pr-unlink" aria-label={`Unlink ${numberLabel(pull)}${repo.name ? ` (${repo.name})` : ""}`} onClick={(event) => void unlink(event.currentTarget)}>
        Unlink
      </button>
      {canWatch && (pull.state === "open" || stepWatch) && <PullStepWatch
        target={{ thread_id: thread.id, project_id: thread.project_id, repo_id: repo.repoId ?? repoId ?? thread.project_id, wireRepoId: repo.primary ? null : (repo.id ?? null), number: pull.number }}
        watch={stepWatch} legacy={watching} offline={offline} />}
    </div>
  );
}

/**
 * The thread's linked pull requests: a row each with its status, checks, and a Watch switch, then
 * Refresh and when it was read. The chip's popover and the details card's Pull requests row both
 * show this, so a change in one is a change in the other.
 */
export function PullList({ thread, onOpen, focusFirst, sheet = false, keepOpenWhenEmpty = false }: { thread: Thread; onOpen(): void; focusFirst?: boolean; sheet?: boolean; keepOpenWhenEmpty?: boolean }) {
  const entry = useThreadPullEntry(thread.id);
  const refresh = useThreadPulls((state) => state.refresh);
  const load = useThreadPulls((state) => state.load);
  const retryFailed = useThreadPulls((state) => state.retryFailed);
  const offline = useConnectionKind() === "offline";
  const now = useNow(true, 30_000);
  const [linking, setLinking] = useState(false);
  const root = useRef<HTMLDivElement>(null);
  const waited = useWaited(entry.busy && entry.pulls === null);
  const updating = useWaited(entry.busy);
  const pulls = entry.pulls ?? [];
  const rows = entry.rows ?? [];
  const remote = useConnection((state) => state.remote);
  const watchRepos = rows.map((row) => ({
    repoId: row.repo.repoId ?? (row.repo.primary ? thread.project_id : row.repo.id!),
    wireRepoId: row.repo.primary ? null : (row.repo.id ?? null),
  })).filter((entry, index, all) =>
    Boolean(entry.repoId) && all.findIndex((other) => other.repoId === entry.repoId && other.wireRepoId === entry.wireRepoId) === index);
  const watches = useStepWatches(thread.project_id, thread.id, watchRepos);
  const loaded = entry.pulls !== null;
  const multi = entry.repos !== null;
  const firstFailed = !multi && entry.pulls === null && entry.failed;
  const hasRetry = firstFailed || (multi && entry.failedRepos.length > 0);
  // Leaving the form (Cancel, or a pull request linked) puts focus back on "Link a pull request…".
  const wasLinking = useRef(false);
  const didFocus = useRef(false);
  const autoFocused = useRef<HTMLElement | null>(null);
  const awaitingPrimary = useRef(false);
  useEffect(() => {
    if (linking) wasLinking.current = true;
    else if (wasLinking.current) {
      wasLinking.current = false;
      awaitingPrimary.current = false;
      root.current?.querySelector<HTMLElement>(".pr-link")?.focus();
    }
  }, [linking]);
  useEffect(() => {
    if (!focusFirst || linking) return;
    const container = root.current;
    if (!container) return;
    const active = document.activeElement;
    const panel = container.closest<HTMLElement>(".pulls-pop") ?? container;
    const focusDropped =
      !active ||
      active === document.body ||
      active === document.documentElement ||
      (active instanceof Element && active.matches(":disabled"));
    const focusInPanel = !!active && panel.contains(active);
    if (didFocus.current && !focusDropped && !focusInPanel) return;
    const shouldFocus =
      !didFocus.current ||
      focusDropped ||
      (awaitingPrimary.current && active === autoFocused.current);
    if (!shouldFocus) return;
    const target = container.querySelector<HTMLElement>(
      ".pr-open:not(:disabled), .pr-retry:not(:disabled), .pr-link:not(:disabled)",
    );
    if (!target) return;
    didFocus.current = true;
    if (active !== target) target.focus();
    autoFocused.current = target;
    awaitingPrimary.current = target.classList.contains("pr-link") && (entry.busy || !loaded);
  }, [focusFirst, linking, loaded, entry.busy, rows.length, hasRetry]);
  // Opening the list reads it again, so what it shows is current.
  useEffect(() => {
    void load(thread);
    // Once, as the list opens.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, []);
  const move = (event: KeyboardEvent<HTMLDivElement>) => {
    if (event.defaultPrevented || (event.key !== "ArrowDown" && event.key !== "ArrowUp")) return;
    if ((event.target as HTMLElement).closest("input[type=text], input:not([type]), select, textarea, dialog")) return;
    const rows = [...(root.current?.querySelectorAll<HTMLElement>(".pr-open") ?? [])];
    const at = rows.findIndex((row) => row.closest(".pr-row")?.contains(document.activeElement));
    const next = rows[at + (event.key === "ArrowDown" ? 1 : -1)];
    if (!next) return;
    event.preventDefault();
    next.focus();
  };
  const ago = entry.loadedAt === null ? "" : agoWords(entry.loadedAt, now);
  const title = pulls.length === 1 ? null : pulls.length > 1 ? `${pulls.length} linked pull requests` : "Linked pull requests";
  const primary = entry.rows?.find((row) => row.repo.primary);
  const host = forgeName(primary?.pull.url ?? pulls[0]?.url);
  if (linking) return <div className="pr-pop" ref={root} data-sheet={sheet || undefined}><LinkForm thread={thread} host={host} onDone={() => setLinking(false)} onCancel={() => setLinking(false)} /></div>;
  return (
    <div className="pr-pop" ref={root} data-sheet={sheet || undefined} onKeyDown={move}>
      {title ? <div className="pr-head">{title}</div> : null}
      {offline && entry.loadedAt !== null ? (
        <div className="pr-note" role="status">
          <CloudOff size={13} aria-hidden />
          <span>You’re offline. Showing what was loaded {ago}.</span>
        </div>
      ) : firstFailed ? (
        <div className="pr-note" role="alert">
          <TriangleAlert size={13} aria-hidden />
          <span>{host} didn’t answer.</span>
          <Button small className="pr-retry" disabled={entry.busy} onClick={() => void load(thread)}>
            Retry
          </Button>
        </div>
      ) : !multi && entry.failed && entry.loadedAt !== null ? (
        <div className="pr-note" role="status">
          <TriangleAlert size={13} aria-hidden />
          <span>
            {host} didn’t answer. Showing what was loaded {ago}.
          </span>
          <Button small onClick={() => void refresh(thread)}>
            Try again
          </Button>
        </div>
      ) : null}
      {entry.pulls === null ? (
        waited ? (
          <>
            <Skeleton />
            <Skeleton />
            <Skeleton />
          </>
        ) : null
      ) : (
        rows.map((row) => {
          const foundWatch = watches.data?.find((watch) => watch.active && watch.thread_id === thread.id &&
            watch.project_id === thread.project_id && watch.repo_id === (row.repo.repoId ?? (row.repo.primary ? thread.project_id : row.repo.id)) &&
            watch.number === row.pull.number);
          const stepWatch = foundWatch ? { ...foundWatch, wireRepoId: row.repo.primary ? null : (row.repo.id ?? null) } : undefined;
          return <Row key={rowKey(row)} thread={thread} row={row} onOpen={onOpen} keepOpenWhenEmpty={keepOpenWhenEmpty}
            canWatch={!remote && watches.data !== null && (row.repo.primary || !!row.repo.id)}
            stepWatch={stepWatch} />;
        })
      )}
      {!remote && watches.error && <div className="pr-note" role="alert">
        Couldn’t refresh watched checks. <Button small onClick={watches.reload}>Retry</Button>
      </div>}
      {multi ? <PullRepoFailures repos={entry.failedRepos} busy={entry.busy} onRetry={() => void retryFailed(thread.id)} /> : null}
      <button type="button" className="pr-link" aria-expanded={linking} onClick={() => setLinking(true)}>
        <Plus size={14} aria-hidden />
        Link a pull request…
      </button>
      <div className="pr-foot">
        <Button small className="pr-refresh" disabled={offline || entry.busy} onClick={() => { void refresh(thread); if (!remote) void watches.reload(); }}>
          <RefreshCw size={12} aria-hidden />
          Refresh
        </Button>
        <span className="pr-updated">{updating ? "Updating…" : entry.loadedAt === null ? "" : `Updated ${ago}`}</span>
      </div>
    </div>
  );
}

/** The header's pull request chip. A thread with none linked has no chip at all. */
export function PullChip({ thread }: { thread: Thread }) {
  const entry = useLinked(thread);
  const [open, setOpen] = useState<{ anchor: HTMLElement; sheet: boolean } | null>(null);
  const layout = useLayoutWidth();
  const sheet = layout === "phone";
  const pulls = entry.pulls ?? [];
  const multi = entry.repos !== null;
  const failed = (entry.pulls?.length ?? 0) === 0 && (multi ? entry.failedRepos.length > 0 : entry.pulls === null && entry.failed);
  const pushToast = useUi((state) => state.pushToast);
  useCommand("pullRequest.copyNumber", () => {
    const first = pulls[0];
    if (!first) return false;
    void navigator.clipboard?.writeText(`#${first.number}`).then(() => pushToast(`Copied #${first.number}`));
  });
  if (pulls.length === 0 && !failed) return null;
  const label = failed ? "PRs" : chipLabel(pulls);
  const heading = pulls.length === 1 ? "Pull requests" : pulls.length > 1 ? `${pulls.length} linked pull requests` : "Linked pull requests";
  return (
    <>
      <button
        type="button"
        className="pr-chip"
        aria-label={`${label}, Pull requests`}
        aria-haspopup="dialog"
        aria-expanded={open !== null}
        data-pressed={open !== null || undefined}
        onClick={(event) => setOpen(open ? null : { anchor: event.currentTarget, sheet })}
      >
        {failed ? <TriangleAlert size={14} aria-hidden /> : <GitPullRequest size={14} aria-hidden />}
        {label}
        {failed ? null : <span className="pr-dot" data-tone={chipDot(pulls)} aria-hidden />}
      </button>
      {open ? (
        <ToolbarPopover anchor={open.anchor} triggerLabel={label} label="Pull requests" layout={open.sheet ? "sheet" : "popover"} width={392} closeNow={open.sheet && !sheet} onClose={() => setOpen(null)}>
          {(dismiss) =>
            open.sheet ? (
              <>
                <div className="pulls-sheet-top" data-sheet-handle>
                  <span className="pulls-grab" aria-hidden />
                  <div className="pulls-sheet-head">
                    <b>{heading}</b>
                    <IconButton label="Close" onClick={dismiss}>
                      <X size={14} aria-hidden />
                    </IconButton>
                  </div>
                </div>
                <div className="pulls-sheet-body">
                  <PullList thread={thread} sheet focusFirst onOpen={dismiss} />
                </div>
              </>
            ) : (
              <PullList thread={thread} focusFirst onOpen={dismiss} />
            )
          }
        </ToolbarPopover>
      ) : null}
    </>
  );
}

/** The details card's Pull requests row: the number and state, or how many, and the same list opened in place. */
export function PullsRow({ thread }: { thread: Thread }) {
  const entry = useLinked(thread);
  const load = useThreadPulls((state) => state.load);
  const pushToast = useUi((state) => state.pushToast);
  const { suggestions, reload: reloadSuggestions, dismiss } = useThreadLinkSuggestions(thread.id);
  const [expanded, setExpanded] = useState(false);
  const [creating, setCreating] = useState(false);
  const [linking, setLinking] = useState<HTMLElement | null>(null);
  const gitAvailable = useGitAvailable(thread.id);
  const offline = useConnectionKind() === "offline";
  const multi = entry.repos !== null;
  const failed = (entry.pulls?.length ?? 0) === 0 && (multi ? entry.failedRepos.length > 0 : entry.pulls === null && entry.failed);
  const loading = entry.pulls === null && !failed;
  const waited = useWaited(loading);
  const pulls = entry.pulls ?? [];
  const count = pulls.length;
  const linkedNumbers = new Set(pulls.map((pull) => pull.number));
  const pullSuggestions = suggestions.filter((item) => {
    if (item.kind !== "pull") return false;
    const number = parsePullSuggestionNumber(item);
    return number === null || !linkedNumbers.has(number);
  });
  const acceptSuggestion = async (suggestion: ThreadLinkSuggestion) => {
    const number = parsePullSuggestionNumber(suggestion);
    if (number === null) return;
    try {
      await pullsApi.link(thread.id, number);
      await Promise.all([load(thread), reloadSuggestions()]);
    } catch (failure) {
      pushToast(`Couldn’t link pull request. ${toFailure(failure).message}`);
    }
  };
  const dismissSuggestion = async (suggestion: ThreadLinkSuggestion) => {
    try {
      await dismiss({ kind: suggestion.kind, target_key: suggestion.target_key });
    } catch (failure) {
      pushToast(`Couldn’t dismiss suggestion. ${toFailure(failure).message}`);
    }
  };
  const suggestionChips = (
    <LinkSuggestionChips suggestions={pullSuggestions} onLink={acceptSuggestion} onDismiss={dismissSuggestion} />
  );
  // A pull request linked from the empty row turns it into the count row: focus goes there.
  const linkedFromEmpty = useRef(false);
  const rowButton = useRef<HTMLDivElement>(null);
  const emptyActions = useRef<HTMLSpanElement>(null);
  const pendingRetryFocus = useRef<{ threadId: string; trigger: HTMLElement | null; seenBusy: boolean } | null>(null);
  useEffect(() => {
    if (count > 0 && linkedFromEmpty.current) {
      linkedFromEmpty.current = false;
      captureFocusReturn(rowButton.current?.querySelector("button") ?? null).restore();
    }
  }, [count]);
  useLayoutEffect(() => {
    const pending = pendingRetryFocus.current;
    if (!pending) return;
    if (pending.threadId !== thread.id) {
      pendingRetryFocus.current = null;
      return;
    }
    if (entry.busy || loading) {
      pending.seenBusy = true;
      return;
    }
    const triggerGone = !pending.trigger || !pending.trigger.isConnected;
    if (!pending.seenBusy && !triggerGone) return;
    pendingRetryFocus.current = null;
    if (!triggerGone) return;
    const active = document.activeElement;
    if (active && active !== document.body && active !== document.documentElement && active.isConnected) return;
    const target =
      rowButton.current?.querySelector<HTMLElement>('button[aria-label="Pull requests"]') ??
      emptyActions.current?.querySelector<HTMLElement>("button");
    target?.focus();
  }, [thread.id, entry.busy, loading, failed, count]);
  const retryPulls = (trigger: HTMLElement) => {
    const active = document.activeElement;
    if (!active || active === document.body || active === document.documentElement || active === trigger || trigger.contains(active)) {
      pendingRetryFocus.current = { threadId: thread.id, trigger, seenBusy: false };
    }
    void load(thread);
  };
  const icon = <GitPullRequest size={16} aria-hidden />;
  if (loading) return <DRow icon={icon} label="Pull requests" loading waited={waited} skeleton={70} />;
  if (failed) {
    return (
      <DRow
        icon={icon}
        label="Pull requests"
        value={<span className="t3">{offline ? "Offline" : `${forgeName(undefined)} didn’t answer`}</span>}
        extra={
          offline ? null : (
            <Button small tone="quiet" onClick={(event) => retryPulls(event.currentTarget)}>
              Try again
            </Button>
          )
        }
      />
    );
  }
  if (count === 0) {
    return (
      <>
        <DRow
          icon={icon}
          label="Pull requests"
          value={<span className="t3">No pull request yet</span>}
          sub={
            <span ref={emptyActions} className="dlinks">
              {gitAvailable ? (
                <>
                  <button type="button" className="dlink" onClick={() => setCreating(true)}>
                    Open a pull request
                  </button>
                  <span> · </span>
                </>
              ) : null}
              <button type="button" className="dlink" aria-haspopup="dialog" onClick={(event) => setLinking(linking ? null : event.currentTarget)}>
                Link by number
              </button>
            </span>
          }
        />
        {creating ? <GitActionDialog thread={thread} plan={createPullRequestPlan()} onClose={() => setCreating(false)} /> : null}
        {suggestionChips}
        {linking ? (
          <ToolbarPopover anchor={linking} label="Link by number" width={260} onClose={() => setLinking(null)}>
            {(dismiss) => <LinkForm thread={thread} onDone={() => { linkedFromEmpty.current = true; void reloadSuggestions(); dismiss(); }} onCancel={dismiss} />}
          </ToolbarPopover>
        ) : null}
      </>
    );
  }
  const first = pulls[0];
  const word = count === 1 && first ? (stateWord(first) ?? "Draft") : null;
  return (
    <div ref={rowButton}>
      <DRow
        icon={icon}
        label="Pull requests"
        ariaLabel="Pull requests"
        expanded={expanded}
        onClick={() => setExpanded(!expanded)}
        value={
          count === 1 && first ? (
            <>
              <span className="t2">{numberLabel(first)}</span>
              <span className="pillx">{word}</span>
            </>
          ) : (
            <span className="t2">{count} pull requests</span>
          )
        }
      >
        {expanded ? <PullList thread={thread} onOpen={() => undefined} /> : null}
      </DRow>
      {suggestionChips}
    </div>
  );
}
