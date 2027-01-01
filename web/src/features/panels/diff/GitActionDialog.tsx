import { Check, X } from "lucide-react";
import { useCallback, useEffect, useLayoutEffect, useRef, useState } from "react";
import { api } from "../api";
import type { GitActionResult, GitPhase, Thread } from "../../../api/types";
import { toFailure, useAsync } from "../../../lib/useAsync";
import { useThreadLogs } from "../../../product/state/threadLogs";
import { useWorkspace } from "../../../product/state/workspace";
import { ForgeIdentityBanner } from "../../../product/ui/forge-identity/ForgeIdentityBanner";
import { Button, Field } from "../../../ui/controls";
import { Dialog } from "../../../ui/Dialog";
import { NativeSelect } from "../../../ui/native";
import type { Plan } from "../../../product/git/plans";
/** False when the checkout can't answer Git questions, where the header menu hides too. */
export function useGitAvailable(threadId: string): boolean {
  const branches = useAsync(`git-branches:${threadId}`, (signal) => api.branches(threadId, signal));
  return branches.status !== "error";
}

const PHASE_NAMES: Record<string, string> = { commit: "Commit", push: "Push", pull_request: "Pull request" };

function Phase({ phase }: { phase: GitPhase }) {
  return (
    <li>
      {phase.ok ? (
        <Check size={14} className="tone-success" role="img" aria-label="Done" />
      ) : (
        <X size={14} className="tone-danger" role="img" aria-label="Failed" />
      )}
      <span>{PHASE_NAMES[phase.name] ?? phase.name}</span>
      {phase.url ? (
        <a href={phase.url} target="_blank" rel="noreferrer">
          {phase.url}
        </a>
      ) : phase.message ? (
        <small>{phase.message}</small>
      ) : null}
    </li>
  );
}

