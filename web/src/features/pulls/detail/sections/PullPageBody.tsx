import { useEffect, useRef, type ReactNode } from "react";
import type { PullRequest, PullRequestDetail } from "../../../../api/types";
import { Loading } from "../../../../product/ui/states";
import { tabKeys } from "../../../../ui/tabKeys";
import { ProofFromCrewCard, RunTab } from "../../../crew";
import { ProviderNotice } from "../ProviderNotice";
import { PullCode } from "../PullCode";
import { PullConversation, type PullConversationRead } from "../PullConversation";
import { FilesCard } from "../PullDetailBlocks";
import { PAGE_LABELS, type Tab } from "../PullDetailParts";
import { PullGuide } from "../PullGuide";
import { ChangeBreakdownCard } from "../PullLinkedCards";
import type { useFileList } from "../pullRepo";
import { Checks } from "../PullSummaryCards";
import { PullArtifacts } from "./PullArtifacts";
import { TimelineList, type TimelineRead } from "../PullTimeline";
import { RequestedChangesEntry } from "../RequestChanges";
import type { usePullChecks } from "../usePullChecks";
import type { usePullReview } from "../usePullReview";

export interface PullPageBodyProps {
  projectId: string;
  number: number;
  repoId: string | undefined;
  page: boolean;
  tab: Tab;
  setTab: (next: Tab) => void;
  tabsId: string;
  pageOrder: readonly Tab[];
  counts: Partial<Record<Tab, number | null | undefined>>;
  current: PullRequestDetail;
  pull: PullRequest;
  head: string;
  files: PullRequestDetail["changed_files"];
  additions: PullRequestDetail["additions"];
  deletions: PullRequestDetail["deletions"];
  scoped: boolean;
  fileList: ReturnType<typeof useFileList>;
  checkList: ReturnType<typeof usePullChecks>;
  review: ReturnType<typeof usePullReview>["review"];
  requested: ReturnType<typeof usePullReview>["requested"];
  activity: TimelineRead;
  conversation: PullConversationRead;
  runTask: string | null;
  runPending: boolean;
  runResolved: boolean;
  description: ReactNode;
  side: ReactNode;
  reloadDetail: () => void;
  reloadDetailNow: () => void;
}

type TabBarProps = Pick<PullPageBodyProps, "tab" | "tabsId" | "pageOrder" | "counts" | "additions" | "deletions">
  & Partial<Pick<PullPageBodyProps, "setTab">>;

export function PullPageTabs({ tab, setTab, tabsId, pageOrder, counts, additions, deletions }: TabBarProps) {
  const listRef = useRef<HTMLDivElement | null>(null);
  const orderKey = pageOrder.join(",");

  useEffect(() => {
    const list = listRef.current;
    if (!list) return;
    const reveal = () => {
      const active = list.querySelector<HTMLElement>('[role="tab"][aria-selected="true"]');
      if (active && typeof active.scrollIntoView === "function") {
        active.scrollIntoView({ block: "nearest", inline: "nearest" });
      }
    };
    reveal();
    window.addEventListener("resize", reveal);
    let ro: ResizeObserver | null = null;
    if (typeof ResizeObserver === "function") {
      ro = new ResizeObserver(reveal);
      ro.observe(list);
    }
    return () => {
      window.removeEventListener("resize", reveal);
      ro?.disconnect();
    };
  }, [tab, orderKey]);

  return (
    <div className="pull-page-tabbar">
      <div ref={listRef} className="pull-page-tabs" role="tablist" aria-label="Pull request" onKeyDown={setTab && ((event) => tabKeys(event, (at) => setTab(pageOrder[at] ?? "summary")))}>
        {pageOrder.map((entry) => (
          <button
            key={entry}
            type="button"
            role="tab"
            id={`${tabsId}-${entry}`}
            aria-controls={`${tabsId}-panel`}
            aria-selected={tab === entry}
            tabIndex={tab === entry ? 0 : -1}
            disabled={!setTab}
            onClick={setTab && (() => setTab(entry))}
          >
            {PAGE_LABELS[entry]}
            {counts[entry] !== undefined && counts[entry] !== null ? ` \u00b7 ${counts[entry]}` : ""}
          </button>
        ))}
      </div>
      {additions !== null ? (
        <span className="pull-tab-diff pull-tab-diff-end" aria-label={`${Number(additions)} additions, ${Number(deletions ?? 0)} deletions`}>
          <span className="pull-tab-add">+{Number(additions)}</span>
          <span className="pull-tab-del">−{Number(deletions ?? 0)}</span>
        </span>
      ) : null}
    </div>
  );
}

