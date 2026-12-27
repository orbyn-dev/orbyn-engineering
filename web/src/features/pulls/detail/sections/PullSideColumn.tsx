import type { ReactNode } from "react";
import type { ForgeStatus, PullRequest, PullRequestDetail } from "../../../../api/types";
import type { AsyncState } from "../../../../lib/useAsync";
import { useWaited } from "../../../../lib/motion";
import { rememberDeleteBranch } from "../../model/mergeOptions";
import { conflictWords, ownPull, reviewWords, type PageState } from "../../model/pullModel";
import { ProviderNotice } from "../ProviderNotice";
import { ChecksCard, MergeRow, Row } from "../PullDetailBlocks";
import type { Tab } from "../PullDetailParts";
import { canRequestChanges } from "../pullHost";
import { LinkedThreadsCard, useLinkedThreads } from "../PullLinkedCards";
import { withRepoMergeHint } from "../pullRepo";
import { PullWorkItemsCard } from "../PullWorkItemsCard";
import { RequestChangesCard } from "../RequestChanges";
import type { usePullChecks } from "../usePullChecks";
import type { usePullReview } from "../usePullReview";

export interface PullSideColumnProps {
  projectId: string;
  number: number;
  current: PullRequestDetail;
  pull: PullRequest;
  repoName: string | null;
  statusWord: string;
  changingBase: boolean;
  baseBranch: ReactNode;
  requested: ReturnType<typeof usePullReview>["requested"];
  state: PageState;
  viewers: string[];
  mineAsked: boolean;
  approvals: number | undefined;
  mergeable: PullRequestDetail["mergeable"];
  offline: boolean;
  forges: AsyncState<ForgeStatus[]>;
  scoped: boolean;
  checkList: ReturnType<typeof usePullChecks>;
  tab: Tab;
  waitingForChecks: boolean;
  reviewing: boolean;
  reviewPending: boolean;
  onReviewPendingChange: (pending: boolean) => void;
  canMerge: boolean;
  open: boolean;
  method: string;
  setMergeMethod: (next: string) => void;
  auto: boolean;
  setAuto: (next: boolean) => void;
  deleteAfter: boolean;
  setDeleteAfter: (next: boolean) => void;
  gate: { enabled: boolean; hint: string };
  askedHint: string;
  mergeMenu: { x: number; y: number } | null;
  setMergeMenu: (next: { x: number; y: number } | null) => void;
  openMerge: () => Promise<void>;
  review: ReturnType<typeof usePullReview>["review"];
  own: boolean;
  forgeLabel: string;
  card: ReturnType<typeof usePullReview>["card"];
  people: ReactNode;
  reloadDetail: () => void;
}

/** Status, checks and merge: the same beside every tab. */
export function PullSideColumn({
  projectId,
  number,
  current,
  pull,
  repoName,
  statusWord,
  changingBase,
  baseBranch,
  requested,
  state,
  viewers,
  mineAsked,
  approvals,
  mergeable,
  offline,
  forges,
  scoped,
  checkList,
  tab,
  waitingForChecks,
  reviewing,
  reviewPending,
  onReviewPendingChange,
  canMerge,
  open,
  method,
  setMergeMethod,
  auto,
  setAuto,
  deleteAfter,
  setDeleteAfter,
  gate,
  askedHint,
  mergeMenu,
  setMergeMenu,
  openMerge,
  review,
  own,
  forgeLabel,
  card,
  people,
  reloadDetail,
}: PullSideColumnProps) {
  const reviewText = reviewWords(pull, current.reviewers, viewers, mineAsked, approvals);
  const loadingNames = forges.status === "loading" && current.reviewers.length > 0
    && !pull.draft && !mineAsked && pull.review_state !== "approved" && pull.review_state !== "changes_requested";
  const showLoading = useWaited(loadingNames);
  const linkedThreads = useLinkedThreads(projectId, number);
  const hasLinkedThreads = (linkedThreads.data ?? []).some((entry) => !entry.lifecycle?.archived_at);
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
        <Row name="Review" tone={requested === null && (state === "review" || (state === "changes" && ownPull(pull, viewers))) ? "warn" : undefined}>
          <span className="pull-review-value">
            {loadingNames ? (
              <>
                <span aria-hidden="true" style={{ visibility: "hidden" }}>{reviewText}</span>
                <span role="status" aria-label="Loading reviewers" aria-busy="true">{showLoading && "Loading reviewers…"}</span>
              </>
            ) : reviewText}
          </span>
        </Row>
        <Row name="Conflicts">{conflictWords(mergeable)}</Row>
      </div>
      <LinkedThreadsCard projectId={projectId} number={number} shared={linkedThreads} />
      <PullWorkItemsCard
        projectId={projectId}
        number={number}
        offline={offline}
        refreshPull={reloadDetail}
        account={forges.data?.find((host) => host.id === "azure")}
      />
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
          hasLinkedThreads,
        )}
        menu={mergeMenu}
        onMenu={setMergeMenu}
        onMerge={openMerge}
        hidden={!canMerge || pull.state === "merged"}
        dim={reviewing}
      />
      {reviewing && canRequestChanges(current) ? (
        <RequestChangesCard
          review={review}
          projectId={projectId}
          number={number}
          own={own}
          ownKnown={forges.status === "ready"}
          forge={forgeLabel}
          reviewPending={reviewPending}
          onReviewPendingChange={onReviewPendingChange}
          {...card}
        />
      ) : null}
      {people}
    </>
  );
}
