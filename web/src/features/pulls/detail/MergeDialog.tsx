import { ProviderNotice } from "./ProviderNotice";
import { mergeGate } from "../model/pullModel";
import { allows, hostName, PullHost } from "./pullHost";
import { RefreshCw, TriangleAlert } from "lucide-react";
import { useEffect, useLayoutEffect, useRef, useState } from "react";
import { pullsApi, pullsIn } from "../api";
import { PullRepoScope, repoPart, usePullRepo } from "./pullRepo";
import type { PullRequestDetail } from "../../../api/types";
import { toFailure, useAsync } from "../../../lib/useAsync";
import { ForgeIdentityBanner } from "../../../product/ui/forge-identity/ForgeIdentityBanner";
import { Button, Field } from "../../../ui/controls";
import { Dialog } from "../../../ui/Dialog";
import { NativeSelect } from "../../../ui/native";
import { rememberDeleteBranch, resetMergeOptions, useMergeOptions } from "../model/mergeOptions";
import { startMergeMethod, useMergeMethodSetting } from "../model/mergeMethod";

const METHOD_WORDS: Record<string, string> = { squash: "Squash and merge", merge: "Create a merge commit", rebase: "Rebase and merge" };

export function MergeDialog({
  projectId,
  detail,
  onClose,
  onMerged,
  onStale,
  initialMethod,
  fixedMethod,
  fallbackFocus,
}: {
  projectId: string;
  detail: PullRequestDetail;
  onClose(): void;
  onMerged(): void;
  /** The pull request moved on after it was read: the page reads it again. */
  onStale(): void;
  /** The method the merge menu chose, or the project's configured one when it has not been chosen. */
  initialMethod: string;
  /** On the page the merge menu has chosen the method, so the dialog only says which. */
  fixedMethod?: boolean;
  fallbackFocus?: () => HTMLElement | null;
}) {
  const { number } = detail.pull;
  const repoId = usePullRepo();
  const [initialOpener] = useState<HTMLElement | null>(() =>
    fallbackFocus?.() ?? (typeof document !== "undefined" && document.activeElement instanceof HTMLElement ? document.activeElement : null));
  const [method, setMethod] = useState(initialMethod);
  // The merge menu offers the same two options: they are one state, for this pull request.
  const { auto: savedAuto, setAuto, deleteBranch: savedDelete, setDeleteBranch } = useMergeOptions(projectId, number, repoId);
  const auto = allows(detail, "auto_merge") && savedAuto;
  const deleteBranch = allows(detail, "delete_after_merge") && savedDelete;
  const canMerge = allows(detail, "merge");
  const refusal = detail.forge === "forgejo" && detail.mergeable !== "mergeable"
    ? mergeGate(detail.pull, detail.mergeable, { offline: false, auto, forge: hostName(detail) }).hint : null;
  // The switch starts from the account setting (unknown shows as off) and, once the person sets it, that choice wins for this merge.
  const credits = useAsync(`pull-credits:${projectId}`, (signal) => pullsApi.creditsSetting(projectId, signal));
  const [chosen, setChosen] = useState<boolean | null>(null);
  const stripping = chosen ?? credits.data === true;
  const [body, setBody] = useState(detail.body);
  const [busy, setBusy] = useState(false);
  const [identityBlocked, setIdentityBlocked] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [stale, setStale] = useState(false);
  // The head the person was looking at when the dialog opened, whatever the page reads since.
  const [seenHead] = useState(detail.head_sha);
  const [opened] = useState(() => ({ projectId, repoId, number: detail.pull.number, head: detail.pull.head, base: detail.pull.base, url: detail.pull.url, title: detail.pull.title, draft: detail.pull.draft }));
  const targetChanged = opened.projectId !== projectId || opened.repoId !== repoId || opened.number !== detail.pull.number
    || opened.head !== detail.pull.head || opened.base !== detail.pull.base || opened.url !== detail.pull.url
    || opened.title !== detail.pull.title || opened.draft !== detail.pull.draft;
  const pullClosed = detail.pull.state !== undefined && detail.pull.state !== "open";
  const [latchedReason, setLatchedReason] = useState<string | null>(null);
  const driftReason = targetChanged
    ? `Pull request #${opened.number} is no longer the active target. Cancel and open Merge again to confirm.`
    : pullClosed ? `Pull request #${opened.number} is ${detail.pull.state}. It can no longer be merged.` : null;
  const invalidNotice = latchedReason ?? (busy ? null : driftReason);
  const invalidated = !busy && invalidNotice !== null;
  const runningRef = useRef(false);
  const mountedRef = useRef(true);
  const invalidatedRef = useRef(invalidated);
  const driftRef = useRef(driftReason);
  const cancelRef = useRef<HTMLButtonElement>(null);
  useEffect(() => { mountedRef.current = true; return () => { mountedRef.current = false; }; }, []);
  useLayoutEffect(() => { invalidatedRef.current = invalidated; driftRef.current = driftReason; }, [invalidated, driftReason]);
  useLayoutEffect(() => { if (invalidated) cancelRef.current?.focus(); }, [invalidated]);
  useEffect(() => {
    if (!busy && driftReason !== null && latchedReason === null) { setLatchedReason(driftReason); resetMergeOptions(); }
  }, [busy, driftReason, latchedReason]);
  const merge = async () => {
    if (runningRef.current || invalidatedRef.current) return;
    runningRef.current = true;
    setBusy(true);
    setError(null);
    try {
      await pullsIn(opened.repoId).merge(opened.projectId, opened.number, {
        method,
        auto,
        delete_branch: deleteBranch,
        strip_credits: false,
        // The resolved switch value always goes, and wins over the account setting at the service. Left out only when the setting
        // could not be read and the person never touched the switch, so an unknown setting is not overridden with a guess.
        ...(chosen !== null || credits.data != null ? { remove_agent_credits: stripping } : {}),
        ...(method === "rebase" ? {} : { body }),
        // The commit the person saw, so a push since then is refused rather than merged unseen.
        ...(seenHead ? { expected_head: seenHead } : {}),
      });
      if (!mountedRef.current) return;
      rememberDeleteBranch(opened.projectId, deleteBranch);
      onMerged();
      onClose();
    } catch (failure) {
      if (!mountedRef.current) return;
      const known = toFailure(failure);
      if (known.code === "pull_head_changed") setStale(true);
      else setError(known.message);
      if (driftRef.current !== null && latchedReason === null) {
        setLatchedReason(driftRef.current);
        resetMergeOptions();
      }
      runningRef.current = false;
      setBusy(false);
    }
  };
  const dialogFallback = () => fallbackFocus?.() ?? initialOpener;
  if (invalidated) {
    return (
      <Dialog
        key="invalidated"
        title="Merge pull request"
        onClose={onClose}
        fallbackFocus={dialogFallback}
        footer={<Button ref={cancelRef} data-dialog-focus onClick={onClose}>Cancel</Button>}
      >
        <div className="pulls-banner merge-stale" role="alert">
          <TriangleAlert size={14} aria-hidden />
          <span className="pulls-banner-body">
            <b>Merge confirmation invalidated</b>
            <br />
            <span className="merge-stale-line">{error ? `${error} ${invalidNotice}` : invalidNotice}</span>
          </span>
        </div>
      </Dialog>
    );
  }
  if (!canMerge || refusal) {
    return (
      <Dialog title="Merge pull request" onClose={onClose} fallbackFocus={dialogFallback} footer={<Button onClick={onClose}>Cancel</Button>}>
        <PullHost.Provider value={detail}>
          <ProviderNotice message={refusal ?? "Open the pull request to merge on the host."} />
        </PullHost.Provider>
      </Dialog>
    );
  }
  if (stale) {
    return (
      // A key, so the dialog opens afresh and focus lands on Reload.
      <Dialog
        key="stale"
        title="Merge pull request"
        onClose={onClose}
        fallbackFocus={dialogFallback}
        footer={
          <>
            <Button onClick={onClose}>Cancel</Button>
            <Button
              data-dialog-focus
              tone="primary"
              icon={<RefreshCw size={14} aria-hidden />}
              onClick={() => {
                onStale();
                onClose();
              }}
            >
              Reload
            </Button>
          </>
        }
      >
        <div className="pulls-banner merge-stale" role="alert">
          <TriangleAlert size={14} aria-hidden />
          <span className="pulls-banner-body">
            <b>This pull request changed</b>
            <br />
            <span className="merge-stale-line">A new commit was added after you opened this page. Review it again before merging.</span>
          </span>
        </div>
      </Dialog>
    );
  }
  return (
    <Dialog
      title="Merge pull request"
      onClose={onClose}
      busy={busy}
      fallbackFocus={dialogFallback}
      footer={
        <>
          <Button data-dialog-focus onClick={onClose} disabled={busy}>
            Cancel
          </Button>
          <Button tone="primary" busy={busy} disabled={identityBlocked} onClick={() => void merge()}>
            {auto ? "Enable auto-merge" : "Merge"}
          </Button>
        </>
      }
    >
      <ForgeIdentityBanner
        projectId={projectId}
        repoId={repoId}
        onBlockedChange={setIdentityBlocked}
        onManageAccounts={onClose}
      />
      <p className="field-hint">
        {METHOD_WORDS[method] ?? "Squash and merge"} #{number} into {detail.pull.base}.
      </p>
      {fixedMethod ? null : (
        <Field label="Merge method">
          {(props) => (
            <NativeSelect
              {...props}
              value={method}
              options={[
                { value: "squash", label: "Squash and merge" },
                { value: "merge", label: "Create a merge commit" },
                { value: "rebase", label: "Rebase and merge" },
              ]}
              onChange={setMethod}
            />
          )}
        </Field>
      )}
      {method === "rebase" ? null : (
        <Field label="Commit message">
          {(props) => <textarea {...props} rows={4} value={body} onChange={(event) => setBody(event.target.value)} />}
        </Field>
      )}
      {allows(detail, "auto_merge") ? <label className="check">
        <input type="checkbox" checked={auto} onChange={(event) => setAuto(event.target.checked)} />
        <span>Merge when checks pass</span>
      </label> : null}
      {allows(detail, "delete_after_merge") ? <label className="check">
        <input type="checkbox" checked={deleteBranch} onChange={(event) => setDeleteBranch(event.target.checked)} />
        <span>Delete the branch</span>
      </label> : null}
      <label className="check">
        <input type="checkbox" role="switch" aria-describedby="merge-strip-hint" checked={stripping} onChange={(event) => setChosen(event.target.checked)} />
        <span>Remove agent credits</span>
      </label>
      <p id="merge-strip-hint" className="field-hint">
        {chosen === null ? "Follows your account setting." : ""}
        {chosen === null && credits.data == null ? "" : `${chosen === null ? " " : ""}Credit lines ${stripping ? "are stripped from" : "stay in"} this merge.`}
      </p>
      {error ? (
        <p className="field-error" role="alert">
          {error}
        </p>
      ) : null}
    </Dialog>
  );
}

