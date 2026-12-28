import { RefreshCw } from "lucide-react";
import "../../../styles/thread-panels.css";
import "../../../styles/panels/panel-surface.css";
import "../../../styles/toolcalls.css";
import "../../../styles/detailsCard.css";
import "../../../styles/pages.css";
import "../issues.css";
import { useEffect, useId, useMemo, useRef, useState } from "react";
import { relativeTime } from "../../../lib/format";
import { useQueuePlace, useQueuePreview, useQueueReturn, type QueueBookmark } from "../../../lib/useQueueReturn";
import { useWaited } from "../../../lib/motion";
import { useAsync } from "../../../lib/useAsync";
import { isWide, useLayoutWidth } from "../../../lib/useLayout";
import { navigate, useRoute } from "../../../product/state/route";
import { useUi } from "../../../product/state/ui";
import { PageBar } from "../../../product/ui/PageBar";
import { IconButton } from "../../../ui/controls";
import { issuesApi, markNotOffered, useApiVersion, useTrackers } from "../api";
import { TRACKER_NAMES, type IssueList, type IssueQuery, type IssueSummary, type TrackerKind, type TrackerRow } from "../contract";
import { NewIssue, NewIssueNote } from "../detail/IssueCreate";
import { IssueDetail } from "../detail/IssueDetail";
import { IssueListRail } from "../rail/IssueListRail";
import { IssueRows, IssuesHead, IssuesSkeleton, LoadMoreRow } from "./IssueRows";
import { FailedStrips, FailedTrackers, IncompleteIssues, NoIssues, NoScopeStrips, NoMatch, NotConnected, NotReported, Unreachable } from "./IssueStates";
import { IssuesToolbar } from "./IssuesToolbar";
import { isTracker, labelCounts, noQuery, reasonOf, refKey } from "../model/model";

const KEY = "orbyn.issues.tracker";
/** The page remembers the last tracker. Storage can be blocked or empty; the page then starts on every tracker. */
function remembered(): TrackerKind | null {
  try {
    const value = window.localStorage.getItem(KEY);
    return value && isTracker(value) ? value : null;
  } catch { return null; }
}
function remember(tracker: TrackerKind | null): void {
  try {
    if (tracker) window.localStorage.setItem(KEY, tracker);
    else window.localStorage.removeItem(KEY);
  } catch { /* the choice just is not kept */ }
}

/** What a query cannot find, in words: "Nothing in open issues matches “keyboard” with the label perf." */
function noMatchWords(query: IssueQuery): string {
  const where = query.state === "all" ? "these issues" : `${query.state} issues`;
  const parts = [
    ...(query.text ? [`“${query.text}”`] : []),
    ...(query.labels.length > 0 ? [`${query.text ? "with the" : "the"} ${query.labels.length === 1 ? "label" : "labels"} ${query.labels.join(" and ")}`] : []),
    ...(query.assignee === "me" ? ["assigned to you"] : query.assignee === "none" ? ["with no assignee"] : []),
  ];
  return `Nothing in ${where} matches ${parts.join(" ")}.`;
}

interface QueuePlace {
  query?: IssueQuery;
  row: { current: QueueBookmark | null };
  pages: number;
}

