import { usePullChecks, withCurrentChecks } from "./usePullChecks";
import { allows, hostLink, hostName, openHostLabel, PullHost, reviewHead, scopedHost } from "./pullHost";
import { Ellipsis, EllipsisVertical, ExternalLink, X } from "lucide-react";
import "../../../styles/thread-ask.css";
import "../../../styles/thread-panels.css";
import "../../../styles/panels/panel-surface.css";
import "../../../styles/toolcalls.css";
import "../../../styles/detailsCard.css";
import "../../../styles/panelStrip.css";
import "../../../styles/pages.css";
import "../pulls.css";
import "../pullsWorkspace.css";
import { useEffect, useId, useMemo, useRef, useState, type ReactNode } from "react";
import { usePageLabel } from "./pageLabel";
import type { PullRequestDetail } from "../../../api/types";
import { agoWords } from "../../../lib/format";
import { topics } from "../../../lib/dataRefresh";
import { pullChanged } from "../model/pullTopics";
import { useAsync } from "../../../lib/useAsync";
import { readKept, writeKept } from "../../../lib/keptData";
import { useUi } from "../../../product/state/ui";
import { useVisibleProjects, useWorkspace } from "../../../product/state/workspace";
import { IconButton } from "../../../ui/controls";
import { StatusPill, type StatusPillTone } from "../../../ui/native";
import { usePullReview } from "./usePullReview";
import { PullCode } from "./PullCode";
import { PullGuide } from "./PullGuide";
import { repoPart, useFileList, useFileReader, usePullRepo, usePullRepoName } from "./pullRepo";
import { pullsApi, pullsIn } from "../api";
import { checkConnectionNow, useConnectionKind } from "../../../product/state/connection";
import { numberLabel } from "../../../product/pulls/labels";
import { PullsBanner } from "../list/PullStates";
import { useRunTab } from "./useRunTab";
import { useMergeOptions } from "../model/mergeOptions";
import { startMergeMethod, useMergeMethodSetting } from "../model/mergeMethod";
import { fixCheckInThread } from "./fixCheckThread";
import { OfflineLine, PullStateBanner } from "./PullDetailBlocks";
import { approvalWords, baseChangeAllowed, bodyOpensWith, mergeGate, ownPull, pageState, requestedByMeHint, reviewAskedOf } from "../model/pullModel";
import { Description, PullPeople } from "./PullSummaryCards";
import { usePullConversation } from "./PullConversation";
import { Timeline, type TimelineRead, useTimelineEvents } from "./PullTimeline";
import { Stack } from "./PullStack";
import { BaseBranch, pullDetailError, pullDetailLoading, PullPageHead, TAB_LABELS, TitleForm, pullMenuItems, type Tab } from "./PullDetailParts";
import { createPullActions } from "./sections/usePullActions";
import { PullDialogs } from "./sections/PullDialogs";
import { PullPanelLayout } from "./sections/PullPanelLayout";
import { MarkdownPreview } from "../../content";
import { PullPageBody, PullPageTabs } from "./sections/PullPageBody";
import { PullSideColumn } from "./sections/PullSideColumn";

/** One pull request: Summary, Guide, Timeline and Code, with merge and review. */
export function PullDetail(props: PullDetailProps) {
  const repoId = usePullRepo();
  // A reused side panel must never carry drafts, approvals or pending reads to a different pull.
  return <PullDetailView key={JSON.stringify([props.projectId, repoId, props.number])} {...props} />;
}

interface PullDetailProps {
  projectId: string;
  number: number;
  /** A page of its own, or the compact view inside a thread's side panel. */
  layout?: "page" | "panel";
  /** The tab to open on, when the way in named one: the list's Crew run marker asks for the Run page. */
  initialTab?: Tab;
  /** Optional workspace notice rendered right below the page header. */
  topNotice?: ReactNode;
  /** In the panel: back to the thread's linked pull requests. */
  onClose?(): void;
  /** On a standalone/addressed page: returns to the pull requests list. */
  onBack?(): void;
  /** Moves to another pull request in the same stack. */
  onOpen?(number: number): void;
}

