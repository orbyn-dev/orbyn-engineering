import { useEffect, useLayoutEffect, useRef, useState } from "react";
import { ApiFailure } from "../../api/client";
import { pullsApi } from "../../api/pulls";
import type { PullRequestDetail } from "../../api/types";
import { toFailure, useAsync } from "../../lib/useAsync";
import { Field } from "../../ui/controls";
import { NativeButton, NativeSelect } from "../../ui/native";
import { allowsPullAction, canRequestChanges, pullHostLink } from "../pulls";
import { ActionDialog } from "./ActionDialog";
import { plain } from "./model";

const TARGET_INVALIDATED = Symbol("target-invalidated");

/** What a dialog needs to act on ONE repository's pull request: the thread, the number and the `repo_id` (absent for the primary). */
export interface RepoPull {
  threadId: string;
  number: number;
  repoId: string | undefined;
  /** Project-scoped `repo_id` for `pullsApi.detail` (`undefined` when `repo_id === projectId`, explicit otherwise). */
  detailRepoId?: string | undefined;
  /** The repository's name, plain text, for the title. */
  name: string;
}

/** Exact PR identity snapshot captured when merge confirmation opens, used to detect target drift across refreshes. */
export interface RepoMergeSnapshot extends RepoPull {
  projectId: string | undefined;
  rawRepoId: string;
  branch: string;
  state: string;
  head: string;
  base: string;
  url: string;
  title: string;
  draft: boolean;
  headSha: string | null;
  trusted: boolean;
}

export function repoMergeKey(s: RepoMergeSnapshot): string {
  return JSON.stringify([s.threadId, s.projectId ?? null, s.rawRepoId, s.repoId ?? null, s.number, s.state, s.head, s.base, s.branch, s.url, s.title, s.draft, s.headSha, s.trusted]);
}

export function sameRepoMergeTarget(opened: RepoMergeSnapshot, current: RepoMergeSnapshot | null): boolean {
  return current !== null && current.state === "open" && current.trusted && repoMergeKey(opened) === repoMergeKey(current);
}

function mergeMismatchReason(opened: RepoMergeSnapshot, current: RepoMergeSnapshot | null): string {
  if (!current) return `Pull request #${opened.number} is no longer available. Cancel and open Merge again if needed.`;
  if (!current.trusted) return `${opened.name} is no longer trusted. Cancel and trust the repository before merging.`;
  if (current.rawRepoId !== opened.rawRepoId || current.repoId !== opened.repoId || current.threadId !== opened.threadId || current.projectId !== opened.projectId) {
    return "The target repository changed. Cancel and open Merge again to confirm.";
  }
  if (current.number !== opened.number) return `Pull request #${opened.number} changed to #${current.number}. Cancel and open Merge again to review #${current.number}.`;
  if (current.state !== "open") return `Pull request #${opened.number} is ${plain(current.state)}. It can no longer be merged.`;
  return `Pull request #${opened.number} changed. Cancel and open Merge again to confirm.`;
}

const REVIEWS = [
  { value: "approve", label: "Approve" },
  { value: "comment", label: "Comment" },
  { value: "request_changes", label: "Request changes" },
];

/** A review of the repository's pull request. Approve needs no note; a comment or requested changes need one. One click, one write. */
interface ReviewProps { projectId?: string; pull: RepoPull; onClose(): void; onDone(): void }

export function RepoReviewDialog(props: ReviewProps) {
  const { threadId, repoId, number } = props.pull;
  return <RepoReview key={JSON.stringify([props.projectId, threadId, repoId, number])} {...props} />;
}

