import { RefreshCw, Search, X } from "lucide-react";
import "../pulls.css";
import "../pullsWorkspace.css";
import "../styles/pulls-pages.css";
import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import { agoWords, relativeTime } from "../../../lib/format";
import { useQueuePlace, useQueuePreview, useQueueReturn, type QueueBookmark } from "../../../lib/useQueueReturn";
import { useWaited } from "../../../lib/motion";
import { deriveProjectIdentity } from "../../../product/projects/projectIdentity";
import { ApiFailure } from "../api";
import { topics } from "../../../lib/dataRefresh";
import { toFailure, useAsync } from "../../../lib/useAsync";
import { isWide, useLayoutWidth } from "../../../lib/useLayout";
import { navigate, useRoute } from "../../../product/state/route";
import { useUi } from "../../../product/state/ui";
import { useVisibleProjects } from "../../../product/state/workspace";
import { Button, IconButton } from "../../../ui/controls";
import { checkConnectionNow, useConnectionKind } from "../../../product/state/connection";
import { ConfirmDialog } from "../../../ui/Dialog";
import { PageBar } from "../../../product/ui/PageBar";
import { ErrorState } from "../../../product/ui/states";
import { BranchNoPull } from "../detail/BranchNoPull";
import { ReviewWorkspace } from "../rail/ReviewWorkspace";
import { RowMergeDialog } from "../detail/MergeDialog";
import { PullsToolbar } from "./PullsToolbar";
import type { ToolbarRepository } from "./toolbarTypes";
import { matchesRail } from "../rail/PullListRail";
import { PullRows, PullsHead, PullsSkeleton } from "./PullRows";
import { DetailsBanner, NoPulls, NoRepoPulls, OfflineBanner, RateLimitBanner, RepoReadFailedBanner, SignedOut, Unreachable } from "./PullStates";
import { useProjectRepoPulls } from "./useProjectRepoPulls";
import { usePullsViewFocus } from "../rail/usePullsViewFocus";
import { useDetailsRetryFocus } from "../rail/useDetailsRetryFocus";
import { usePullDetails } from "../model/usePullDetails";
import { usePullRuns } from "../model/usePullRuns";
import {
  activeChips,
  clearedFilters,
  defaultSort,
  labelsOf,
  detailsKey,
  needsDetails,
  noFilters,
  statesToAsk,
  visiblePulls,
  withoutDetailFilters,
  authorsOf,
  type PullData,
  type PullFilters,
  type PullRowEntry,
  type PullSort,
  emptyColumns,
} from "../model/pullModel";
import { pullsApi } from "../api";
import { joinSentence, loadPulls } from "../rail/loadPulls";

interface PullPlace {
  row: { current: QueueBookmark | null };
  query?: { needle: string; text: string; tokens: string[]; submitted: string; sort: PullSort; filters: PullFilters; repoByProject: Record<string, string | null> };
}

const noRunRows: readonly PullRowEntry[] = [];
const createPullPlace = (): PullPlace => ({ row: { current: null } });