/** `repo` names the repository a multi-repository thread acts on: `id` is the thread wire `repo_id` (`undefined` for position 0), and `repoId` is its logical `repo_id` for project-scoped identity checks. Left out for any ordinary thread. */
export function GitActionDialog({ thread, plan, repo, checkoutBranch, initialTitle = "", onClose }: { thread: Thread; plan: Plan; checkoutBranch?: string | null; repo?: { id: string | undefined; repoId?: string; name: string }; /** The pull request title the field starts with, when the page that opened the dialog already drafted one. */ initialTitle?: string; onClose(): void }) {
  const [message, setMessage] = useState("");
  const [title, setTitle] = useState(initialTitle);
  const [body, setBody] = useState("");
  const [base, setBase] = useState("");
  const [busy, setBusy] = useState(false);
  const needsRemoteWrite = plan.push || plan.pull;
  // Project-scoped forge identity treats omitted `repo_id` as `thread.project_id`, whereas position-0 in `[A, B, P]` is `A`.
  const identityRepoId = repo?.repoId && repo.repoId !== thread.project_id ? repo.repoId : repo?.id;
  const identityTarget = JSON.stringify([thread.project_id ?? null, identityRepoId ?? null]);
  // Fail closed for remote writes until ForgeIdentityBanner verifies the active (project, repo).
  const [identityGuard, setIdentityGuard] = useState<{ target: string; blocked: boolean }>(() => ({
    target: identityTarget,
    blocked: true,
  }));
  const identityBlocked =
    needsRemoteWrite &&
    Boolean(thread.project_id) &&
    (identityGuard.target !== identityTarget || identityGuard.blocked);
  const handleBlockedChange = useCallback(
    (blocked: boolean) => {
      setIdentityGuard({ target: identityTarget, blocked });
    },
    [identityTarget],
  );
  const [error, setError] = useState<string | null>(null);
  const [result, setResult] = useState<GitActionResult | null>(null);
  // A refresh can change the checkout under an open draft. Retire that
  // draft, but keep a submitted action's result visible through its refresh.
  const target = JSON.stringify([thread.id, thread.project_id, thread.cwd, thread.worktree?.path, repo?.id, repo?.repoId]);
  const [openedTarget] = useState(target);
  const branch = useRef(checkoutBranch);
  const retired = useRef(false);
  useLayoutEffect(() => {
    if (!branch.current && checkoutBranch) branch.current = checkoutBranch;
    if (target !== openedTarget || (checkoutBranch && branch.current !== checkoutBranch)) retired.current = true;
    if (retired.current && !busy && !result) onClose();
  }, [target, openedTarget, checkoutBranch, busy, result, onClose]);
  const closeButton = useRef<HTMLButtonElement>(null);
  useEffect(() => {
    if (!result) return;
    const close = closeButton.current;
    if (!close) return;
    const dialog = close.closest("dialog");
    const active = document.activeElement;
    if (active && active !== document.body && active !== document.documentElement && (!dialog || !dialog.contains(active))) {
      return;
    }
    close.focus();
  }, [result]);
  const branches = useAsync(
    `git-bases:${thread.id}${repo?.id === undefined ? "" : `:${repo.id}`}`,
    (signal) => (repo?.id === undefined ? api.branches(thread.id, signal) : api.branches(thread.id, signal, repo.id)),
    { enabled: plan.pull && !result },
  );
  const bases = (branches.data ?? []).filter((branch) => !branch.remote && !branch.current);
  const run = async () => {
    if (busy || identityBlocked) return;
    setBusy(true);
    setError(null);
    try {
      const done = await api.gitAction(thread.id, {
        ...(plan.commit ? { commit_message: message } : {}),
        push: plan.push,
        ...(plan.pull ? { pull_request: { title, body, ...(base ? { base } : {}) } } : {}),
        ...(repo?.id === undefined ? {} : { repo_id: repo.id }),
      });
      setResult(done);
      useThreadLogs.getState().touchDiff(thread.id);
      void useWorkspace.getState().refreshThread(thread.id);
      // A commit or pull request moves the branch the projects list shows.
      void useWorkspace.getState().refreshManaged();
    } catch (failure) {
      setError(toFailure(failure).message);
    } finally {
      setBusy(false);
    }
  };
  if (result) {
    return (
      <Dialog title={plan.title} onClose={onClose} footer={<Button ref={closeButton} onClick={onClose}>Close</Button>}>
        {result.notice ? <p role="status" className="muted">{result.notice}</p> : null}
        <ul className="git-phases" aria-label="Result">
          {result.phases.map((phase) => (
            <Phase key={phase.name} phase={phase} />
          ))}
        </ul>
      </Dialog>
    );
  }
  return (
    <Dialog
      title={plan.title}
      onClose={onClose}
      busy={busy}
      footer={
        <>
          <Button onClick={onClose} disabled={busy}>
            Cancel
          </Button>
          <Button tone="primary" busy={busy} disabled={needsRemoteWrite && identityBlocked} onClick={() => void run()}>
            {plan.title}
          </Button>
        </>
      }
    >
      {needsRemoteWrite ? (
        <ForgeIdentityBanner
          projectId={thread.project_id}
          repoId={identityRepoId}
          onBlockedChange={handleBlockedChange}
          onManageAccounts={onClose}
        />
      ) : null}
      {repo ? <p className="field-hint">Acts on {repo.name} only.</p> : null}
      {plan.commit || plan.pull ? <p>Leave blank to auto-generate (uses engine usage; falls back to the thread title).</p> : null}
      {plan.commit ? (
        <Field label="Commit message">
          {(props) => <textarea {...props} rows={3} value={message} placeholder="Leave empty to auto-generate" autoFocus onChange={(event) => setMessage(event.target.value)} />}
        </Field>
      ) : null}
      {plan.pull ? (
        <>
          <Field label="Pull request title">
            {(props) => <input {...props} value={title} placeholder="Leave empty to auto-generate" onChange={(event) => setTitle(event.target.value)} />}
          </Field>
          <Field label="Description">
            {(props) => <textarea {...props} rows={4} value={body} placeholder="Leave empty to auto-generate" onChange={(event) => setBody(event.target.value)} />}
          </Field>
          <Field label="Base branch">
            {(props) => (
              <NativeSelect
                {...props}
                value={base}
                options={[
                  { value: "", label: "Repository default" },
                  ...bases.map((branch) => ({ value: branch.name, label: branch.name })),
                ]}
                onChange={setBase}
              />
            )}
          </Field>
        </>
      ) : null}
      {!plan.commit && !plan.pull ? <p>Pushes the current branch to origin.</p> : null}
      {error ? (
        <p className="field-error" role="alert">
          {error}
        </p>
      ) : null}
    </Dialog>
  );
}

export { PublishDialog } from "./PublishDialog";