function RepoReview({ projectId, pull, onClose, onDone }: ReviewProps) {
  const [event, setEvent] = useState("approve");
  const [note, setNote] = useState("");
  const [stale, setStale] = useState<string>();
  const [incomplete, setIncomplete] = useState(false);
  const detailRepoId = "detailRepoId" in pull ? pull.detailRepoId : pull.repoId;
  const detail = useAsync(
    JSON.stringify(["repo-review", projectId, detailRepoId, pull.number]),
    (signal) => pullsApi.detail(projectId!, pull.number, signal, undefined, true, detailRepoId),
    { enabled: Boolean(projectId), fresh: true },
  );
  const head = detail.data?.head_sha;
  const link = pullHostLink(detail.data);
  const denied = detail.status === "ready" && !allowsPullAction(detail.data, "review");
  const choices = detail.data && !denied ? REVIEWS.filter((one) =>
    one.value !== "request_changes" || canRequestChanges(detail.data)) : [];
  const ready = Boolean(head && !stale && !incomplete && !detail.refreshing && detail.status === "ready"
    && choices.some((one) => one.value === event));
  return (
    <ActionDialog title={`Review pull request #${pull.number} in ${pull.name}`} confirmLabel="Submit review" disabled={!ready || (event !== "approve" && note.trim() === "")} onClose={onClose}
      onFailure={(failure) => {
        const { code } = toFailure(failure);
        if (code === "review_incomplete") {
          setIncomplete(true);
          return true;
        }
        if (code !== "pull_head_changed" || !head) return false;
        setStale(head);
        void detail.reloadNow();
        return true;
      }}
      onConfirm={async () => { await pullsApi.threadReview(pull.threadId, pull.number, event, note.trim(), pull.repoId, head!); onDone(); }}>
      {link ? <a href={link} target="_blank" rel="noreferrer">Review on the forge {head?.slice(0, 8)}</a> : null}
      {incomplete ? <p role="alert">This review may already be on the host. Check the discussion before starting a new review.</p> : null}
      {denied ? <p role="alert">Reviews aren’t available for this pull request.</p> : null}
      {stale ? <p role="alert">This pull request changed. Review the updated diff and checks before submitting again.</p> : null}
      {denied || incomplete ? null : stale && head && head !== stale ? (
        <NativeButton size="sm" onClick={() => setStale(undefined)}>I reviewed {head.slice(0, 8)}</NativeButton>
      ) : (!head || !!stale) && !detail.refreshing && detail.status !== "loading" ? (
        <p role="alert">Current commit unavailable. {projectId ? <NativeButton size="sm" onClick={() => void detail.reloadNow()}>Refresh review</NativeButton> : null}</p>
      ) : null}
      {choices.length > 0 && <Field label="Review">
        {(field) => (
          <NativeSelect
            {...field}
            data-dialog-focus
            disabled={incomplete}
            value={event}
            options={[
              ...(!choices.some((one) => one.value === event) ? [{ value: event, label: "Choose another review", disabled: true }] : []),
              ...choices,
            ]}
            onChange={setEvent}
          />
        )}
      </Field>}
      <Field label="Note">{(field) => <textarea {...field} rows={3} readOnly={denied || incomplete} value={note} onChange={(change) => setNote(change.target.value)} />}</Field>
      <p className="field-hint">Reviews pull request #{pull.number} in {pull.name} only.</p>
    </ActionDialog>
  );
}

const MERGE_METHODS = [
  { value: "squash", label: "Squash and merge" },
  { value: "merge", label: "Create a merge commit" },
  { value: "rebase", label: "Rebase and merge" },
] as const;

type MergeDetail = PullRequestDetail & { merge_methods?: readonly string[] };

function isHeadChangeFailure(err: unknown): boolean {
  return err instanceof ApiFailure && (err.code === "pull_head_changed" || err.code === "conflict");
}

function supportedMergeMethods(detail: MergeDetail | null | undefined) {
  if (!detail || !allowsPullAction(detail, "merge")) return [];
  if (Array.isArray(detail.merge_methods)) {
    const allowed = new Set(detail.merge_methods);
    return MERGE_METHODS.filter((option) => allowed.has(option.value));
  }
  return [...MERGE_METHODS];
}

/**
 * Merges the repository's pull request now. The credit lines follow the account setting (no `remove_agent_credits` is sent):
 * the project's own merge dialog is where that choice is made per merge.
 * Bound to the opened PR snapshot and live `head_sha` so any change in target PR, state, repository, or head prevents
 * merging an unreviewed revision.
 */