export function PullPageBody({
  projectId,
  number,
  repoId,
  page,
  tab,
  setTab,
  tabsId,
  pageOrder,
  counts,
  current,
  pull,
  head,
  files,
  additions,
  deletions,
  scoped,
  fileList,
  checkList,
  review,
  requested,
  activity,
  conversation,
  runTask,
  runPending,
  runResolved,
  description,
  side,
  reloadDetail,
  reloadDetailNow,
}: PullPageBodyProps) {
  return (
    <>
      <PullPageTabs {...{ tab, setTab, tabsId, pageOrder, counts, additions, deletions }} />
      <div className="pull-page-body" data-tab={tab} role="tabpanel" id={`${tabsId}-panel`} aria-labelledby={`${tabsId}-${tab}`}>
      {tab === "guide" || tab === "code" || tab === "timeline" || tab === "checks" || (tab === "run" && (runTask !== null || runPending)) ? (
        <div className="pull-cols">
          <div className="pull-main">
            {tab === "guide" ? (
              <PullGuide projectId={projectId} number={number} headSha={current.head_sha} />
            ) : tab === "code" ? (
              <PullCode review={review} projectId={projectId} number={number} headBranch={pull.head} head={head} expected={files} shared={fileList} onReviewed={reloadDetail} onStale={reloadDetailNow} />
            ) : tab === "timeline" ? (
              <>
                <PullConversation review={review} projectId={projectId} number={number} shared={conversation} />
                <TimelineList
                  events={activity}
                  hasConversation={
                    conversation.status === "loading"
                    || (conversation.data?.comments.length ?? 0) > 0
                    || (conversation.data?.threads.length ?? 0) > 0
                  }
                />
              </>
            ) : tab === "run" && runTask !== null ? (
              <RunTab task={runTask} projectId={projectId} pull={number} currentHead={current.head_sha} />
            ) : tab === "run" ? (
              <Loading label="Opening the run page" />
            ) : (
              <>
                <Checks shared={scoped ? checkList : undefined} projectId={projectId} number={number} pull={pull} />
                <PullArtifacts projectId={projectId} number={number} pullUrl={pull.url} forge={current.forge} headSha={current.head_sha} />
              </>
            )}
          </div>
          <div className="pull-side">{side}</div>
        </div>
      ) : (
        <div className="pull-cols">
          <div className="pull-main">
            <div className="pull-card pull-summary">
              {description}
            </div>
            {page && !repoId && runTask ? <ProofFromCrewCard taskId={runTask} runResolved={runResolved} currentHead={current.head_sha} onOpenRun={() => setTab("run")} /> : null}
            {requested !== null ? <RequestedChangesEntry note={requested} /> : null}
            <ChangeBreakdownCard projectId={projectId} number={number} showLines={additions === null} />
            {scoped && fileList.error ? <ProviderNotice section="Files" error={fileList.error} retry={fileList.error.code === "pull_head_changed" ? reloadDetailNow : fileList.reloadNow} /> : <FilesCard files={fileList.data ?? []} additions={null} deletions={null} />}
          </div>
          <div className="pull-side">{side}</div>
        </div>
      )}
    </div>
    </>
  );
}