type Selection = { tracker: string; scope: string; key: string };
function IssuesList({ trackers, place, wide, detail }: {
  trackers: TrackerRow[]; place: QueuePlace; wide: boolean; detail: Selection | null;
}) {
  const cacheScope = useId();
  const connected = trackers.filter((row) => row.connected);
  const [query, setQuery] = useState<IssueQuery>(() => {
    if (place.query) return place.query;
    const last = remembered();
    return { ...noQuery, tracker: last && trackers.some((row) => row.tracker === last) ? last : null };
  });
  const version = useApiVersion();
  const pushToast = useUi((state) => state.pushToast);
  const phone = useLayoutWidth() === "phone";
  const read = useAsync(`issues:list:${version}:${JSON.stringify(query)}`, (signal) => issuesApi().list(query, signal));
  // A sorted list that the service turns down (a 400, or "no such route") means it does not take `sort`: the control goes back to
  // Planned and the list is asked again in the service's own order. No sorted list is ever shown that was not sorted.
  useEffect(() => {
    if (read.status === "error" && query.sort !== undefined && [400, 404, 405].includes(read.error.status)) {
      markNotOffered("sort");
      setQuery((now) => ({ ...now, sort: undefined }));
    }
  }, [read.status, read.error, query.sort]);
  const loading = read.status === "loading";
  const waited = useWaited(loading);
  // The pages after the first, kept with the answer they follow: a new first answer (a filter, a refresh) drops them.
  const [later, setLater] = useState<{ of: IssueList; issues: IssueSummary[]; next: Record<string, string> } | null>(null);
  const [paging, setPaging] = useState(false);
  // What the last page said when it failed, kept next to Load more; a new first answer, a retry or a page that lands drops it.
  const [pageFailure, setPageFailure] = useState<string | null>(null);
  // A page the service answered with a tracker in `failed`: the rows that came stay, the strip says why, and Load more is the retry.
  const [pageFailed, setPageFailed] = useState<IssueList["failed"]>([]);
  const pagingNow = useRef(false);
  const pages = useRef(0);
  const pageRequest = useRef<AbortController | null>(null);
  const more = later && later.of === read.data ? later : null;
  const issues = useMemo(() => {
    const first = read.data?.issues ?? [];
    return more ? [...first, ...more.issues] : first;
  }, [read.data, more]);
  const nextCursors = more ? more.next : read.data?.next_cursors ?? {};
  // A page still on its way when the first answer changes is dropped: the latest request wins.
  useEffect(() => {
    pageRequest.current?.abort();
    pageRequest.current = null;
    pagingNow.current = false;
    pages.current = 0;
    setPaging(false);
    setPageFailure(null);
    setPageFailed([]);
  }, [read.data]);
  useEffect(() => () => pageRequest.current?.abort(), []);
  const counts = read.data?.counts ?? null;
  // The labels offered are those of the last list that answered, so the panel stays usable while a filter reads again.
  const seen = useRef<{ name: string; count: number }[]>([]);
  if (read.data) seen.current = labelCounts(read.data.issues);
  const [loadedAt, setLoadedAt] = useState<number | null>(null);
  useEffect(() => { if (read.status === "ready" && !read.refreshing) setLoadedAt(Date.now()); }, [read.status, read.refreshing, read.data]);
  const [now, setNow] = useState(() => Date.now());
  useEffect(() => {
    const tick = () => { if (!document.hidden) setNow(Date.now()); };
    const timer = setInterval(tick, 30_000);
    document.addEventListener("visibilitychange", tick);
    return () => { clearInterval(timer); document.removeEventListener("visibilitychange", tick); };
  }, []);

  const picked = query.tracker === null ? null : trackers.find((row) => row.tracker === query.tracker) ?? null;
  const change = (next: IssueQuery) => {
    if (next.tracker !== query.tracker) remember(next.tracker);
    if (wide && detail) navigate({ name: "issues" });
    place.query = next;
    place.row.current = null;
    place.pages = 0;
    setQuery(next);
  };
  const filtered = query.text !== "" || query.labels.length > 0 || query.assignee !== "any";
  const who = query.tracker !== null ? TRACKER_NAMES[query.tracker] : connected.length === 1 ? TRACKER_NAMES[connected[0]!.tracker] : "the tracker";
  const targetTracker = picked?.connected ? picked : connected.length === 1 ? connected[0]! : null;
  const where = targetTracker
    ? targetTracker.scope
      ? `${targetTracker.scope} on ${TRACKER_NAMES[targetTracker.tracker]}`
      : TRACKER_NAMES[targetTracker.tracker]
    : "your trackers";
  const failure = read.status === "error" && !read.data;
  const failed = read.data?.failed ?? [];
  // The trackers the query asks: the picked one, or every connected tracker. The whole list failed only when all of them
  // are in `failed` and no issue came back at all.
  const selected = query.tracker === null ? connected.map((row) => row.tracker) : [query.tracker];
  // A connected tracker (not GitHub, whose scope is the project's remote) with no stored scope, no failure and nothing in the list.
  const noScope = connected
    .filter((row) => row.tracker !== "github" && (row.scope ?? "") === "" && selected.includes(row.tracker) && !failed.some((one) => one.tracker === row.tracker) && !issues.some((issue) => issue.tracker === row.tracker))
    .map((row) => row.tracker);
  const checked = selected.filter((tracker) => !failed.some((one) => one.tracker === tracker) && !noScope.includes(tracker));
  const allFailed = issues.length === 0 && selected.length > 0 && selected.every((tracker) => failed.some((one) => one.tracker === tracker));

  // The "/" key goes to the search box, unless a field already has the keys.
  useEffect(() => {
    const onKey = (event: KeyboardEvent) => {
      if (event.key !== "/" || event.metaKey || event.ctrlKey || event.altKey) return;
      const target = event.target as HTMLElement | null;
      if (target?.closest("input, textarea, select, [contenteditable='true'], [role='dialog']")) return;
      event.preventDefault();
      document.querySelector<HTMLInputElement>(".iss-search input")?.focus();
    };
    document.addEventListener("keydown", onKey);
    return () => document.removeEventListener("keydown", onKey);
  }, []);

  const loadMore = async () => {
    const first = read.data;
    if (pagingNow.current || !first || Object.keys(nextCursors).length === 0) return;
    pagingNow.current = true;
    setPaging(true);
    setPageFailure(null);
    setPageFailed([]);
    pageRequest.current?.abort();
    const request = new AbortController();
    pageRequest.current = request;
    try {
      // The cursors go back exactly as the service gave them, with the same filters.
      const page = await issuesApi().list(query, request.signal, nextCursors);
      if (request.signal.aborted) return;
      const have = new Set([...first.issues, ...(more?.issues ?? [])].map((issue) => `${issue.tracker}:${issue.scope}:${issue.key}`));
      const fresh = page.issues.filter((issue) => !have.has(`${issue.tracker}:${issue.scope}:${issue.key}`));
      // A tracker that failed this page answers no cursor: keep the one it had, so Load more can ask it again.
      const kept = Object.fromEntries(Object.entries(nextCursors).filter(([key]) => !(key in page.next_cursors) && page.failed.some((one) => key.startsWith(`${one.tracker} `))));
      pages.current += 1;
      setLater({ of: first, issues: [...(more?.issues ?? []), ...fresh], next: { ...page.next_cursors, ...kept } });
      setPageFailed(page.failed);
    } catch (failure) {
      if (!request.signal.aborted) {
        pushToast(`Couldn't load more. ${reasonOf(failure)}`);
        setPageFailure(`Couldn’t load more. ${reasonOf(failure)}`);
      }
    } finally {
      if (pageRequest.current === request) {
        pageRequest.current = null;
        pagingNow.current = false;
        setPaging(false);
      }
    }
  };

  // Restore the same number of pages at most, stopping on any failed read or when the selected issue appears.
  const restoring = read.status === "ready" && place.row.current !== null && !pageFailure && !pageFailed.length &&
    pages.current < place.pages && Object.keys(nextCursors).length > 0 && !issues.some((issue) => refKey(issue) === place.row.current?.key);
  useEffect(() => {
    if (restoring && !paging) void loadMore();
  });
  const rememberRow = useQueueReturn(".iss-rows .iss-open", !detail && !loading && !restoring && !paging, place.row);
  const openIssue = (issue: IssueSummary) => {
    rememberRow(refKey(issue));
    place.query = query;
    place.pages = pages.current;
    navigate({ name: "issues", tracker: issue.tracker, scope: issue.scope, key: issue.key });
  };

  const refresh = (
    <IconButton label="Refresh" aria-busy={loading || read.refreshing || undefined} onClick={() => void read.reload()}>
      {loading || read.refreshing ? <i className="iss-spin spin" aria-hidden /> : <RefreshCw size={14} aria-hidden />}
    </IconButton>
  );
  // The page bar's one action (issue-write-new): it reads the trackers the list already has, and Check the list re-reads this list.
  const newIssue = <NewIssue trackers={trackers} preferred={query.tracker} onCheckList={() => void read.reload()} />;
  // While every selected tracker failed there is no update to report: the failed block already says what is wrong.
  const updated = allFailed ? "" : loadedAt ? `Updated ${relativeTime(new Date(loadedAt).toISOString(), now).toLowerCase()}` : "";
  const status = loading ? "Loading" : read.refreshing ? "Refreshing" : updated;

  const preview = useQueuePreview(issues, refKey);
  const shown = wide ? detail ?? preview : null;
  const active = shown && [shown.tracker, shown.scope, shown.key];
  const list = (
    <>
      {wide ? <h1 className="sr-only" data-page-title tabIndex={-1}>Issues</h1> : <PageBar actions={phone ? <>{newIssue}{refresh}</> : <>{newIssue}<span className="iss-upd" role="status">{status}</span>{refresh}</>}>
        <h1 tabIndex={-1} data-page-title>Issues</h1>
      </PageBar>}
      <NewIssueNote trackers={trackers} />
      <IssuesToolbar
        compact={wide}
        actions={wide ? <>{newIssue}{refresh}<span className="sr-only" role="status">{status}</span></> : undefined}
        query={query}
        onQuery={change}
        trackers={trackers}
        counts={counts}
        labels={seen.current}
        shown={read.status === "ready" ? issues.length : null}
        phone={phone}
      />
      <div data-queue className="iss-table" aria-busy={loading || undefined}>
        {picked && !picked.connected ? (
          <NotConnected rows={trackers} />
        ) : loading ? (
          <>
            <IssuesHead />
            {waited ? <IssuesSkeleton /> : null}
          </>
        ) : failure ? (
          <Unreachable
            who={who}
            onRetry={() => void read.reload()}
            onCopy={() => {
              void navigator.clipboard?.writeText(read.error?.message ?? "").then(() => pushToast("Copied"), () => pushToast("Couldn't copy"));
            }}
          />
        ) : allFailed ? (
          <FailedTrackers
            failed={failed}
            onRetry={() => void read.reload()}
            onCopy={() => {
              void navigator.clipboard?.writeText(failed.map((one) => `${TRACKER_NAMES[one.tracker]}: ${one.message}`).join("\n")).then(() => pushToast("Copied"), () => pushToast("Couldn't copy"));
            }}
          />
        ) : (
          <>
            {failed.length > 0 ? <FailedStrips failed={failed} onRetry={() => void read.reload()} /> : null}
            {noScope.length > 0 ? <NoScopeStrips trackers={noScope} /> : null}
            {issues.length === 0 && filtered ? (
              <NoMatch words={noMatchWords(query)} />
            ) : issues.length === 0 && (failed.length > 0 || noScope.length > 0) ? (
              <IncompleteIssues failed={failed} noScope={noScope} checked={checked} state={query.state} />
            ) : issues.length === 0 ? (
              <NoIssues where={where} state={query.state} />
            ) : (
              <>
                <IssuesHead />
                <IssueRows issues={issues} onOpen={openIssue} active={active ? JSON.stringify(active) : undefined} />
                {pageFailed.length > 0 ? <FailedStrips failed={pageFailed} onRetry={() => void loadMore()} /> : null}
                {Object.keys(nextCursors).length > 0 ? <LoadMoreRow busy={paging} failure={pageFailure} onLoad={() => void loadMore()} /> : null}
              </>
            )}
          </>
        )}
      </div>
    </>
  );
  if (!wide) return <div className="iss-page">{list}</div>;
  const host = trackers.find((row) => row.tracker === shown?.tracker)?.host ?? null;
  return (
    <IssueListRail list={list} selected={JSON.stringify(active)}>
      {shown ? <IssueDetail key={JSON.stringify([version, host, active])} cacheScope={cacheScope} tracker={shown.tracker}
        scope={shown.scope} issueKey={shown.key} host={host} /> : (
        <p className="iss-rail-empty">{loading ? "Loading issues…" : "No issue selected"}</p>
      )}
    </IssueListRail>
  );
}

