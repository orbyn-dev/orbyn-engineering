import { usePullChecks, withCurrentChecks } from "./usePullChecks";
import { allows, hostLink, hostName, PullHost, reviewHead, scopedHost } from "./pullHost";
import { ProviderNotice } from "./ProviderNotice";
import { Ellipsis, EllipsisVertical, ExternalLink, GitMerge, MessageSquare, Pencil, X } from "lucide-react";
import "../pulls.css";
import { useEffect, useId, useMemo, useState, type ReactNode } from "react";
import { tabKeys } from "../../../ui/tabKeys";
import { usePageLabel } from "./pageLabel";
import type { PullRequestDetail } from "../../../api/types";
import { agoWords } from "../../../lib/format";
import { topics } from "../../../lib/dataRefresh";
import { pullChanged } from "../model/pullTopics";
import { toFailure, useAsync } from "../../../lib/useAsync";
import { navigate } from "../../../product/state/route";
import { useUi } from "../../../product/state/ui";
import { useWorkspace } from "../../../product/state/workspace";
import { Button, IconButton, Pill } from "../../../ui/controls";
import { ConfirmDialog } from "../../../ui/Dialog";
import { Menu } from "../../../ui/Menu";
import { Presence } from "../../../ui/Presence";
import { ProofFromCrewCard, RunTab } from "../../crew";
import { PullCode } from "./PullCode";
import { PullConversation } from "./PullConversation";
import { PullGuide } from "./PullGuide";
import { repoPart, useFileList, useFileReader, usePullRepo, usePullRepoName, withRepoMergeHint } from "./pullRepo";
import { pullsApi, pullsIn } from "../api";
import { checkConnectionNow, useConnectionKind } from "../../../product/state/connection";
import { numberLabel } from "../../../product/pulls/labels";
import { useVisibleProjects } from "../../../product/state/workspace";
import { PullsBanner } from "../list/PullStates";
import { Loading } from "../../../product/ui/states";
import { useRunTab } from "./useRunTab";
import { RequestChangesCard, RequestedChangesEntry } from "./RequestChanges";
import { MergeDialog } from "./MergeDialog";
import { rememberDeleteBranch, useMergeOptions } from "../model/mergeOptions";
import { startMergeMethod, useMergeMethodSetting } from "../model/mergeMethod";
import { PullWorkItemsCard } from "./PullWorkItemsCard";
import { ChangeBreakdownCard, LinkedThreadsCard } from "./PullLinkedCards";
import { fixCheckInThread } from "./fixCheckThread";
import { ChecksCard, FilesCard, MergeRow, OfflineLine, PullStateBanner, Row } from "./PullDetailBlocks";
import { approvalWords, baseChangeAllowed, bodyOpensWith, changesNeedYou, conflictWords, mergeGate, ownPull, pageState, requestedByMeHint, reviewAskedOf, reviewWords } from "../model/pullModel";
import { Checks, Description, PullPeople } from "./PullSummaryCards";
import { Timeline, TimelineList, type TimelineRead, useTimelineEvents } from "./PullTimeline";
import { Stack } from "./PullStack";
import { BaseBranch, PAGE_LABELS, pullDetailError, pullDetailLoading, PullPageHead, TAB_LABELS, TitleForm, pullMenuItems, type Tab } from "./PullDetailParts";


