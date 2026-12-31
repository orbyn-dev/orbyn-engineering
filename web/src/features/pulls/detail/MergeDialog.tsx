import { ProviderNotice } from "./ProviderNotice";
import { mergeGate } from "../model/pullModel";
import { allows, hostName, PullHost } from "./pullHost";
import { RefreshCw, TriangleAlert } from "lucide-react";
import { useState } from "react";
import { pullsApi, pullsIn } from "../api";
import { PullRepoScope, repoPart, usePullRepo } from "./pullRepo";
import type { PullRequestDetail } from "../../../api/types";
import { toFailure, useAsync } from "../../../lib/useAsync";
import { ForgeIdentityBanner } from "../../../product/ui/forge-identity/ForgeIdentityBanner";
import { Button, Field } from "../../../ui/controls";
import { Dialog } from "../../../ui/Dialog";
import { NativeSelect } from "../../../ui/native";
import { rememberDeleteBranch, useMergeOptions } from "../model/mergeOptions";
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
}) {
  const { number } = detail.pull;
  const repoId = usePullRepo(), api = pullsIn(repoId);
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
  const merge = async () => {
    setBusy(true);
    setError(null);
    try {
      await api.merge(projectId, number, {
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
      rememberDeleteBranch(projectId, deleteBranch);
      onMerged();
      onClose();
    } catch (failure) {
      const known = toFailure(failure);
      if (known.code === "pull_head_changed") setStale(true);
      else setError(known.message);
      setBusy(false);
    }
  };
  if (!canMerge || refusal) {
    return (
      <Dialog title="Merge pull request" onClose={onClose} footer={<Button onClick={onClose}>Cancel</Button>}>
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
  const detail = useAsync(`pull-merge:${projectId}${repoPart(repoId)}:${number}`, (signal) => pullsIn(repoId).detail(projectId, number, signal));
  const mergeSetting = useMergeMethodSetting(projectId);
  // The method is part of the form, so the dialog opens once it is known; a failed read leaves the fallback.
  if (detail.data && mergeSetting.status !== "loading") {
    return (
      <PullRepoScope repoId={repoId}>
        <MergeDialog projectId={projectId} detail={detail.data} initialMethod={startMergeMethod(mergeSetting.data)} onClose={onClose} onMerged={onMerged} onStale={onStale} />
      </PullRepoScope>
    );
  }
  return (
    <Dialog
      title="Merge pull request"
      onClose={onClose}
      footer={
        <>
          <Button data-dialog-focus onClick={onClose}>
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