export function PullsPage({ initialView = "reviews" }: { initialView?: "reviews" | "table" }) {
  const place = useQueuePlace(createPullPlace);
  const [text, setText] = useState(place.query?.text ?? "");
  const [tokens, setTokens] = useState<string[]>(place.query?.tokens ?? []);
  const [submitted, setSubmitted] = useState(place.query?.submitted ?? "");
  const [sort, setSort] = useState<PullSort>(place.query?.sort ?? defaultSort);
  const [filters, setFilters] = useState<PullFilters>(place.query?.filters ?? noFilters);
  const route = useRoute();
  const [table, setTable] = useState(initialView === "table");
  const [needle, setNeedle] = useState(place.query?.needle ?? "");
  const addressed = route.name === "pulls" && route.project !== undefined && route.number !== undefined ? { project: route.project, number: route.number, repo: route.repo } : null;
  const openOnRun = route.name === "pulls" && route.run === true;
  const setSelected = (next: { project: string; number: number; run?: boolean; repo?: string } | null) =>
    navigate(next ? { name: "pulls", project: next.project, number: next.number, ...(next.run ? { run: true } : {}), ...(next.repo ? { repo: next.repo } : {}) } : { name: "pulls" });
  const [selection, setPicked] = useState<PullRowEntry[]>([]);
  const [closingPicked, setClosingPicked] = useState(false);
  const [merging, setMerging] = useState<PullRowEntry | null>(null);
  const [closing, setClosing] = useState<PullRowEntry | null>(null);
  const [repoByProject, setRepoByProject] = useState<Record<string, string | null>>(place.query?.repoByProject ?? {});
  const pushToast = useUi((state) => state.pushToast);
  const projects = useVisibleProjects();
  const layoutWidth = useLayoutWidth();
  const phone = layoutWidth === "phone";
  const threeCol = isWide(layoutWidth);
  const connection = useConnectionKind();
  const asked = useMemo(() => statesToAsk(filters.states), [filters.states]);
  const projectReposRead = useAsync(
    filters.project ? `pulls:project-repos:${filters.project}` : "pulls:project-repos:none",
    async (signal) => ({ project: filters.project, repos: filters.project ? await pullsApi.projectRepos(filters.project, signal) : [] }),
    { keep: true },
  );
  const projectRepos = useMemo(
    () => (filters.project && projectReposRead.data?.project === filters.project ? projectReposRead.data.repos : []),
    [filters.project, projectReposRead.data],
  );
  const multiRepo = filters.project !== null && projectRepos.length > 1;
  const selectedRepoId = multiRepo && filters.project ? (repoByProject[filters.project] ?? null) : null;
  const activeRepo = useMemo(
    () => (selectedRepoId ? projectRepos.find((entry) => entry.id === selectedRepoId) ?? null : null),
    [projectRepos, selectedRepoId],
  );
  const effectiveRepoId = activeRepo?.id ?? null;
  const repoPulls = useProjectRepoPulls({
    projectId: filters.project,
    repos: projectRepos,
    states: asked,
    query: submitted,
    selectedRepoId: effectiveRepoId,
  });
  const list = useAsync(`pulls:${[...asked].sort().join("+")}:${submitted}`, (signal, how) => loadPulls(asked, submitted, signal, how), { keep: true, refreshOn: topics("pulls") });
  const forges = useAsync("pulls:forges", (signal) => pullsApi.forges(signal), { refreshOn: topics("forges") });
  const all = useMemo<PullRowEntry[]>(
    () => (repoPulls.active ? repoPulls.pulls : (list.data?.pulls ?? [])),
    [repoPulls.active, repoPulls.pulls, list.data],
  );
  const details = usePullDetails(all);
  // Only the table draws run markers. The split opens a single run link for the selected detail.
  const runs = usePullRuns(table && !addressed ? all : noRunRows);
  const signedIn = (forges.data ?? []).filter((forge) => forge.signed_in);
  const viewers = useMemo(() => (forges.data ?? []).flatMap((forge) => (forge.signed_in && forge.viewer ? [forge.viewer] : [])), [forges.data]);
  const forgeLabel = signedIn[0]?.name ?? (forges.data ?? []).find((forge) => forge.installed)?.name ?? "GitHub";
  const signedOut = forges.status === "ready" && forges.data.some((forge) => forge.installed) && signedIn.length === 0;
  // What the details have brought: each control that needs one appears once it exists.
  const has = useMemo<PullData>(() => {
    const known = [...details.byKey.values()];
    return {
      viewerLogin: viewers.length > 0,
      reviewRequests: viewers.length > 0 && known.some((one) => one.requested_reviewers !== undefined),
      commentCount: known.some((one) => one.comment_count !== undefined),
      createdAt: known.some((one) => one.created_at !== undefined),
    };
  }, [details.byKey, viewers]);
  // A filter never runs on missing data: while details are on their way the unfiltered rows stay,
  // and after a failure they stay with a banner.
  const missing = all.some(({ project_id, repo_id, pull }) => !details.byKey.has(detailsKey(project_id, pull.number, repo_id)));
  // The rate limit pausing reviewers is the same as not having them: the filter cannot apply yet.
  // A check at the reset time keeps the pause on screen until its answer says otherwise.
  const rateLimited = details.paused.includes("requested_reviewers");
  const blocked = needsDetails(filters) && ((missing && details.status !== "ready") || rateLimited);
  const detailsFailed = blocked && details.status === "failed" && !rateLimited;
  const paused = blocked && rateLimited;
  const filterWaiting = blocked && !detailsFailed && !paused;
  const anyRateLimited = details.paused.length > 0;
  // Without a creation time the number orders by date, which only means something inside one repository.
  const oneRepo =
    has.createdAt ||
    (filters.project !== null && (!multiRepo || effectiveRepoId !== null)) ||
    (!repoPulls.active && new Set(all.map((entry) => entry.project_id)).size <= 1);
  const orderBy = oneRepo || sort.by !== "created" ? sort : defaultSort;
  const rows = useMemo(
    () => visiblePulls(all, blocked ? withoutDetailFilters(filters) : filters, tokens, orderBy, viewers, details.byKey),
    [all, blocked, filters, tokens, orderBy, viewers, details.byKey],
  );
  const refresh = () => {
    if (repoPulls.active) repoPulls.reload();
    else void list.reload();
  };
  const currentRefresh = useRef(refresh);
  currentRefresh.current = refresh;
  // Coming back from a pull request, by any way, reads the list again: what it did may have changed a row.
  const wasOpen = useRef(false);
  const open = addressed !== null;
  useEffect(() => {
    if (wasOpen.current && !open) currentRefresh.current();
    wasOpen.current = open;
  }, [open]);
  /** The row may leave the list: focus goes to the row now in its place, or else the heading. */
  const afterRowAction = (entry: PullRowEntry) => {
    const at = rows.findIndex(one => one.project_id === entry.project_id &&
      one.pull.number === entry.pull.number && (one.repo_id ?? null) === (entry.repo_id ?? null));
    const reload = repoPulls.active ? Promise.resolve(repoPulls.reload()) : list.reload();
    void reload.then(() =>
      requestAnimationFrame(() => {
        const buttons = document.querySelectorAll<HTMLElement>(".pull-rows .pull-open");
        (buttons[Math.min(Math.max(at, 0), buttons.length - 1)] ?? document.querySelector<HTMLElement>("[data-page-title]"))?.focus();
      }),
    );
  };
  const refreshByPerson = () => {
    details.markFresh();
    if (repoPulls.active) repoPulls.reloadNow();
    else void list.reloadNow();
  };
  const loading = repoPulls.active ? repoPulls.loading : list.status === "loading";
  const partialLoading = repoPulls.active && repoPulls.anyReady && repoPulls.loadingRepos > 0;
  const refreshing = repoPulls.active ? repoPulls.refreshing : list.status === "ready" && list.refreshing;
  // Until repository discovery settles, the general list can show the same number in a different repository.
  const scopeReady = !filters.project || (projectReposRead.status === "ready" && projectReposRead.data.project === filters.project && !projectReposRead.refreshing);
  const rememberRow = useQueueReturn(table ? ".pull-rows .pull-open" : ".pulls-rail-item", scopeReady && !open && !loading && !refreshing && !filterWaiting && !partialLoading, place.row);
  useEffect(() => {
    place.query = { needle, text, tokens, submitted, sort, filters, repoByProject };
  }, [place, needle, text, tokens, submitted, sort, filters, repoByProject]);
  const openRow = (entry: PullRowEntry, run = false) => {
    rememberRow(detailsKey(entry.project_id, entry.pull.number, entry.repo_id));
    setSelected({ project: entry.project_id, number: entry.pull.number, repo: entry.repo_id, run });
  };
  // A load that finishes inside 400 ms shows nothing under the header. A longer one shows the
  // static skeleton, and the rows then fade in as it leaves.
  const skeletonShown = useWaited(loading) || (filterWaiting && details.waited);
  // A hidden pick must never be closed or become selected again when a delayed row returns.
  const keepPicks = table && !open && !signedOut && (filterWaiting ? !skeletonShown : !loading || repoPulls.refreshing);
  const picked = useMemo(() => {
    if (!selection.length || !keepPicks) return [];
    const visible = new Set(rows.map((row) => detailsKey(row.project_id, row.pull.number, row.repo_id)));
    return selection.filter((row) => visible.has(detailsKey(row.project_id, row.pull.number, row.repo_id)));
  }, [selection, keepPicks, rows]);
  if (picked.length !== selection.length) setPicked(picked);
  const [revealed, setRevealed] = useState(false);
  useEffect(() => {
    if (loading) setRevealed(skeletonShown);
  }, [loading, skeletonShown]);
  const listLoadedAt = useMemo(() => (list.data ? Date.now() : null), [list.data]);
  const loadedAt = repoPulls.active ? repoPulls.loadedAt : listLoadedAt;
  const [now, setNow] = useState(() => Date.now());
  useEffect(() => {
    if (open) return;
    const tick = () => { if (!document.hidden) setNow(Date.now()); };
    const timer = setInterval(tick, 30_000);
    document.addEventListener("visibilitychange", tick);
    return () => { clearInterval(timer); document.removeEventListener("visibilitychange", tick); };
  }, [open]);
  const quick = (work: Promise<unknown>, done: string) => {
    work.then(
      () => {
        pushToast(done);
        refresh();
      },
      (failure: unknown) => pushToast(`Couldn't do that. ${toFailure(failure).message}`),
    );
  };
  const closePicked = async () => {
    if (closingPicked || !picked.length) return;
    setClosingPicked(true);
    const byProject = new Map<string, PullRowEntry[]>();
    const closed = new Set<PullRowEntry>();
    const scoped: PullRowEntry[] = [];
    for (const entry of picked) {
      if (entry.repo_id) scoped.push(entry);
      else byProject.set(entry.project_id, [...(byProject.get(entry.project_id) ?? []), entry]);
    }
    const results = await Promise.allSettled([
      ...[...byProject].map(async ([project, entries]) => {
        const results = await pullsApi.closeMany(project, entries.map(row => row.pull.number));
        const ok = new Set(results.filter(result => result.ok).map(result => result.number));
        for (const row of entries) if (ok.has(row.pull.number)) closed.add(row);
      }),
      ...scoped.map(async entry => {
        await pullsApi.action(entry.project_id, entry.pull.number, "close", entry.repo_id);
        closed.add(entry);
      }),
    ]);
    setClosingPicked(false);
    const failed = picked.filter(row => !closed.has(row));
    const error = results.find(result => result.status === "rejected");
    if (error && !closed.size) pushToast(`Couldn't close those. ${toFailure(error.reason).message}`);
    else pushToast(failed.length ? `Couldn't close ${failed.map(row => `#${row.pull.number}`).join(", ")}` : `Closed ${closed.size}`);
    if (closed.size) {
      setPicked(current => current.filter(row => !closed.has(row)));
      currentRefresh.current();
    }
  };
  const nameOf = useCallback((id: string) => projects?.find((project) => project.id === id)?.name ?? "", [projects]);
  const count = (test: (pull: PullRowEntry["pull"]) => boolean) => all.filter(({ pull }) => test(pull)).length;
  const toolbarRepositories = useMemo<ToolbarRepository[] | undefined>(
    () =>
      !multiRepo
        ? undefined
        : projectRepos.map((repo) => ({
            id: repo.id,
            name: repo.name,
            color: deriveProjectIdentity(repo.name).color,
            count: repoPulls.openCounts[repo.id],
            error: repoPulls.repoErrors[repo.id],
          })),
    [multiRepo, projectRepos, repoPulls.openCounts, repoPulls.repoErrors],
  );
  const repoAllCount = useMemo(
    () =>
      !multiRepo
        ? undefined
        : projectRepos.reduce((sum, repo) => sum + (repoPulls.openCounts[repo.id] ?? 0), 0),
    [multiRepo, projectRepos, repoPulls.openCounts],
  );
  const toolbarProjects = (projects ?? []).map((project) => ({
    id: project.id,
    name: project.name,
    color: project.project_icon && project.project_icon.kind !== "emoji" ? project.project_icon.color : deriveProjectIdentity(project.name).color,
    count:
      repoPulls.active && filters.project === project.id
        ? all.length
        : (list.data?.pulls ?? []).filter((entry) => entry.project_id === project.id).length,
  }));
  const labelCounts = labelsOf(all).map((name) => ({ name, count: count((pull) => pull.labels.includes(name)) }));
  const requesters = useMemo(() => {
    const names = new Map<string, number>();
    for (const one of details.byKey.values()) for (const who of one.requested_reviewers ?? []) if (who.kind === "user") names.set(who.name, (names.get(who.name) ?? 0) + 1);
    return [...names.keys()].filter((name) => !viewers.some((login) => login.toLowerCase() === name.toLowerCase())).sort();
  }, [details.byKey, viewers]);
  const chips = activeChips(filters);
  const criteria = [
    ...(submitted ? [`"${submitted}"`] : []),
    ...tokens.map((token) => `label:${token}`),
    ...chips.map((chip) => chip.label),
    ...(filters.project ? [`Project: ${nameOf(filters.project)}`] : []),
  ];
  const clearAll = () => {
    setFilters(clearedFilters({ ...filters, project: null }));
    setTokens([]);
    setText("");
    setSubmitted("");
  };
  const refreshRef = useRef<HTMLButtonElement>(null);
  const refreshButton = (
    <IconButton ref={refreshRef} label="Refresh" aria-busy={loading || refreshing || undefined} onClick={refreshByPerson}>
      {loading || refreshing ? <i className="pull-spin spin" aria-hidden /> : <RefreshCw size={14} aria-hidden />}
    </IconButton>
  );
  const emptyCols = emptyColumns(rows, details.byKey, viewers);
  const env = { status: details.status, waited: details.waited, paused: details.paused, viewers };
  const failure = !repoPulls.active && list.status === "error" && !list.data;
  const unreachable = repoPulls.active
    ? repoPulls.allFailed
    : Boolean(list.data && all.length === 0 && list.data.failed.length > 0);
  const countsUnavailable = failure || unreachable;
  const partialRepoFailed =
    repoPulls.active && effectiveRepoId === null && repoPulls.failedRepos.length > 0 && !unreachable
      ? repoPulls.failedRepos
      : [];
  const emptyPillWord =
    filters.states.length === 1 && filters.states[0] === "open" && filters.draft === "only"
      ? "draft"
      : filters.states.length === 1
        ? filters.states[0]!
        : "open";

  const matches = needle.trim() ? rows.filter((entry) => matchesRail(entry, needle, nameOf)) : rows;
  const preview = useQueuePreview(matches, (entry) => JSON.stringify([entry.project_id, entry.repo_id, entry.pull.number]));
  const isBranchNoPull = route.name === "pulls" && route.project !== undefined && route.branch !== undefined;
  // A plain Reviews address previews the first match without adding a history entry; direct links keep their repo.
  const split = threeCol && (!table || open);
  const first = split && scopeReady && !signedOut ? preview : undefined;
  const selected = addressed ?? (first ? { project: first.project_id, number: first.pull.number, repo: first.repo_id } : null);
  const showingTable = !isBranchNoPull && !selected && table;
  const { backToReviewsRef, moreOptionsRef, reviewsRootRef, tableRootRef, schedule } = usePullsViewFocus(showingTable, isBranchNoPull);
  const retryDetailsProps = useDetailsRetryFocus({ active: showingTable && !(phone && signedOut), status: details.status, phone, targetRef: refreshRef, fallbackTargetRef: backToReviewsRef, onRetry: details.retry });
  const switchToTable = () => { place.row.current = null; schedule("table"); setTable(true); if (open) setSelected(null); };
  const switchToReviews = () => { schedule("reviews"); setTable(false); };
  if (isBranchNoPull) return <div className="pulls-page"><BranchNoPull key={`${route.project}:${route.branch}`} projectId={route.project!} branch={route.branch!} /></div>;
  const offlineAgo = connection === "offline" && (repoPulls.active ? repoPulls.anyReady : Boolean(list.data)) && loadedAt ? agoWords(loadedAt, now) : null;
  const retryOffline = () => { checkConnectionNow(); refreshByPerson(); };
  if (selected || !table) return (
    <ReviewWorkspace
        wide={threeCol} selected={selected} run={openOnRun} rootRef={reviewsRootRef} moreOptionsRef={moreOptionsRef}
        onBack={addressed !== null || !threeCol ? () => setSelected(null) : undefined}
        onOpen={(number) => { if (selected) setSelected({ ...selected, number }); }}
        signedOut={signedOut} forge={forgeLabel} checking={forges.status === "loading"}
        unfiltered={!needle.trim() && !criteria.length && filters.states.includes("open")}
        offlineAgo={offlineAgo} onOfflineRetry={retryOffline}
        rows={scopeReady && !signedOut ? rows : []} needle={needle} onNeedle={setNeedle} onTable={switchToTable}
        onRefresh={refreshByPerson} refreshing={refreshing} filters={filters}
        onFilters={(next) => { setFilters(next); setTable(false); if (open) setSelected(null); }}
        openCount={signedOut || countsUnavailable ? null : count((pull) => pull.state === "open")}
        draftCount={signedOut || countsUnavailable ? null : count((pull) => pull.state === "open" && pull.draft)}
        countsUnavailable={!signedOut && countsUnavailable} loading={loading || !scopeReady} onRetry={countsUnavailable ? refreshByPerson : undefined}
        paused={details.paused} resumeAt={details.resumeAt} stillLimited={details.stillLimited} nextCheckAt={details.nextCheckAt}
        projectName={nameOf} onSelect={(entry) => openRow(entry)}
    />
  );

  return (
    <div ref={tableRootRef} className="pulls-page">
      <PageBar
        actions={
          phone ? <><button ref={backToReviewsRef} type="button" className="btn btn-small" onClick={switchToReviews}>Reviews</button><button type="button" className="btn btn-quiet btn-small" onClick={() => navigate({ name: "pulls", tab: "gate" })}>Review gate</button></> : (
            <>
              <button ref={backToReviewsRef} type="button" className="btn btn-small" onClick={switchToReviews}>Back to Reviews</button><button type="button" className="btn btn-quiet btn-small" onClick={() => navigate({ name: "pulls", tab: "gate" })}>Review gate</button>
              {details.status === "failed" ? (
                <span className="pulls-upd pulls-upd-details">
                  Details unavailable {"\u00b7"}{" "}
                  <button type="button" className="pulls-retry" aria-label="Retry loading details" {...retryDetailsProps}>
                    Retry
                  </button>
                </span>
              ) : null}
              <span className="pulls-upd" role="status">
                {loading ? "Loading" : refreshing ? "Refreshing" : loadedAt ? `Updated ${relativeTime(new Date(loadedAt).toISOString(), now).toLowerCase()}` : ""}
              </span>
              {refreshButton}
            </>
          )
        }
      >
        <h1 tabIndex={-1} data-page-title>
          Pull requests
        </h1>
      </PageBar>
      {signedOut ? (
        <SignedOut
          forge={forgeLabel}
          onSignIn={() => navigate({ name: "settings", section: "source-control", tab: "forges" })}
          onLater={() => (window.history.length > 1 ? window.history.back() : navigate({ name: "home" }))}
        />
      ) : (
        <>
          {offlineAgo ? <OfflineBanner ago={offlineAgo} onRetry={retryOffline} /> : null}
          <PullsToolbar
            openCount={count((pull) => pull.state === "open")}
            draftCount={count((pull) => pull.state === "open" && pull.draft)}
            loading={loading}
            unavailable={countsUnavailable}
            filters={filters}
            onFilters={setFilters}
            sort={orderBy}
            oneRepo={oneRepo}
            has={has}
            onSort={setSort}
            text={text}
            onText={setText}
            tokens={tokens}
            onTokens={setTokens}
            onSubmit={setSubmitted}
            projects={toolbarProjects}
            allCount={repoPulls.active ? (repoAllCount ?? all.length) : all.length}
            repositories={toolbarRepositories}
            selectedRepo={effectiveRepoId}
            repoAllCount={repoAllCount}
            onSelectRepo={(repoId) => {
              if (!filters.project) return;
              setPicked([]);
              setRepoByProject((prev) => ({ ...prev, [filters.project!]: repoId }));
            }}
            authors={authorsOf(all)}
            labels={labelCounts}
            requesters={requesters}
            viewer={viewers[0] ?? null}
            shown={rows.length}
            phone={phone}
            phoneRefresh={phone ? refreshButton : undefined}
            detailsWait={filterWaiting ? "waiting" : detailsFailed ? "failed" : paused ? "paused" : undefined}
          />
          {phone && details.status === "failed" ? (
            <p className="pulls-upd pulls-upd-details pulls-upd-phone">
              Details unavailable {"\u00b7"}{" "}
              <button type="button" className="pulls-retry" aria-label="Retry loading details" {...retryDetailsProps}>
                Retry
              </button>
            </p>
          ) : null}
          {anyRateLimited ? <RateLimitBanner forge={forgeLabel} paused={details.paused} resumeAt={details.resumeAt} still={details.stillLimited} nextCheckAt={details.nextCheckAt} /> : null}
          {partialRepoFailed.map((repo) => (
            <RepoReadFailedBanner
              key={repo.id}
              repoName={repo.name}
              onRetry={() => repoPulls.retryRepo(repo.id)}
            />
          ))}
          {detailsFailed ? (
            <DetailsBanner
              onRetry={details.retry}
              onRemove={() => setFilters(withoutDetailFilters(filters))}
            />
          ) : null}
          <div
            data-queue className="pulls-table"
            aria-busy={filterWaiting || undefined}
            data-no-reviewers={emptyCols.reviewers || undefined}
            data-no-review={emptyCols.review || undefined}
          >
            <span className="sr-only" aria-live="polite">
              {filterWaiting ? "Loading details" : ""}
            </span>
            {!loading && picked.length > 0 ? (
              <div className="pulls-bulk" role="status">
                <b>{picked.length} selected</b>
                <Button small aria-label="Close selected" busy={closingPicked} onClick={() => void closePicked()}>
                  Close
                </Button>
                <Button small onClick={() => setPicked([])}>
                  Clear
                </Button>
              </div>
            ) : null}
            {loading || filterWaiting ? (
              <>
                <PullsHead />
                {skeletonShown ? <PullsSkeleton /> : filterWaiting ? <PullRows {...rowProps()} /> : null}
              </>
            ) : failure ? (
              <ErrorState title="Couldn't load pull requests" failure={list.error ?? new ApiFailure("unexpected", "Something went wrong.", 0)} onRetry={list.reload} />
            ) : unreachable ? (
              <Unreachable
                forge={forgeLabel}
                onRetry={refresh}
                onCopy={() => {
                  const lines = repoPulls.active
                    ? repoPulls.failedRepos.map((one) => `${one.name}: ${one.message}`).join("\n")
                    : (list.data?.failed ?? []).map((one) => `${nameOf(one.project_id)}: ${one.message}`).join("\n");
                  void navigator.clipboard?.writeText(lines).then(
                    () => pushToast("Copied"),
                    () => pushToast("Couldn't copy"),
                  );
                }}
              />
            ) : multiRepo &&
              activeRepo !== null &&
              rows.length === 0 &&
              !partialLoading &&
              submitted === "" &&
              tokens.length === 0 &&
              chips.length === 0 ? (
              <NoRepoPulls
                repoName={activeRepo.name}
                pill={emptyPillWord}
                showGitHint={filters.states.includes("open")}
              />
            ) : rows.length === 0 && criteria.length > 0 ? (
              <div className="pulls-nomatch">
                <Search size={20} aria-hidden />
                <b>{filters.project ? "No pull requests" : "No pull requests match"}</b>
                <p>
                  {filters.project
                    ? `No pull requests in ${activeRepo ? activeRepo.name : nameOf(filters.project)} match these filters.`
                    : `Nothing in ${joinSentence(filters.states.map((state) => state[0]!.toUpperCase() + state.slice(1)))} matches ${joinSentence(criteria)}.`}
                </p>
                <Button icon={<X size={14} aria-hidden />} tone="primary" onClick={clearAll}>
                  Clear filters
                </Button>
              </div>
            ) : rows.length === 0 ? (
              <NoPulls />
            ) : (
              <>
                <PullsHead />
                <PullRows {...rowProps()} />
                {partialLoading ? <PullsSkeleton /> : null}
              </>
            )}
          </div>
        </>
      )}
      {merging ? <RowMergeDialog
          projectId={merging.project_id}
          repoId={merging.repo_id}
          number={merging.pull.number}
          onClose={() => setMerging(null)}
          onStale={refresh}
          onMerged={() => {
            pushToast("Merged");
            afterRowAction(merging);
          }}
        /> : null}
      {closing ? (
        <ConfirmDialog
          title={`Close #${closing.pull.number} without merging?`}
          confirmLabel="Close pull request"
          tone="danger"
          cancelFocus
          onClose={() => setClosing(null)}
          onConfirm={() => pullsApi.action(closing.project_id, closing.pull.number, "close", ...(closing.repo_id ? [closing.repo_id] : [])).then(() => (pushToast("Closed"), afterRowAction(closing)))}
        >
          <p>“{closing.pull.title}” can be reopened later.</p>
        </ConfirmDialog>
      ) : null}
    </div>
  );

  function rowProps() {
    return {
      rows,
      details: details.byKey,
      runs,
      env,
      picked,
      revealed,
      online: connection !== "offline",
      projectName: nameOf,
      rowLabel: (entry: PullRowEntry) => {
        if (!repoPulls.active) return nameOf(entry.project_id);
        return effectiveRepoId !== null ? null : (entry.repo_name ?? nameOf(entry.project_id));
      },
      onPick: (entry: PullRowEntry) => {
        const same = (one: PullRowEntry) => one.project_id === entry.project_id && one.pull.number === entry.pull.number && (one.repo_id ?? null) === (entry.repo_id ?? null);
        // A reselected row is a new pick even if the list still uses the same object.
        setPicked(picked.some(same) ? picked.filter((one) => !same(one)) : [...picked, { ...entry }]);
      },
      onOpen: (entry: PullRowEntry) => openRow(entry),
      onOpenRun: (entry: PullRowEntry) => openRow(entry, true),
      onReopen: (entry: PullRowEntry) =>
        quick(pullsApi.action(entry.project_id, entry.pull.number, "reopen", ...(entry.repo_id ? [entry.repo_id] : [])), "Reopened"),
      onReady: (entry: PullRowEntry) =>
        quick(pullsApi.update(entry.project_id, entry.pull.number, { draft: false }, ...(entry.repo_id ? [entry.repo_id] : [])), "Ready for review"),
      onMerge: (entry: PullRowEntry) => setMerging(entry),
      onClose: (entry: PullRowEntry) => setClosing(entry),
    };
  }
}