/** One pull request: Summary, Guide, Timeline and Code, with merge and review. */
export function PullDetail({
  projectId,
  number,
  layout = "panel",
  initialTab,
  onClose,
  onOpen,
}: {
  projectId: string;
  number: number;
  /** A page of its own, or the compact view inside a thread's side panel. */
  layout?: "page" | "panel";
  /** The tab to open on, when the way in named one: the list's Crew run marker asks for the Run page. */
  initialTab?: Tab;
  /** In the panel: back to the thread's linked pull requests. */
  onClose?(): void;
  /** Moves to another pull request in the same stack. */
  onOpen?(number: number): void;
}) {
  const changed = pullChanged(projectId, number);
  const repoId = usePullRepo(), api = pullsIn(repoId);
  const detail = useAsync(`pull:${projectId}${repoPart(repoId)}:${number}`, (signal, how) => api.detail(projectId, number, signal, how.background ? undefined : { priority: "foreground" }, how.force), { keep: true, refreshOn: changed });
  const page = layout === "page";
  const head = detail.data?.head_sha ?? detail.data?.pull.updated_at ?? "";
  const fileList = useFileList(`pull-files:${projectId}${repoPart(repoId)}:${number}:${page}:${head}`, useFileReader(projectId, number, head, reviewHead(detail.data)), { enabled: page && !!detail.data, fresh: true, refreshOn: changed });
  const scoped = scopedHost(detail.data);
  const checkList = usePullChecks(projectId, number, !!detail.data && (page || scoped), detail.reloadNow, scoped ? detail.data?.head_sha ?? "" : undefined);
  const revision = detail.data?.pull.updated_at ?? null;
  const extras = useAsync(`pull-extras:${projectId}${repoPart(repoId)}:${number}:${page}:${detail.data ? "loaded" : "pending"}:${revision}`, (signal, how) =>
    page && detail.data ? api.details({ pulls: [{ project_id: projectId, number, updated_at: revision }], fresh: how.force }, signal) : Promise.resolve({ details: [], paused: [] }),
    { refreshOn: changed },
  );
  const forges = useAsync("pulls:forges", (signal) => pullsApi.forges(signal), { refreshOn: topics("forges") });
  const repoName = usePullRepoName(projectId, repoId, page);
  const connection = useConnectionKind();
  const projects = useVisibleProjects();
  /** The review card is open, and what was sent once it was. */
  const [reviewing, setReviewing] = useState(false);
  const [requested, setRequested] = useState<string | null>(null);
  /** What was typed in the review card, kept for the visit if the card is closed and opened again. */
  const [reviewNote, setReviewNote] = useState("");
  const [confirm, setConfirm] = useState<"close" | "delete_branch" | null>(null);
  // The merge menu and the merge dialog offer the same two options: one state, for this pull request.
  const { auto: savedAuto, setAuto, deleteBranch: deleteAfter, setDeleteBranch: setDeleteAfter } = useMergeOptions(projectId, number);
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
  const [changingBase, setChangingBase] = useState(false);
  const [menu, setMenu] = useState<{ x: number; y: number } | null>(null);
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
  const pageHead = (title: ReactNode, pill?: ReactNode) => (
    <PullPageHead title={title} mark={runMark} sub={<>{`#${number}`} {"\u00b7"} {subTitle}{pill}</>} />
  );
  if (detail.status === "loading") return pullDetailLoading({ page, number, pageHead });
  if (detail.status === "error" && !detail.data) return pullDetailError({ page, number, pageHead, signedOut, forgeLabel, failure: detail.error, onRetry: () => {
    void detail.reloadNow();
    void extras.reloadNow();
  } });
  const current = detail.data as PullRequestDetail;
  const { mergeable, additions, deletions, changed_files: files } = current;
  const pull = scoped ? withCurrentChecks(current.pull, checkList.data) : current.pull;
  const link = hostLink(current);
  const auto = allows(current, "auto_merge") && savedAuto;
  const canMerge = allows(current, "merge");
  const waitingForChecks = scoped && checkList.status !== "ready";
  const failedCheck = checkList.data?.find((check) => check.state === "fail" && check.blocking !== false);
  const offline = connection === "offline";
  const gate = waitingForChecks ? { enabled: false, hint: checkList.error ? "Check the pull request before merging." : "Loading checks…" }
    : mergeGate(pull, mergeable, { offline, auto, forge: forgeLabel });
  const open = pull.state === "open";
  const run = async (work: Promise<unknown>, done: string) => {
    try {
      await work;
      pushToast(done);
      void detail.reload();
      // A merge can delete the branch a checkout was on.
      void useWorkspace.getState().refreshManaged();
      // What the banner and the tab counts read goes stale with the pull request.
      if (page) {
        void extras.reloadNow();
        void checkList.reload();
      }
    } catch (failure) {
      pushToast(`Couldn't do that. ${toFailure(failure).message}`);
    }
  };
  const update = (change: Parameters<typeof pullsApi.update>[2], done: string) => run(api.update(projectId, number, change), done);
  const act = (action: string, done: string) => run(api.action(projectId, number, action), done);
  const engine = engines?.find((entry) => entry.installed)?.id;
  const work = async () => {
    if (!engine) {
      pushToast("Install an engine first.");
      return;
    }
    try {
      const thread = await api.work(projectId, number, engine);
      await refreshAll();
      navigate({ name: "thread", id: thread.id });
    } catch (failure) {
      pushToast(`Couldn't start a thread. ${toFailure(failure).message}`);
    }
  };
  const checkout = async (worktree: boolean) => {
    try {
      const done = await api.checkout(projectId, number, worktree);
      pushToast(done.warning ?? `Checked out ${done.branch}`);
    } catch (failure) {
      pushToast(`Couldn't check it out. ${toFailure(failure).message}`);
    }
  };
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
  const description = <Description detail={current} projectId={projectId} onSave={(body) => update({ body }, "Description saved")} />;
  const other =
    tab === "guide" ? (
      <PullGuide projectId={projectId} number={number} headSha={current.head_sha} />
    ) : tab === "timeline" ? (
      <Timeline projectId={projectId} number={number} />
    ) : (
      <PullCode projectId={projectId} number={number} headBranch={pull.head} head={head} expected={files} onReviewed={detail.reload} onStale={detail.reloadNow} />
    );
  const dialogs = (
    <>
      {confirm ? (
        <ConfirmDialog
          title={confirm === "close" ? `Close #${number}?` : "Delete the branch?"}
          confirmLabel={confirm === "close" ? "Close pull request" : "Delete branch"}
          tone="danger"
          cancelFocus
          onClose={() => setConfirm(null)}
          onConfirm={() => run(api.action(projectId, number, confirm), confirm === "close" ? "Closed" : "Branch deleted")}
        >
          <p>{confirm === "close" ? `${pull.title} is closed without merging. It can be reopened.` : `${pull.head} is deleted from the forge.`}</p>
        </ConfirmDialog>
      ) : null}
      {merging ? (
        <MergeDialog
          projectId={projectId}
          initialMethod={method}
          onStale={() => {
            void detail.reload();
            void extras.reloadNow();
            void checkList.reload();
            void fileList.reload();
          }}
          fixedMethod={page}
          detail={current}
          onClose={() => setMerging(false)}
          onMerged={() => {
            pushToast("Merged");
            void detail.reload();
            if (page) {
              void extras.reloadNow();
              void checkList.reload();
            }
          }}
        />
      ) : null}
      <Presence>{menu ? <Menu x={menu.x} y={menu.y} label="Pull request actions" items={items} onClose={() => setMenu(null)} /> : null}</Presence>
    </>
  );

  if (!page) {
    return (
      <PullHost.Provider value={current}><article className="pull-detail" aria-label={pull.title}>
        <header className="pull-detail-head">
          <div>
            {editing !== null ? (
              titleForm
            ) : (
              <h2>
                {pull.title}{" "}
                <IconButton label="Edit title" onClick={() => setEditing(pull.title)}>
                  <Pencil size={12} aria-hidden />
                </IconButton>
              </h2>
            )}
            <p>
              <Pill tone={open ? "info" : pull.state === "merged" ? "accent" : "neutral"}>
                {pull.draft ? "Draft" : pull.state}
              </Pill>{" "}
              #{pull.number} · {pull.head} into {baseBranch}
              {additions !== null ? ` · +${additions} -${deletions ?? 0}, ${files ?? 0} files` : ""}
              {current.auto_merge ? " · Merges when checks pass" : ""}
            </p>
          </div>
          <span className="pull-detail-actions">
            {moreActions}
            {link ? <a className="icon-btn" href={link} target="_blank" rel="noreferrer" aria-label="Open on the forge">
              <ExternalLink size={14} aria-hidden />
            </a> : null}
            {onClose ? (
              <IconButton label="Close pull request" onClick={onClose}>
                <X size={14} aria-hidden />
              </IconButton>
            ) : null}
          </span>
        </header>
        <Stack projectId={projectId} number={number} onOpen={onOpen} />
        <div className="pull-tabs segment" role="tablist" aria-label="Pull request" onKeyDown={(event) => tabKeys(event, (at) => setTab(order[at] ?? "summary"))}>
          {tabs}
        </div>
        <div className="pull-body" role="tabpanel" id={`${tabsId}-panel`} aria-labelledby={`${tabsId}-${tab}`}>
          {tab === "summary" ? (
            <>
              {description}
              {people}
              <Checks shared={scoped ? checkList : undefined} projectId={projectId} number={number} pull={pull} />
              <PullConversation projectId={projectId} number={number} />
            </>
          ) : (
            other
          )}
        </div>
        <footer className="pull-foot">
          <Button small icon={<MessageSquare size={14} aria-hidden />} onClick={() => void work()}>
            Work on this
          </Button>
          {open ? (
            <>
              <Button small onClick={() => setConfirm("close")}>
                Close
              </Button>
              <Button
                small
                tone="primary"
                icon={<GitMerge size={14} aria-hidden />}
                disabled={!canMerge || (scoped ? !gate.enabled : mergeable === "conflicting")}
                onClick={openMerge}
              >
                Merge
              </Button>
            </>
          ) : pull.state === "closed" ? (
            <Button small onClick={() => void act("reopen", "Reopened")}>
              Reopen
            </Button>
          ) : null}
        </footer>
        {dialogs}
      </article></PullHost.Provider>
    );
  }

  const viewers = (forges.data ?? []).flatMap((one) => (one.signed_in && one.viewer ? [one.viewer] : []));
  const mine = extras.data?.details.find((row) => row.project_id === projectId && row.number === number && (row.repo_id ?? undefined) === (repoId && repoId !== projectId ? repoId : undefined));
  const reviewAsked = reviewAskedOf(mine, viewers);
  const own = ownPull(pull, viewers);
  const state = pageState(pull, mergeable, reviewAsked);
  // A known zero cannot sit beside an approved state, so it reads as unknown.
  const approvals = mine?.approval_count ? mine.approval_count : undefined;
  const mergeHint = state === "approved" && approvals !== undefined && gate.hint === "No conflicts"
    ? `${approvalWords(approvals)} · No conflicts`
    : gate.hint;
  // The person's own latest review asked for changes, now or in this session.
  const mineAsked = requested !== null || mine?.viewer_review_state === "changes_requested";
  const askedHint = requestedByMeHint(gate.hint, mineAsked) ?? mergeHint;
  const submitReview = (event: "approve" | "request_changes") =>
    run(pullsIn(repoId, reviewHead(current)).review(projectId, number, event, ""), event === "approve" ? "Approved" : "Changes requested");
  const forgeLink = link && (
    <a className="btn btn-secondary btn-small pull-forge" href={link} target="_blank" rel="noreferrer" aria-disabled={offline || undefined} tabIndex={offline ? -1 : undefined} onClick={(event) => offline && event.preventDefault()}>
      Open on {forge === "The host" ? "the forge" : forge}
    </a>
  );
  const pageOrder = (runTask === null && !runPending ? ["summary", "guide", "timeline", "code", "checks"] : ["summary", "guide", "timeline", "code", "checks", "run"]) as readonly Tab[];
  const counts: Partial<Record<Tab, number | null | undefined>> = {
    // What the tab lists: comments, reviews and commits alike. Until it has loaded, the comments alone.
    timeline: activity.data ? activity.data.length : mine?.comment_count,
    code: files === null ? undefined : Number(files),
    checks: scoped ? checkList.data?.length : pull.checks?.total,
  };
  const pageTabs = pageOrder.map((entry) => (
    <button
      key={entry}
      type="button"
      role="tab"
      id={`${tabsId}-${entry}`}
      aria-controls={`${tabsId}-panel`}
      aria-selected={tab === entry}
      tabIndex={tab === entry ? 0 : -1}
      onClick={() => setTab(entry)}
    >
      {PAGE_LABELS[entry]}
      {counts[entry] !== undefined && counts[entry] !== null ? ` \u00b7 ${counts[entry]}` : ""}
    </button>
  ));
  const pillTone = open && !pull.draft ? "info" : pull.state === "merged" ? "accent" : "neutral";
  const statusWord = pull.draft ? "Draft" : pull.state[0]!.toUpperCase() + pull.state.slice(1);
  const failing = pull.checks?.failing ?? 0;

  return (
    <article className="pull-page" aria-label={pull.title} data-state={state}>
      <PullPageHead
        actions={
          <>
            {forgeLink}
            {moreActions}
          </>
        }
        title={
          editing !== null ? (
            titleForm
          ) : (
            <h1 tabIndex={-1} data-page-title>
              {pull.title}
            </h1>
          )
        }
        mark={runMark}
        sub={
          <>
            {numberLabel(pull)} {"\u00b7"} {subTitle}
            <Pill tone={pillTone}>{statusWord}</Pill>
            {requested !== null ? <span className="pull-changes-label">Changes requested</span> : null}
          </>
        }
      />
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
      ) : requested !== null ? null : (
        <PullStateBanner
          pull={pull}
          state={state}
          failed={failedCheck}
          own={own}
          reviewing={reviewing}
          approvalCount={approvals}
          actions={{
            reopen: () => void act("reopen", "Reopened"),
            ready: () => void update({ draft: false }, "Ready for review"),
            approve: () => void submitReview("approve"),
            requestChanges: () => setReviewing(true),
            deleteBranch: () => setConfirm("delete_branch"),
            fix: (check) => void fixCheckInThread({ projectId, repoId, number, pullTitle: pull.title, check, engines, refreshAll, pushToast }),
          }}
        />
      )}
      <Stack projectId={projectId} number={number} onOpen={onOpen} />
      <div className="pull-page-tabs" role="tablist" aria-label="Pull request" onKeyDown={(event) => tabKeys(event, (at) => setTab(pageOrder[at] ?? "summary"))}>
        {pageTabs}
      </div>
      <div className="pull-page-body" role="tabpanel" id={`${tabsId}-panel`} aria-labelledby={`${tabsId}-${tab}`}>
        {tab === "guide" || tab === "code" || tab === "timeline" || tab === "checks" || (tab === "run" && (runTask !== null || runPending)) ? (
          <div className="pull-cols">
            <div className="pull-main">
              {tab === "guide" ? (
                <PullGuide projectId={projectId} number={number} headSha={current.head_sha} />
              ) : tab === "code" ? (
                <PullCode projectId={projectId} number={number} headBranch={pull.head} head={head} expected={files} shared={fileList} onReviewed={detail.reload} onStale={detail.reloadNow} />
              ) : tab === "timeline" ? (
                <>
                  <PullConversation projectId={projectId} number={number} />
                  <TimelineList events={activity as TimelineRead} />
                </>
              ) : tab === "run" && runTask !== null ? (
                <RunTab task={runTask} pull={number} currentHead={current.head_sha} />
              ) : tab === "run" ? (
                <Loading label="Opening the run page" />
              ) : (
                <Checks shared={scoped ? checkList : undefined} projectId={projectId} number={number} pull={pull} />
              )}
            </div>
            <div className="pull-side">{sideColumn()}</div>
          </div>
        ) : (
          <div className="pull-cols">
            <div className="pull-main">
              <div className="pull-card pull-summary">
                {bodyOpensWith(current.body, "Summary") ? null : <b>Summary</b>}
                {description}
              </div>
              {page && !repoId ? <ProofFromCrewCard taskId={runTask} runResolved={runResolved} currentHead={current.head_sha} onOpenRun={() => setTab("run")} /> : null}
              {requested !== null ? <RequestedChangesEntry note={requested} /> : null}
              <ChangeBreakdownCard projectId={projectId} number={number} />
              {scoped && fileList.error ? <ProviderNotice section="Files" error={fileList.error} retry={fileList.error.code === "pull_head_changed" ? detail.reloadNow : fileList.reloadNow} /> : <FilesCard files={fileList.data ?? []} additions={additions === null ? null : Number(additions)} deletions={deletions === null ? null : Number(deletions)} />}
            </div>
            <div className="pull-side">{sideColumn()}</div>
          </div>
        )}
      </div>
      {dialogs}
      </PullHost.Provider>
    </article>
  );

  /** Status, checks and merge: the same beside every tab. */
  function sideColumn() {
    return (
      <>
        <div className="pull-card pull-status">
          {repoName ? <Row name="Repository">{repoName}</Row> : null}
          <Row name="Status">{statusWord}</Row>
          <Row name="Branch">
            <span className="pull-mono" title={changingBase ? undefined : `${pull.head} \u2192 ${pull.base}`}>
              {pull.head} {"\u2192"} {baseBranch}
            </span>
          </Row>
          {/* Amber only where the person is waited on; a conflict and changes the person asked for stay ink. */}
          <Row name="Review" tone={requested === null && (state === "review" || (state === "changes" && changesNeedYou(pull, viewers))) ? "warn" : undefined}>
            {reviewWords(pull, current.reviewers, viewers, mineAsked, approvals)}
          </Row>
          <Row name="Conflicts">{conflictWords(mergeable)}</Row>
        </div>
        <LinkedThreadsCard projectId={projectId} number={number} />
        <PullWorkItemsCard projectId={projectId} number={number} offline={offline} refreshPull={detail.reloadNow}
          account={forges.data?.find((host) => host.id === "azure")} />
        {scoped && checkList.error ? (
          tab === "checks" ? null : <ProviderNotice section="Checks" error={checkList.error} retry={checkList.reload} />
        ) : scoped && !checkList.data?.length ? (
          <div className="pull-card"><Row name="Checks">{waitingForChecks ? "Loading…" : "No checks"}</Row></div>
        ) : <ChecksCard pull={pull} checks={checkList.data} collapsed={reviewing} />}
        {!canMerge && open ? <ProviderNotice message="Open the pull request to merge on the host." /> : null}
        <MergeRow
          method={method}
          onMethod={setMergeMethod}
          auto={auto}
          onAuto={setAuto}
          deleteBranch={deleteAfter}
          onDeleteBranch={(on) => {
            setDeleteAfter(on);
            rememberDeleteBranch(projectId, on);
          }}
          gate={withRepoMergeHint(
            current.auto_merge ? { ...gate, hint: "Merges when checks pass" } : { ...gate, hint: askedHint },
            repoName,
          )}
          menu={mergeMenu}
          onMenu={setMergeMenu}
          onMerge={openMerge}
          hidden={!canMerge || pull.state === "merged"}
          dim={reviewing}
        />
        {reviewing ? (
          <RequestChangesCard
            projectId={projectId}
            number={number}
            own={own}
            ownKnown={forges.status === "ready"}
            note={reviewNote}
            onNote={setReviewNote}
            forge={forgeLabel}
            onCancel={() => setReviewing(false)}
            onDone={(note) => {
              setReviewing(false);
              setReviewNote("");
              setRequested(note);
              void detail.reload();
              void extras.reloadNow();
              // The review is an entry of the conversation: the tab counts it once the activity is read again.
              if (activityWanted) void activity.reloadNow();
              else setActivityWanted(true);
            }}
            onUnknown={() => {
              void detail.reload();
              void extras.reloadNow();
            }}
          />
        ) : null}
        {people}
      </>
    );
  }
}
