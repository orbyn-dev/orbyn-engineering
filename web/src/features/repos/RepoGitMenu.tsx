import { Ellipsis } from "lucide-react";
import { useEffect, useMemo, useRef, useState } from "react";
import { ApiFailure } from "../../api/client";
import { pullsApi } from "../../api/pulls";
import { toFailure } from "../../lib/useAsync";
import { useUi } from "../../product/state/ui";
import { useWorkspace } from "../../product/state/workspace";
import { Field } from "../../ui/controls";
import { ContextMenu, NativeButton, type ContextMenuItem } from "../../ui/native";
import { ActionDialog } from "./ActionDialog";
import { reposApi } from "./api";
import type { RepoRow, ThreadGitAction, ThreadRepo } from "./contract";
import { TrustDialog } from "./Dialogs";
import { plain } from "./model";
import { RepoMergeDialog, repoMergeKey, RepoReviewDialog, type RepoMergeSnapshot } from "./RepoPullDialogs";

type Open =
  | { kind: "commit" }
  | { kind: "pull_request" }
  | { kind: "review"; snapshot: RepoMergeSnapshot }
  | { kind: "merge"; snapshot: RepoMergeSnapshot };
const STATE_WORDS: Record<string, string> = { open: "Open", merged: "Merged", closed: "Closed" };

/**
 * The Git menu of ONE repository of a thread, on its group in the Changes list. Every item acts on this repository only: there is
 * no action that spans repositories, and no item removes a repository from a thread (that is the Repos popover). Each item sends the thread's
 * existing `git/action` route with this repository's `repo_id`, left out for the project's primary repository. The repository's own pull
 * request (`ThreadRepo.pull_request`: its open one with the highest number, else its latest) is named in the menu; while it is open the
 * menu offers Review and Merge on it, through the thread pull request routes with the same `repo_id`, and no second Create. A repository that is not trusted
 * runs nothing: its Git and pull request items are off and nothing is sent; one the service finds untrusted (`409 repo_untrusted`) opens the app's own
 * trust prompt. Push is one write per click (the ref refuses a second click before the first renders); the rest ask in a dialog the
 * person confirms, through the shared one-write dialog.
 */
