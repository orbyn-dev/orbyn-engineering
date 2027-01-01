import { useLayoutEffect, useRef, useState } from "react";
import type { PublishProject, Thread } from "../../../api/types";
import { toFailure } from "../../../lib/useAsync";
import type { PublishSource } from "../../../product/git/publishEligibility";
import { useUi } from "../../../product/state/ui";
import { useWorkspace } from "../../../product/state/workspace";
import { Button, Field } from "../../../ui/controls";
import { Dialog } from "../../../ui/Dialog";
import { NativeSelect } from "../../../ui/native";
import { plain, usePublishDestination } from "../../repos";
import { api, publicationHosts } from "../api";

const HOSTS = { github: "GitHub", gitlab: "GitLab", azure: "Azure DevOps", forgejo: "Forgejo" };

export function PublishDialog({ thread, source, onClose }: { thread: Thread; source?: PublishSource; onClose(): void }) {
  const project = useWorkspace((state) => state.projects.data?.find((entry) => entry.id === thread.project_id));
  const managedBranch = useWorkspace(
    (state) => state.managed.data?.targets.find((entry) => entry.project_id === thread.project_id)?.branch ?? null,
  );
  const [forge, setForge] = useState<keyof typeof HOSTS>("github");
  const [busy, setBusy] = useState(false);
  const sending = useRef(false);
  const [error, setError] = useState<string | null>(null);
  const pushToast = useUi((state) => state.pushToast);

  // Retire the dialog if the thread or project target changes before submission.
  const targetIdentity = JSON.stringify([thread.id ?? null, thread.project_id]);
  const [openedIdentity] = useState(targetIdentity);
  const retired = targetIdentity !== openedIdentity;
  useLayoutEffect(() => {
    if (retired && !busy) onClose();
  }, [retired, busy, onClose]);

  const sourceName = plain(source?.name ?? project?.name ?? thread.project_id);
  const isSeparateCheckout = Boolean(thread.worktree) || Boolean(source?.multiRepo);
  const sourcePath = source?.path ?? project?.path ?? (!isSeparateCheckout ? (thread.cwd ?? null) : null);
  const threadBranch = source?.threadBranch ?? thread.worktree?.branch ?? null;
  const rootBranch = source?.rootBranch ?? managedBranch ?? (!isSeparateCheckout ? threadBranch : null);
  const branchDiffers = Boolean(threadBranch && rootBranch && plain(threadBranch) !== plain(rootBranch));
  const worktreeNote = branchDiffers
    ? <>Publishes the project root checkout on <span className="mono">{plain(rootBranch!)}</span>, not this thread&apos;s worktree on <span className="mono">{plain(threadBranch!)}</span>.</>
    : isSeparateCheckout && rootBranch && !threadBranch
      ? <>Publishes the project root checkout on <span className="mono">{plain(rootBranch)}</span>, not this thread&apos;s worktree.</>
      : isSeparateCheckout && !rootBranch
        ? <>Publishes the project root checkout{threadBranch ? <> (thread worktree is on <span className="mono">{plain(threadBranch)}</span>)</> : null}.</>
        : null;

  const destination = usePublishDestination(forge, publicationHosts, source?.name ?? project?.name ?? "", busy, () => setError(null));
  const valid = forge === "azure" || forge === "forgejo" ? !!destination.target : !!destination.name;
  const publish = async () => {
    if (!valid || sending.current || retired) return;
    sending.current = true;
    setBusy(true);
    setError(null);
    try {
      const target: PublishProject = destination.target ?? {
        name: destination.name, private: destination.isPrivate, ...(forge === "github" ? {} : { forge }),
      };
      await api.publishProject(thread.project_id, target);
      pushToast("Published");
      onClose();
    } catch (failure) {
      setError(toFailure(failure).message);
    } finally {
      setBusy(false);
      sending.current = false;
    }
  };
  return (
    <Dialog title="Publish repository" onClose={onClose} busy={busy} footer={
      <>
        <Button onClick={onClose} disabled={busy}>Cancel</Button>
        <Button tone="primary" busy={busy} disabled={!valid || retired} onClick={() => void publish()}>Publish</Button>
      </>
    }>
      <div className="set-dlg-card" role="group" aria-label="Publish source">
        <div className="set-dlg-kv"><span>Project</span><b>{sourceName}</b></div>
        <div className="set-dlg-kv"><span>Folder</span><b className="mono">{sourcePath ? plain(sourcePath) : "Project root folder"}</b></div>
        {rootBranch || isSeparateCheckout ? (
          <div className="set-dlg-kv"><span>Branch</span><b className="mono">{rootBranch ? plain(rootBranch) : "Project root checkout"}</b></div>
        ) : null}
      </div>
      {worktreeNote ? <p className="field-hint" role="note">{worktreeNote}</p> : null}
      <Field label="Host" hint={destination.problem}>
        {(props) => (
          <NativeSelect
            {...props}
            value={forge}
            disabled={busy}
            options={Object.entries(HOSTS).map(([value, label]) => ({ value, label }))}
            onChange={(value) => {
              setForge(value as keyof typeof HOSTS);
              destination.reset();
            }}
          />
        )}
      </Field>
      {destination.fields}
      {error ? <p className="field-error" role="alert">{error}</p> : null}
    </Dialog>
  );
}