/** The same dialog from a list row: it reads the pull request first, for its message, and the project's merge method. */
export function RowMergeDialog({ projectId, repoId, number, onClose, onMerged, onStale }: { projectId: string; repoId?: string; number: number; onClose(): void; onMerged(): void; onStale(): void }) {
  const [initialOpener] = useState<HTMLElement | null>(() =>
    typeof document !== "undefined" && document.activeElement instanceof HTMLElement ? document.activeElement : null);
  const [opened] = useState(() => ({ projectId, repoId, number }));
  const [latchedMismatch, setLatchedMismatch] = useState(false);
  const propMismatch = latchedMismatch || opened.projectId !== projectId || opened.repoId !== repoId || opened.number !== number;
  const detail = useAsync(`pull-merge:${opened.projectId}${repoPart(opened.repoId)}:${opened.number}`, (signal) => pullsIn(opened.repoId).detail(opened.projectId, opened.number, signal), { enabled: !propMismatch });
  const targetChanged = propMismatch || (detail.data != null && detail.data.pull.number !== opened.number);
  const cancelRef = useRef<HTMLButtonElement>(null);
  useLayoutEffect(() => { if (targetChanged) cancelRef.current?.focus(); }, [targetChanged]);
  useEffect(() => { if (targetChanged && !latchedMismatch) { setLatchedMismatch(true); resetMergeOptions(); } }, [targetChanged, latchedMismatch]);
  const mergeSetting = useMergeMethodSetting(opened.projectId);
  if (targetChanged) {
    return (
      <Dialog title="Merge pull request" onClose={onClose} fallbackFocus={() => initialOpener} footer={<Button ref={cancelRef} data-dialog-focus onClick={onClose}>Cancel</Button>}>
        <p className="field-error" role="alert">Pull request #{opened.number} is no longer the active target. Cancel and open Merge again to confirm.</p>
      </Dialog>
    );
  }
  // The method is part of the form, so the dialog opens once it is known; a failed read leaves the fallback.
  if (detail.data && mergeSetting.status !== "loading") {
    return (
      <PullRepoScope repoId={opened.repoId}>
        <MergeDialog projectId={opened.projectId} detail={detail.data} initialMethod={startMergeMethod(mergeSetting.data)} fallbackFocus={() => initialOpener} onClose={onClose} onMerged={onMerged} onStale={onStale} />
      </PullRepoScope>
    );
  }
  return (
    <Dialog
      title="Merge pull request"
      onClose={onClose}
      fallbackFocus={() => initialOpener}
      footer={
        <>
          <Button ref={cancelRef} data-dialog-focus onClick={onClose}>
            Cancel
          </Button>
          {detail.status === "error" ? (
            <Button tone="primary" onClick={() => void detail.reload()}>
              Try again
            </Button>
          ) : null}
        </>
      }
    >
      {detail.status === "error" ? (
        <p className="field-error" role="alert">
          Couldn{"\u2019"}t load details.
        </p>
      ) : (
        <p className="field-hint" role="status">
          Loading {"\u2026"}
        </p>
      )}
    </Dialog>
  );
}