export function RepoGitMenu({ threadId, repo, primary: explicitPrimary, onChanged }: { threadId: string; repo: ThreadRepo; primary?: boolean; onChanged(): void }) {
  const pushToast = useUi((state) => state.pushToast);
  const projectId = useWorkspace((state) => state.threads[threadId]?.project_id);
  const [menu, setMenu] = useState<{ x: number; y: number } | null>(null);
  const triggerRef = useRef<HTMLButtonElement>(null);
  const [open, setOpen] = useState<Open | null>(null);
  const [trust, setTrust] = useState<RepoRow | null>(null);
  const [text, setText] = useState("");
  const running = useRef(false);
  // One choice per opening: a second click on an item while the menu is closing is not a second choice.
  const picked = useRef(false);
  const name = plain(repo.name);
  // Only the thread's position-0 repository omits `repo_id` in `orbyn-core`; standalone callers default to `project_id`.
  const primary = explicitPrimary ?? (projectId !== undefined && repo.repo_id === projectId);
  /** `true` when the failure was one the person can act on here, and so is already answered. */
  const answered = async (failure: unknown): Promise<boolean> => {
    if (!(failure instanceof ApiFailure)) return false;
    if (failure.status === 404 && failure.code === "not_found") {
      pushToast(`${name} isn't one of this thread's repositories.`);
      return true;
    }
    if (failure.status === 409 && failure.code === "repo_untrusted") {
      const row = projectId ? (await reposApi().list(projectId).catch(() => null))?.repositories.find((one) => one.id === repo.repo_id) : undefined;
      if (row) setTrust(row);
      else pushToast(`${name} is not trusted. Trust it in the project's settings first.`);
      return true;
    }
    return false;
  };
  const run = async (action: ThreadGitAction) => {
    try {
      await reposApi().threadGit(threadId, primary ? null : repo.repo_id, action);
    } catch (failure) {
      // The dialog that asked closes: the trust prompt or the toast answers instead.
      if (await answered(failure)) { setOpen(null); return; }
      throw failure;
    }
    onChanged();
  };
  const quick = async (action: ThreadGitAction & { kind: "push" }) => {
    if (running.current || !repo.trusted) return;
    running.current = true;
    try {
      await run(action);
    } catch (failure) {
      pushToast(`Couldn't ${action.kind} ${name}. ${toFailure(failure).message}`);
    } finally {
      running.current = false;
    }
  };
  const pull = repo.pull_request ?? null;
  const detailRepoId = projectId !== undefined && repo.repo_id !== projectId ? repo.repo_id : undefined;
  const pullHeadSha = pull && "head_sha" in pull && typeof (pull as { head_sha?: unknown }).head_sha === "string"
    ? (pull as { head_sha: string }).head_sha
    : null;
  const currentSnapshot = useMemo<RepoMergeSnapshot | null>(() => pull ? {
    threadId, projectId, rawRepoId: repo.repo_id, repoId: primary ? undefined : repo.repo_id, detailRepoId, name, branch: repo.branch,
    number: Number(pull.number), state: pull.state, head: pull.head, base: pull.base, url: pull.url, title: pull.title, draft: pull.draft,
    headSha: pullHeadSha, trusted: repo.trusted,
  } : null, [threadId, projectId, repo.repo_id, primary, detailRepoId, name, repo.branch, pull, pullHeadSha, repo.trusted]);
  const isOpen = pull?.state === "open";
  const reviewMatches = open?.kind === "review" && currentSnapshot !== null && isOpen
    && currentSnapshot.number === open.snapshot.number && currentSnapshot.repoId === open.snapshot.repoId
    && currentSnapshot.detailRepoId === open.snapshot.detailRepoId
    && currentSnapshot.rawRepoId === open.snapshot.rawRepoId && currentSnapshot.threadId === open.snapshot.threadId
    && currentSnapshot.projectId === open.snapshot.projectId;
  useEffect(() => { if (open?.kind === "review" && !reviewMatches) setOpen(null); }, [open, reviewMatches]);
  /** A merge or review changes the pull request: the forge is asked again before the list reads the repository's state. */
  const pullDone = async () => {
    const repoId = open?.kind === "review" || open?.kind === "merge" ? open.snapshot.repoId : currentSnapshot?.repoId;
    await pullsApi.refreshLinked(threadId, repoId).catch(() => []);
    onChanged();
  };
  const once = (item: ContextMenuItem): ContextMenuItem => ({ ...item, onSelect: () => { if (picked.current) return; picked.current = true; item.onSelect(); } });
  const items: ContextMenuItem[] = [
    { id: "commit", label: "Commit…", disabled: !repo.trusted, onSelect: () => { setText(""); setOpen({ kind: "commit" }); } },
    { id: "push", label: "Push", disabled: !repo.trusted, onSelect: () => { void quick({ kind: "push" }); } },
    ...(pull ? [{ id: "pull", label: `Pull request #${Number(pull.number)}`, disabled: true, description: STATE_WORDS[pull.state] ?? plain(pull.state), onSelect: () => {} }] : []),
    ...(isOpen && currentSnapshot ? [
      { id: "review", label: "Review…", disabled: !repo.trusted, onSelect: () => setOpen({ kind: "review", snapshot: currentSnapshot }) },
      { id: "merge", label: "Merge…", disabled: !repo.trusted, onSelect: () => setOpen({ kind: "merge", snapshot: currentSnapshot }) },
    ] : [{ id: "create-pr", label: "Create pull request…", disabled: !repo.trusted, onSelect: () => { setText(""); setOpen({ kind: "pull_request" }); } }]),
  ].map(once);
  const close = () => setOpen(null);
  return (
    <>
      <NativeButton
        ref={triggerRef}
        variant="ghost"
        size="sm"
        className="icon-btn"
        aria-label={`Git actions for ${name}`}
        title={`Git actions for ${name}`}
        aria-haspopup="menu"
        aria-expanded={menu !== null}
        icon={<Ellipsis size={14} aria-hidden />}
        onClick={(event) => {
          const box = event.currentTarget.getBoundingClientRect();
          picked.current = false;
          setMenu((prev) => (prev ? null : { x: box.left, y: box.bottom + 4 }));
        }}
      />
      <ContextMenu
        anchorRef={triggerRef}
        position={menu}
        open={menu !== null}
        ariaLabel={`Git menu for ${name}`}
        sections={[{ id: "git-actions", label: `${name} · ${plain(repo.branch)}`, items }]}
        onClose={() => setMenu(null)}
      />
      {open?.kind === "commit" ? (
        <ActionDialog title={`Commit ${name}`} confirmLabel="Commit" disabled={text.trim() === ""} onClose={close}
          onConfirm={() => run({ kind: "commit", message: text.trim() })}>
          <Field label="Message">{(field) => <input {...field} data-dialog-focus className="dialog-field" value={text} onChange={(event) => setText(event.target.value)} />}</Field>
          <p className="field-hint">
            Stages and commits all changes across the entire {name} working tree on {plain(repo.branch)}, including unstaged changes and hidden files (from filters, caps, or turn views).
          </p>
        </ActionDialog>
      ) : null}
      {open?.kind === "pull_request" ? (
        <ActionDialog title={`Create a pull request for ${name}`} confirmLabel="Create pull request" disabled={text.trim() === ""} onClose={close}
          onConfirm={() => run({ kind: "pull_request", title: text.trim() })}>
          <Field label="Title">{(field) => <input {...field} data-dialog-focus className="dialog-field" value={text} onChange={(event) => setText(event.target.value)} />}</Field>
          <p className="field-hint">Pushes {plain(repo.branch)} and opens one pull request in {name}.</p>
        </ActionDialog>
      ) : null}
      {reviewMatches && open?.kind === "review" ? <RepoReviewDialog key={JSON.stringify([threadId, projectId, open.snapshot.repoId, open.snapshot.number])} projectId={projectId} pull={open.snapshot} onClose={close} onDone={() => pullDone()} /> : null}
      {open?.kind === "merge" ? <RepoMergeDialog key={repoMergeKey(open.snapshot)} pull={open.snapshot} current={currentSnapshot} fallbackFocus={() => triggerRef.current} onClose={close} onDone={() => pullDone()} /> : null}
      {trust && projectId ? (
        <TrustDialog projectId={projectId} repo={trust} onClose={() => setTrust(null)} onDone={() => { pushToast(`Trusted ${plain(trust.name)}. Run the action again.`); onChanged(); }} />
      ) : null}
    </>
  );
}