const createIssuePlace = (): QueuePlace => ({ row: { current: null }, pages: 0 });

export function IssuesPage() {
  const route = useRoute();
  const place = useQueuePlace(createIssuePlace);
  const layoutWidth = useLayoutWidth();
  const threeCol = isWide(layoutWidth);
  const { rows, settled } = useTrackers();
  const detail = route.name === "issues" && route.tracker !== undefined && route.scope !== undefined && route.key !== undefined ? { tracker: route.tracker, scope: route.scope, key: route.key } : null;
  // The Facts show the host the service reports for this issue's tracker, from the rows this page already reads.
  const host = detail && rows ? rows.find((row) => row.tracker === detail.tracker)?.host ?? null : null;
  if (settled && rows?.some((row) => row.connected) && (threeCol || !detail)) {
    return <IssuesList trackers={rows} place={place} wide={threeCol} detail={detail} />;
  }
  const body = !settled ? null : rows === null ? (
    <>
      <PageBar><h1 tabIndex={-1} data-page-title>Issues</h1></PageBar>
      <NotReported />
    </>
  ) : !rows.some((row) => row.connected) ? (
    <>
      <PageBar><h1 tabIndex={-1} data-page-title>Issues</h1></PageBar>
      <NotConnected rows={rows} />
    </>
  ) : detail ? (
    <IssueDetail key={JSON.stringify([detail.tracker, detail.scope, detail.key, host])} tracker={detail.tracker} scope={detail.scope} issueKey={detail.key} host={host} />
  ) : null;
  return <div className="iss-page">{body}</div>;
}