export function RepoMergeDialog({ pull, current, fallbackFocus, onClose, onDone }: {
  pull: RepoMergeSnapshot;
  current: RepoMergeSnapshot | null;
  fallbackFocus?: () => HTMLElement | null;
  onClose(): void;
  onDone(): void;
}) {
  const projectId = pull.projectId;
  const detailRepoId = "detailRepoId" in pull ? pull.detailRepoId : pull.repoId;
  const [method, setMethod] = useState("squash");
  const [deleteBranch, setDeleteBranch] = useState(false);
  const [latchedNotice, setLatchedNotice] = useState<string | null>(null);
  const [failedAfterDrift, setFailedAfterDrift] = useState(false);
  const [submitting, setSubmitting] = useState(false);
  const [reviewedHead, setReviewedHead] = useState<string | null>(() => pull.headSha);
  const [headStale, setHeadStale] = useState(false);
  const [headError, setHeadError] = useState<string | null>(null);
  const matches = sameRepoMergeTarget(pull, current);
  const detail = useAsync(
    JSON.stringify(["repo-merge", projectId, detailRepoId, pull.number]),
    (signal) => pullsApi.detail(projectId!, pull.number, signal, undefined, true, detailRepoId),
    { enabled: Boolean(projectId) && latchedNotice === null, fresh: true },
  );
  const detailData = detail.status === "ready" ? (detail.data as MergeDetail) : null;
  const liveHead = detailData?.head_sha || null;
  const detailPull = detailData?.pull;
  const detailTargetError = detailData
    ? (detailPull?.number != null && Number(detailPull.number) !== pull.number
      ? `Pull request #${pull.number} changed to #${Number(detailPull.number)}. Cancel and open Merge again to review #${Number(detailPull.number)}.`
      : detailPull?.state && detailPull.state !== "open"
        ? `Pull request #${pull.number} is ${plain(detailPull.state)}. It can no longer be merged.`
        : null)
    : null;
  const invalidated = latchedNotice !== null || (!submitting && (!matches || detailTargetError !== null));
  const notice = latchedNotice ?? (submitting ? null : !matches ? mergeMismatchReason(pull, current) : detailTargetError);
  const effectiveReviewedHead = reviewedHead ?? (!headStale ? liveHead : null);
  const headMoved = Boolean(reviewedHead && liveHead && liveHead !== reviewedHead);
  const canMerge = detailData !== null && allowsPullAction(detailData, "merge");
  const supportedMethods = supportedMergeMethods(detailData);
  const activeMethod = supportedMethods.some((option) => option.value === method)
    ? method
    : (supportedMethods[0]?.value ?? "");
  const canDeleteBranch = detailData ? allowsPullAction(detailData, "delete_after_merge") : true;
  const readyToMerge = !invalidated
    && !detail.refreshing
    && detail.status === "ready"
    && Boolean(effectiveReviewedHead)
    && !headMoved
    && !headStale
    && canMerge
    && activeMethod !== "";

  const currentRef = useRef(current);
  const invalidatedRef = useRef(invalidated);
  const submittingRef = useRef(submitting);
  const mountedRef = useRef(true);
  const handledFailureRef = useRef(false);
  const reviewedHeadRef = useRef(effectiveReviewedHead);
  const liveHeadRef = useRef(liveHead);
  const headStaleRef = useRef(headStale || headMoved);
  const activeMethodRef = useRef(activeMethod);
  const canDeleteBranchRef = useRef(canDeleteBranch);
  const latchInvalid = (reason: string) => { setLatchedNotice(reason); setDeleteBranch(false); setMethod("squash"); };
  useEffect(() => {
    mountedRef.current = true;
    return () => { mountedRef.current = false; };
  }, []);
  useLayoutEffect(() => {
    currentRef.current = current;
    invalidatedRef.current = invalidated;
    submittingRef.current = submitting;
    reviewedHeadRef.current = effectiveReviewedHead;
    liveHeadRef.current = liveHead;
    headStaleRef.current = headStale || headMoved;
    activeMethodRef.current = activeMethod;
    canDeleteBranchRef.current = canDeleteBranch;
  }, [current, invalidated, submitting, effectiveReviewedHead, liveHead, headStale, headMoved, activeMethod, canDeleteBranch]);
  useEffect(() => {
    if (!submitting && latchedNotice === null) {
      if (!matches) latchInvalid(mergeMismatchReason(pull, current));
      else if (detailTargetError !== null) latchInvalid(detailTargetError);
    }
  }, [submitting, matches, detailTargetError, latchedNotice, pull, current]);
  useEffect(() => {
    if (reviewedHead === null && liveHead && !headStale) {
      setReviewedHead(liveHead);
    }
  }, [reviewedHead, liveHead, headStale]);
  useEffect(() => {
    if (headMoved) setDeleteBranch(false);
  }, [headMoved]);

  const methodOptions = detailData ? (supportedMethods.length > 0 ? supportedMethods : MERGE_METHODS) : MERGE_METHODS;
  const methodDisabled = invalidated || (detailData !== null && supportedMethods.length === 0);
  const deleteDisabled = invalidated || !canDeleteBranch;
  return (
    <ActionDialog
      title={`Merge pull request #${pull.number} in ${pull.name}`}
      confirmLabel="Merge"
      disabled={!readyToMerge}
      cancelFocus={invalidated}
      fallbackFocus={fallbackFocus}
      onFailure={(err) => {
        if (err === TARGET_INVALIDATED) return true;
        const handled = handledFailureRef.current;
        handledFailureRef.current = false;
        return handled;
      }}
      onClose={onClose}
      onConfirm={async () => {
        handledFailureRef.current = false;
        if (submittingRef.current || invalidatedRef.current || !sameRepoMergeTarget(pull, currentRef.current)) {
          latchInvalid(mergeMismatchReason(pull, currentRef.current));
          handledFailureRef.current = true;
          throw TARGET_INVALIDATED;
        }
        const expectedHead = reviewedHeadRef.current;
        if (headStaleRef.current || !expectedHead || liveHeadRef.current !== expectedHead || !activeMethodRef.current) {
          setHeadStale(true);
          handledFailureRef.current = true;
          throw TARGET_INVALIDATED;
        }
        reviewedHeadRef.current = expectedHead;
        setReviewedHead((prev) => prev ?? expectedHead);
        submittingRef.current = true;
        setSubmitting(true);
        setFailedAfterDrift(false);
        try {
          await pullsApi.threadMerge(pull.threadId, pull.number, {
            method: activeMethodRef.current,
            auto: false,
            delete_branch: canDeleteBranchRef.current && deleteBranch,
            strip_credits: false,
            expected_head: expectedHead,
          }, pull.repoId);
          if (mountedRef.current) onDone();
        } catch (failure) {
          if (mountedRef.current) {
            if (!sameRepoMergeTarget(pull, currentRef.current)) {
              setFailedAfterDrift(true);
              latchInvalid(mergeMismatchReason(pull, currentRef.current));
            } else if (isHeadChangeFailure(failure)) {
              handledFailureRef.current = true;
              setHeadStale(true);
              setHeadError(toFailure(failure).message);
              setDeleteBranch(false);
              void detail.reloadNow();
            }
          }
          throw failure;
        } finally {
          submittingRef.current = false;
          if (mountedRef.current) setSubmitting(false);
        }
      }}
    >
      {notice ? (
        <p className="field-error" role={failedAfterDrift ? "status" : "alert"}>{notice}</p>
      ) : !projectId ? (
        <p className="field-error" role="alert">Current commit unavailable.</p>
      ) : detail.status === "error" ? (
        <p className="field-error" role="alert">
          {detail.error.message}{" "}
          <NativeButton size="sm" onClick={() => void detail.reloadNow()}>Retry</NativeButton>
        </p>
      ) : detail.status === "loading" || detail.refreshing ? (
        <p className="field-hint" role="status">Loading pull request details…</p>
      ) : !liveHead ? (
        <p className="field-error" role="alert">
          Current commit unavailable.{" "}
          <NativeButton size="sm" onClick={() => void detail.reloadNow()}>Refresh pull request</NativeButton>
        </p>
      ) : headMoved || headStale ? (
        <p className="field-error" role="alert">
          {headMoved
            ? `This pull request updated to commit ${liveHead.slice(0, 8)} (reviewed ${reviewedHead?.slice(0, 8)}). Review the updated changes before merging.`
            : `${headError ?? "This pull request changed."} Refresh to verify the latest commit before merging.`}{" "}
          {headMoved ? (
            <NativeButton size="sm" onClick={() => { setReviewedHead(liveHead); setHeadStale(false); setHeadError(null); }}>
              Confirm {liveHead.slice(0, 8)}
            </NativeButton>
          ) : (
            <NativeButton size="sm" onClick={() => void detail.reloadNow()}>Refresh pull request</NativeButton>
          )}
        </p>
      ) : !canMerge || supportedMethods.length === 0 ? (
        <p className="field-error" role="alert">Merging isn’t available for this pull request.</p>
      ) : null}
      <Field label="Merge method">
        {(field) => (
          <NativeSelect
            {...field}
            data-dialog-focus={!invalidated || undefined}
            disabled={methodDisabled}
            value={invalidated ? "squash" : (activeMethod || method)}
            options={[...methodOptions]}
            onChange={(next) => { if (!methodDisabled) setMethod(next); }}
          />
        )}
      </Field>
      <label className="check">
        <input type="checkbox" disabled={deleteDisabled} checked={!deleteDisabled && deleteBranch} onChange={(change) => { if (!deleteDisabled) setDeleteBranch(change.target.checked); }} />
        <span>Delete the branch</span>
      </label>
      <p className="field-hint">
        Merges {effectiveReviewedHead ? `commit ${effectiveReviewedHead.slice(0, 8)} ` : ""}now, in {pull.name} only. Credit lines follow your account setting.
      </p>
    </ActionDialog>
  );
}