function PullDetailView({ projectId, number, layout = "panel", initialTab, topNotice, onClose, onBack, onOpen }: PullDetailProps) {
  const changed = pullChanged(projectId, number);
  const repoId = usePullRepo(), api = pullsIn(repoId);
  // Quiet refreshes normally preserve the previous result, even on error. Keep the page
  // visible, but never use that result as proof that Forgejo dependencies are clear.
  const [validated, setValidated] = useState(false);
  const [quietRead, setQuietRead] = useState<"checking" | "unknown" | null>(null);
  const detail = useAsync(`pull:${projectId}${repoPart(repoId)}:${number}`, async (signal, how) => {
    if (how.background) setQuietRead("checking");
    try {
      const next = await api.detail(projectId, number, signal, how.background ? undefined : { priority: "foreground" }, how.force);
      if (!signal.aborted) { setValidated(true); setQuietRead(null); }
      return next;
    } catch (error) {
      if (!signal.aborted) setQuietRead("unknown");
      throw error;
    }
  }, { keep: true, refreshOn: changed });
  const page = layout === "page";
  const head = detail.data?.head_sha ?? detail.data?.pull.updated_at ?? "";
  const fileList = useFileList(`pull-files:${projectId}${repoPart(repoId)}:${number}:${page}:${head}`, useFileReader(projectId, number, head, reviewHead(detail.data)), { enabled: page && !!detail.data, fresh: true, refreshOn: changed });
  const scoped = scopedHost(detail.data);
  const checkList = usePullChecks(projectId, number, !!detail.data && (page || scoped), detail.reloadNow, scoped ? detail.data?.head_sha ?? "" : undefined);
  const revision = detail.data?.pull.updated_at ?? null;
  const layoutKey = JSON.stringify(["pull-layout", projectId, repoId, number, head, revision]);
  const lastExtras = useRef<{ head: string; revision: string | null; ambiguous: boolean } | null>(null);
  const extras = useAsync(`pull-extras:${page}:${layoutKey}`, async (signal, how) => {
    if (!page || !detail.data) return null;
    // The service cache keys on updated_at alone. Two heads can share that timestamp.
    // Remember the request before awaiting it. Even a cancelled read can populate the host cache.
    const previous = lastExtras.current;
    const ambiguous = previous?.revision === revision && (previous.ambiguous || previous.head !== head);
    lastExtras.current = { head, revision, ambiguous };
    const fresh = how.force || ambiguous;
    const { details } = await api.details({ pulls: [{ project_id: projectId, number, updated_at: revision }], fresh }, signal);
    const row = details.find((one) => one.project_id === projectId && one.number === number && (one.repo_id ?? undefined) === (repoId && repoId !== projectId ? repoId : undefined));
    return { layoutKey, row };
  }, { enabled: page && !!detail.data, refreshOn: changed });
  const forges = useAsync("pulls:forges", (signal) => pullsApi.forges(signal), { refreshOn: topics("forges") });
  const viewers = (forges.data ?? []).flatMap((one) => (one.signed_in && one.viewer ? [one.viewer] : []));
  const mine = extras.data?.layoutKey === layoutKey ? extras.data.row : undefined;
  // Keep only layout hints for the same revision. Never feed them into review or merge decisions.
  const hint = readKept<{ reviewer?: string; comments?: number }>(layoutKey);
  // A previous visit may have ended before both reads settled. A known login
  // from this repository can size a neutral placeholder, never an action.
  const isGitHub = detail.data?.forge == null ? hostName(detail.data) === "GitHub" : detail.data.forge === "github";
  const viewerKey = JSON.stringify(["pull-layout-github-viewer", projectId, repoId]);
  const github = forges.data?.find((one) => one.id === "github" && one.signed_in)?.viewer;
  useEffect(() => {
    if (page && validated && isGitHub && forges.status === "ready") {
      writeKept(viewerKey, github ?? null);
    }
  }, [page, validated, isGitHub, forges.status, viewerKey, github]);
  const reviewer = viewers.find((login) => reviewAskedOf(mine, [login]));
  useEffect(() => {
    if (page && validated && extras.data?.layoutKey === layoutKey && extras.status === "ready" && forges.status === "ready") {
      writeKept(layoutKey, { reviewer, comments: mine?.comment_count });
    }
  }, [page, validated, extras.data, extras.status, forges.status, layoutKey, reviewer, mine?.comment_count]);
  const repoName = usePullRepoName(projectId, repoId, page);
  const connection = useConnectionKind();
  const projects = useVisibleProjects();
  const [confirm, setConfirm] = useState<"close" | "delete_branch" | null>(null);
  // The merge menu and the merge dialog offer the same two options: one state, for this pull request.
  const { auto: savedAuto, setAuto, deleteBranch: deleteAfter, setDeleteBranch: setDeleteAfter } = useMergeOptions(projectId, number, repoId);
  const [mergeMenu, setMergeMenu] = useState<{ x: number; y: number } | null>(null);
  const loadedAt = useMemo(() => (detail.data ? Date.now() : null), [detail.data]);
  // The pull request's Crew run: the Run tab and the header's marker are the run link read's one answer.
  const { tab, setTab, runTask, mark: runMark, runPending, runResolved } = useRunTab({ projectId, number, page, initialTab });
  const [merging, setMerging] = useState(false);
  // The project's merge method is the default; a choice in the merge menu wins for this visit.
  const mergeSetting = useMergeMethodSetting(projectId);
  const [mergeMethod, setMergeMethod] = useState<string | null>(null);
  const method = mergeMethod ?? startMergeMethod(mergeSetting.data);
  // Opens on a fresh read of the detail and of the project's method while nobody chose one: the page hides its method select.
  const openMerge = async () => {
    if (mergeMethod === null) await mergeSetting.reload();
    if (detail.refreshing) await detail.reload();
    setMerging(true);
  };
  const [editing, setEditing] = useState<string | null>(null);
  const titleHeading = useRef<HTMLHeadingElement>(null);
  const editTitleBtn = useRef<HTMLButtonElement>(null);
  const wasEditingTitle = useRef(false);
  useEffect(() => {
    if (editing !== null) { wasEditingTitle.current = true; }
    else if (wasEditingTitle.current) {
      wasEditingTitle.current = false;
      if (!document.activeElement || document.activeElement === document.body) (page ? titleHeading.current : editTitleBtn.current)?.focus();
    }
  }, [editing, page]);
  const [changingBase, setChangingBase] = useState(false);
  const [menu, setMenu] = useState<{ x: number; y: number } | null>(null);
  const [reviewPending, setReviewPendingState] = useState(false);
  const reviewPendingRef = useRef(false);
  const setReviewPending = (next: boolean) => {
    reviewPendingRef.current = next;
    setReviewPendingState(next);
  };
  const pushToast = useUi((state) => state.pushToast);
  const refreshAll = useWorkspace((state) => state.refreshAll);
  const engines = useWorkspace((state) => state.engines.data);
  const tabsId = useId();
  // Once the Conversation tab has been opened the activity stays loaded, so its count does not fall back.
  const [activityWanted, setActivityWanted] = useState(false);
  useEffect(() => {
    if (tab === "timeline") setActivityWanted(true);
  }, [tab]);
  const activity = useTimelineEvents(projectId, number, activityWanted);
  const conversation = usePullConversation(projectId, number, page && activityWanted, reviewHead(detail.data));
  const { review, reviewNotice, reviewing, setReviewing, requested, card } = usePullReview(
    detail.data, detail.reloadNow, page ? [checkList.reloadNow, fileList.reloadNow] : [],
    () => { void detail.reload(); void extras.reloadNow(); },
    () => {
      if (activityWanted) {
        void activity.reloadNow();
        if (page) void conversation.reloadNow();
      } else {
        setActivityWanted(true);
      }
    },
    JSON.stringify([projectId, repoId, number]),
  );
  const setPageLabel = usePageLabel((state) => state.set);
  const shownTitle = detail.status === "ready" ? detail.data.pull.title : null;
  useEffect(() => {
    if (layout !== "page" || shownTitle === null) return;
    setPageLabel(shownTitle);
    return () => setPageLabel(null);
  }, [layout, shownTitle, setPageLabel]);

  const forge = hostName(detail.data);
  const projectName = projects?.find((project) => project.id === projectId)?.name ?? "";
  const subTitle = repoName ?? projectName;
  const signedOut = forges.status === "ready" && forges.data.some((one) => one.installed) && !forges.data.some((one) => one.signed_in);
  const forgeLabel = forge === "The host" ? (forges.data?.find((one) => one.signed_in || one.installed)?.name ?? "GitHub") : forge;
  const loadingMeta = [`#${number}`, subTitle.trim()].filter(Boolean).join(" \u00b7 ");
  const pageHead = (title: ReactNode, pill?: ReactNode) => (
    <PullPageHead
      title={title}
      mark={validated ? runMark : null}
      sub={
        <>
          <span className="pull-sub-meta" title={loadingMeta}>{loadingMeta}</span>
          {pill}
        </>
      }
    />
  );
  if (detail.status === "loading") return pullDetailLoading({ page, number, pageHead, topNotice });
  if (detail.status === "error" && !detail.data) return pullDetailError({ page, number, pageHead, topNotice, signedOut, forgeLabel, failure: detail.error, onBack, onRetry: () => {
    void detail.reloadNow();
    void extras.reloadNow();
  } });
  const loaded = detail.data as PullRequestDetail;
  // A cached approval must not enable either Merge surface during a fresh dependency check.
  const pending = detail.refreshing ? "checking" : detail.status === "error" ? "unknown" : quietRead;
  const current = loaded.forge === "forgejo" && pending ? { ...loaded, mergeable: pending } : loaded;
  const { mergeable, additions, deletions, changed_files: files } = current;
  const pull = scoped ? withCurrentChecks(current.pull, checkList.data) : current.pull;
  const reviewAsked = reviewAskedOf(mine, viewers);
  const own = ownPull(pull, viewers);
  const state = pageState(pull, mergeable, reviewAsked);
  const pageOrder = (runTask === null && !runPending ? ["summary", "guide", "timeline", "code", "checks"] : ["summary", "guide", "timeline", "code", "checks", "run"]) as readonly Tab[];
  const fallbackTimelineCount = extras.status === "loading" ? hint?.comments : mine?.comment_count;
  const timelineCount = (() => {
    if (!activityWanted || (!activity.data && !conversation.data)) return fallbackTimelineCount;
    const timelineLoading = activity.status === "loading" || (activity.status === "ready" && activity.data === null);
    const conversationLoading = page && conversation.status === "loading";
    // Hold the prior count while either parallel read is still in flight so the badge never dips prematurely.
    if ((timelineLoading || conversationLoading) && fallbackTimelineCount !== undefined) return fallbackTimelineCount;
    const events = activity.data ?? [];
    if (page && conversation.status === "error" && events.length === 0 && fallbackTimelineCount !== undefined) return fallbackTimelineCount;
    const eventIds = new Set(events.map((event) => event.id).filter(Boolean));
    const hasEventId = (id: string) =>
      Boolean(id) && (eventIds.has(id) || (id.startsWith("review:") && eventIds.has(id.slice("review:".length))));
    const extraComments = (conversation.data?.comments ?? []).filter((comment) => !hasEventId(comment.id)).length;
    const threadComments = (conversation.data?.threads ?? []).reduce(
      (sum, thread) =>
        sum + (thread.comments.length === 0 ? 1 : thread.comments.filter((comment) => !hasEventId(comment.id)).length),
      0,
    );
    return events.length + extraComments + threadComments;
  })();
  const counts: Partial<Record<Tab, number | null | undefined>> = {
    // What the tab lists: timeline events, issue comments and review threads alike. Until loaded, comment_count.
    timeline: timelineCount,
    code: files === null ? undefined : Number(files),
    checks: scoped ? checkList.data?.length : pull.checks?.total,
  };
  const summaryHeading = bodyOpensWith(current.body, "Summary") ? null : <b>Summary</b>;
  const known = forges.status === "loading" ? readKept<string | null>(viewerKey) : github;
  const matchesDetail = isGitHub && known && loaded.reviewers.some((name) => name.toLowerCase() === known.toLowerCase());
  const candidate = hint?.reviewer ?? (matchesDetail ? known : undefined);
  const ownBannerState = ["open", "running", "review", "approved"].includes(state);
  const checkingOwn = ownBannerState && !own && allows(current, "review")
    && isGitHub && Boolean(known) && forges.status === "loading" && ownPull(pull, known ? [known] : []);
  const checkingReviewers = state === "open" && !own && allows(current, "review") && candidate
    && (extras.status === "loading" || forges.status === "loading")
    && (extras.status === "loading" || (extras.status === "ready" && reviewAskedOf(mine, [candidate])))
    && (forges.status === "loading" || (forges.status === "ready" && viewers.includes(candidate)));
  const checkingBanner = checkingOwn || checkingReviewers;
  const actionSpace = <span aria-hidden style={{ height: "var(--button-h-sm)" }} />;
  const checking = <span role="status">Checking for updates…</span>;
  if (page && !validated) {
    // Match the summary's reading column without activating cached content or decisions.
    const failed = !detail.refreshing && (detail.status === "error" || quietRead === "unknown");
    const notice = failed ? (
      <span role="alert">Couldn’t refresh this review. <button className="btn btn-small" type="button" onClick={() => void detail.reloadNow()}>Retry</button></span>
    ) : checking;
    const ownBanner = own && allows(current, "review") && ownBannerState;
    const banner = ownBanner || checkingBanner || (state !== "open" && state !== "running");
    const actionHeight = ownBanner || checkingBanner || state === "closed" || state === "failed"
      || (state === "review" && allows(current, "review")) || (state === "draft" && allows(current, "draft"))
      || (state === "merged" && allows(current, "delete_branch"));
    return (
      <article className="pull-page" aria-label={pull.title}>
        {pageHead(<h1 tabIndex={-1} data-page-title>{pull.title}</h1>)}
        {topNotice}
        {banner && <PullsBanner icon={null} actions={actionHeight && actionSpace}>{notice}</PullsBanner>}
        <PullPageTabs tab="summary" tabsId={tabsId} pageOrder={pageOrder} counts={counts} additions={additions} deletions={deletions} />
        <div className="pull-page-body" data-tab="summary" role="tabpanel" id={`${tabsId}-panel`} aria-labelledby={`${tabsId}-summary`}>
          <div className="pull-cols">
            <div className="pull-main">
              <div className="pull-card pull-summary">
                <div className="pull-summary-header" style={{ minHeight: "var(--hit)" }}>
                  {summaryHeading}
                  {!banner && notice}
                </div>
                {loaded.body ? <MarkdownPreview text={loaded.body} /> : <p className="muted">No description provided.</p>}
              </div>
            </div>
          </div>
        </div>
      </article>
    );
  }
  const link = hostLink(current);
  const auto = allows(current, "auto_merge") && savedAuto;
  const canMerge = allows(current, "merge");
  const waitingForChecks = scoped && checkList.status !== "ready";
  const failedCheck = checkList.data?.find((check) => check.state === "fail" && check.blocking !== false);
  const offline = connection === "offline";
  const gate = pending && loaded.forge !== "forgejo" ? { enabled: false, hint: pending === "checking" ? "Checking for updates…" : "Refresh this review before merging." }
    : waitingForChecks ? { enabled: false, hint: checkList.error ? "Check the pull request before merging." : "Loading checks…" }
    : mergeGate(pull, mergeable, { offline, auto, forge: forgeLabel });
  const open = pull.state === "open";
  const { run, update, act, work, checkout } = createPullActions({
    projectId, number, api, page, engines, pushToast, refreshAll,
    reloadDetail: detail.reload, reloadExtras: extras.reloadNow, reloadChecks: checkList.reload,
  });
  const items = pullMenuItems({ page, pull, current, open, forge, connection, setEditing, setConfirm, setChangingBase, work, update, act, checkout });

  const titleForm = <TitleForm editing={editing} setEditing={setEditing} update={update} />;
  // Plain text, as the frames draw it (pull-detail, pr-detail-cards). The field appears only after Change base branch,
  // which is offered only when the service says the base can be changed; it reports no such permission yet.
  const baseBranch = (
    <BaseBranch
      editing={changingBase && open && baseChangeAllowed(current)}
      base={pull.base}
      onCancel={() => setChangingBase(false)}
      onSave={(base) => void update({ base }, "Base branch changed")}
    />
  );
  const moreActions = (
    <IconButton
      label="More actions"
      onClick={(event) => {
        const rect = event.currentTarget.getBoundingClientRect();
        setMenu({ x: rect.left, y: rect.bottom + 4 });
      }}
    >
      {page ? <Ellipsis size={14} aria-hidden /> : <EllipsisVertical size={14} aria-hidden />}
    </IconButton>
  );
  const order = ["summary", "guide", "timeline", "code"] as const;
  const tabs = order.map((entry) => (
    <button
      key={entry}
      type="button"
      role="tab"
      id={`${tabsId}-${entry}`}
      aria-controls={`${tabsId}-panel`}
      aria-checked={page ? undefined : tab === entry}
      aria-selected={tab === entry}
      tabIndex={tab === entry ? 0 : -1}
      onClick={() => setTab(entry)}
    >
      {TAB_LABELS[entry]}
    </button>
  ));
  const people = <PullPeople projectId={projectId} current={current} reload={detail.reload} />;
  const description = (
    <Description
      detail={current}
      projectId={projectId}
      heading={page ? summaryHeading : undefined}
      onSave={(body) => update({ body }, "Description saved")}
    />
  );
  const other =
    tab === "guide" ? (
      <PullGuide projectId={projectId} number={number} headSha={current.head_sha} />
    ) : tab === "timeline" ? (
      <Timeline projectId={projectId} number={number} />
    ) : (
      <PullCode review={review} projectId={projectId} number={number} headBranch={pull.head} head={head} expected={files} onReviewed={detail.reload} onStale={detail.reloadNow} />
    );
  const dialogs = (
    <PullDialogs
      projectId={projectId} number={number} page={page} pull={pull} current={current}
      confirm={confirm} setConfirm={setConfirm} merging={merging} setMerging={setMerging}
      method={method} menu={menu} setMenu={setMenu} items={items}
      onConfirmAction={(action) => run(api.action(projectId, number, action), action === "close" ? "Closed" : "Branch deleted")}
      onStale={() => {
        void detail.reload();
        void extras.reloadNow();
        void checkList.reload();
        void fileList.reload();
      }}
      onMerged={() => {
        pushToast("Merged");
        void detail.reload();
        if (page) {
          void extras.reloadNow();
          void checkList.reload();
        }
      }}
    />
  );

  if (!page) {
    return (
      <PullPanelLayout
        projectId={projectId} number={number} current={current} pull={pull} open={open}
        canMerge={canMerge} scoped={scoped} mergeable={mergeable} gate={gate}
        additions={additions} deletions={deletions} files={files} link={link}
        editing={editing} setEditing={setEditing} titleForm={titleForm} editTitleRef={editTitleBtn} baseBranch={baseBranch}
        moreActions={moreActions} reviewNotice={reviewNotice} onOpen={onOpen} onClose={onClose}
        tabsId={tabsId} tab={tab} setTab={setTab} order={order} tabs={tabs}
        description={description} people={people} checkList={checkList} review={review}
        other={other} work={work} setConfirm={setConfirm} openMerge={openMerge} act={act} dialogs={dialogs}
      />
    );
  }

  // A known zero cannot sit beside an approved state, so it reads as unknown.
  const approvals = mine?.approval_count ? mine.approval_count : undefined;
  const mergeHint = state === "approved" && approvals !== undefined && gate.hint === "No conflicts"
    ? `${approvalWords(approvals)} · No conflicts`
    : gate.hint;
  // The person's own latest review asked for changes, now or in this session.
  const mineAsked = requested !== null || mine?.viewer_review_state === "changes_requested";
  const askedHint = requestedByMeHint(gate.hint, mineAsked) ?? mergeHint;
  const submitReview = () => {
    if (reviewPendingRef.current || !review.head || !allows(current, "review")) return;
    setReviewPending(true);
    void run(api.review(projectId, number, "approve", "", [], undefined, review.head), "Approved", review.reject)
      .finally(() => setReviewPending(false));
  };
  const forgeAction = openHostLabel(forge);
  const forgeLink = link && (
    <a className="btn btn-secondary btn-small pull-forge" aria-label={forgeAction} title={forgeAction} href={link} target="_blank" rel="noreferrer" aria-disabled={offline || undefined} tabIndex={offline ? -1 : undefined} onClick={(event) => offline && event.preventDefault()}>
      <ExternalLink size={15} aria-hidden /><span>{forgeAction}</span>
    </a>
  );
  const statusTone: StatusPillTone = open && !pull.draft ? "working" : pull.state === "merged" ? "done" : "idle";
  const statusWord = open && pull.draft ? "Draft" : pull.state[0]!.toUpperCase() + pull.state.slice(1);
  const failing = pull.checks?.failing ?? 0;
  const side = (
    <PullSideColumn
      projectId={projectId} number={number} current={current} pull={pull} repoName={repoName}
      statusWord={statusWord} changingBase={changingBase} baseBranch={baseBranch} requested={requested}
      state={state} viewers={viewers} mineAsked={mineAsked} approvals={approvals} mergeable={mergeable}
      offline={offline} forges={forges} scoped={scoped} checkList={checkList} tab={tab}
      waitingForChecks={waitingForChecks} reviewing={reviewing} reviewPending={reviewPending}
      onReviewPendingChange={setReviewPending} canMerge={canMerge} open={open}
      method={method} setMergeMethod={setMergeMethod} auto={auto} setAuto={setAuto}
      deleteAfter={deleteAfter} setDeleteAfter={setDeleteAfter} gate={gate} askedHint={askedHint}
      mergeMenu={mergeMenu} setMergeMenu={setMergeMenu} openMerge={openMerge} review={review}
      own={own} forgeLabel={forgeLabel} card={card} people={people} reloadDetail={detail.reloadNow}
    />
  );

  const subMeta = [numberLabel(pull), subTitle.trim()].filter(Boolean).join(" \u00b7 ");
  return (
    <article className="pull-page" aria-label={pull.title} data-state={state}>
      <PullPageHead
        actions={<>{forgeLink}{moreActions}</>}
        title={editing !== null ? titleForm : <h1 ref={titleHeading} tabIndex={-1} data-page-title>{pull.title}</h1>}
        mark={runMark}
        sub={
          <>
            <span className="pull-sub-meta" title={subMeta}>
              {subMeta}
            </span>
            <StatusPill tone={statusTone} label={statusWord} />
            {requested !== null ? <span className="pull-changes-label">Changes requested</span> : null}
          </>
        }
      />
      {topNotice}
      <PullHost.Provider value={current}>
        {offline ? (
          <OfflineLine
            ago={agoWords(loadedAt ?? Date.now(), Date.now())}
            onRetry={() => {
              checkConnectionNow();
              void detail.reloadNow();
              void extras.reloadNow();
            }}
          />
        ) : tab === "checks" && failing > 0 ? (
          <PullsBanner tone="err" icon={<X size={14} aria-hidden />} actions={null}>
            {failing} {failing === 1 ? "check" : "checks"} failed
          </PullsBanner>
        ) : requested !== null ? null : checkingBanner ? (
          <PullsBanner icon={null} actions={actionSpace}>{checking}</PullsBanner>
        ) : (
          <PullStateBanner
            pull={pull} state={state} failed={failedCheck} own={own} reviewing={reviewing} reviewPending={reviewPending} approvalCount={approvals}
            actions={{
              reopen: () => void act("reopen", "Reopened"),
              ready: () => void update({ draft: false }, "Ready for review"),
              approve: review.head ? submitReview : undefined,
              requestChanges: () => { if (!reviewPendingRef.current) setReviewing(true); },
              deleteBranch: () => setConfirm("delete_branch"),
              fix: (check) => void fixCheckInThread({ projectId, repoId, number, pullTitle: pull.title, check, engines, refreshAll, pushToast }),
            }}
          />
        )}
        {reviewNotice}
        <Stack projectId={projectId} number={number} onOpen={onOpen} />
        <PullPageBody
          projectId={projectId} number={number} repoId={repoId} page={page} tab={tab} setTab={setTab}
          tabsId={tabsId} pageOrder={pageOrder} counts={counts} current={current} pull={pull} head={head} files={files}
          additions={additions} deletions={deletions} scoped={scoped} fileList={fileList}
          checkList={checkList} review={review} requested={requested} activity={activity as TimelineRead} conversation={conversation}
          runTask={runTask} runPending={runPending} runResolved={runResolved} description={description}
          side={side} reloadDetail={detail.reload} reloadDetailNow={detail.reloadNow}
        />
        {dialogs}
      </PullHost.Provider>
    </article>
  );
}
