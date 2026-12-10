import type { Thread } from "../../../../api/types";
import type { FlowDiffPatchFile } from "../../../../generated/FlowDiffPatchFile";
import type { FlowTaskArtifactDiff } from "../../../../generated/FlowTaskArtifactDiff";
import { navigate } from "../../../../product/state/route";
import { useUi } from "../../../../product/state/ui/store";
import { useWorkspace } from "../../../../product/state/workspace";
import { Empty, ErrorState, Loading } from "../../../../product/ui/states";
import { Button } from "../../../../ui/controls";
import { gutterNumber, numberRows, parsePatch } from "../../../../lib/diffPatch";
import { shortCommit } from "./model";
import { useTaskArtifactDiff } from "./useFlow";
import "./flow-live.css";

const DIFF_ABSENT: Record<string, string> = {
  no_checkout: "This task has no checkout, so there is no change to read.",
  no_base: "The commit this task started from is not recorded, so there is no change to read.",
  no_commit: "No verification commit has been recorded yet, so there is no pinned diff to show.",
  unreadable: "The checkout could not be read this time; ask again.",
};

const noDiff = (reason: string | null | undefined): string =>
  (reason ? DIFF_ABSENT[reason] : undefined) ?? "There is no pinned diff to show.";

const NO_LOCAL_THREAD = "No active local thread is available to open this file in Changes.";

/** Picks an active local thread for linking into Changes (never uses withheld worktree/thread_id from Crew). */
function findMatchingThread(
  threads: Record<string, Thread>,
  projects: { id: string; path: string }[] | null,
  lastThreadId: string | null,
  repo?: string,
): Thread | null {
  const active = Object.values(threads).filter(
    (t) => t.lifecycle?.archived_at == null && !t.project_removed && t.cwd.trim() !== "",
  );
  if (active.length === 0) return null;
  if (repo) {
    const projectIds = new Set(
      (projects ?? []).filter((p) => p.path === repo || p.id === repo).map((p) => p.id),
    );
    const byRepo = active.filter((t) => projectIds.has(t.project_id) || t.cwd === repo);
    if (byRepo.length === 0) return null;
    if (lastThreadId) {
      const last = byRepo.find((t) => t.id === lastThreadId);
      if (last) return last;
    }
    return [...byRepo].sort((a, b) => b.updated_at.localeCompare(a.updated_at))[0] ?? null;
  }
  if (lastThreadId) {
    const last = active.find((t) => t.id === lastThreadId);
    if (last) return last;
  }
  const nonScratch = active.filter((t) => !t.scratch);
  const pool = nonScratch.length > 0 ? nonScratch : active;
  return [...pool].sort((a, b) => b.updated_at.localeCompare(a.updated_at))[0] ?? null;
}

/**
 * One Flow task's pinned read-only unified diff (Crew Designs, frame `flow-artifact-diff`):
 * reads `GET /api/crew/flow/tasks/{id}/artifacts/diff` pinned to `base..checked_commit`,
 * shows a muted stale banner whenever checkout `head` moved past `checked_commit`,
 * and keeps the unified diff strictly read-only with a file link into Changes when a local thread matches.
 */
export function TaskArtifactDiff({
  id,
  name,
  repo,
  onBack,
}: {
  id: string;
  name?: string;
  repo?: string;
  onBack(): void;
}) {
  const read = useTaskArtifactDiff(id);
  const missing = read.error?.status === 404;
  return (
    <section className="fv-body fv-zoom" aria-label="Artifact diff">
      <div className="fv-crumb">
        <Button small onClick={onBack}>Artifacts</Button>
        <h2 tabIndex={-1} data-page-title>Artifact diff</h2>
        {name ? <span className="fv-muted">{name}</span> : null}
      </div>
      {read.status === "loading" ? <Loading label="Reading the task’s diff" rows={4} /> : null}
      {read.status === "error" && !read.data ? (
        missing ? (
          <>
            <Empty title="This service has no artifact diff read" />
            <p className="fv-muted">Diff is not available for this artifact.</p>
          </>
        ) : (
          <ErrorState title="Can’t read this task’s diff" failure={read.error} onRetry={() => void read.reload()} />
        )
      ) : null}
      {read.data ? <DiffBody read={read.data} repo={repo} /> : null}
    </section>
  );
}

function DiffBody({ read, repo }: { read: FlowTaskArtifactDiff; repo?: string }) {
  const threads = useWorkspace((state) => state.threads);
  const projects = useWorkspace((state) => state.projects.data);
  const lastThreadId = useUi((state) => state.lastThreadId);
  const revealDiff = useUi((state) => state.revealDiff);
  const targetThread = findMatchingThread(threads, projects, lastThreadId, repo);

  const stale = !!(read.head && read.checked_commit && read.head !== read.checked_commit);

  return (
    <>
      {stale ? (
        <p className="fv-note fv-stale-banner" role="status">
          Stale: checkout head is on <code className="fv-path">{shortCommit(read.head!)}</code>, while this diff is pinned to checked commit <code className="fv-path">{shortCommit(read.checked_commit!)}</code>.
        </p>
      ) : null}
      {!read.head ? (
        <p className="fv-muted">
          Head not read{read.head_absent ? ` (${read.head_absent.replaceAll("_", " ")})` : ""}, so staleness against the checkout head is unknown.
        </p>
      ) : null}
      {read.truncated ? (
        <p className="fv-note" role="note">This diff was cut at this read’s cap; the first files are shown.</p>
      ) : null}

      <section className="fv-box" aria-label="Pinned diff summary">
        <h3>Pinned diff · Build → Checks</h3>
        <dl>
          <dt>Pinned to</dt>
          <dd>
            {read.checked_commit ? (
              read.base
                ? <><code className="fv-path">{shortCommit(read.base)}</code> → <code className="fv-path">{shortCommit(read.checked_commit)}</code></>
                : <code className="fv-path">{shortCommit(read.checked_commit)}</code>
            ) : read.base ? (
              <code className="fv-path">{shortCommit(read.base)}</code>
            ) : (
              "Not recorded"
            )}
          </dd>
          <dt>Changed</dt>
          <dd>
            {read.diff_absent
              ? noDiff(read.diff_absent)
              : `${read.files_total} ${read.files_total === 1 ? "file" : "files"} · +${read.added} −${read.removed}`}
          </dd>
          <dt>Author</dt>
          <dd>{read.author ?? "Not recorded"}</dd>
          <dt>Branch</dt>
          <dd>{read.branch ? <code className="fv-path">{read.branch}</code> : "Not published"}</dd>
          <dt>Lease</dt>
          <dd>{read.lease.length > 0 ? read.lease.join(", ") : "None recorded"}</dd>
        </dl>
      </section>

      {read.diff_absent ? null : read.files.length === 0 ? (
        <p className="fv-muted">No tracked files changed between base and checked commit.</p>
      ) : (
        <div className="fv-diff-files">
          {read.files.map((file) => (
            <PatchFileCard
              key={file.path}
              file={file}
              targetThread={targetThread}
              onOpenInChanges={(path) => {
                if (!targetThread) return;
                revealDiff(path, { threadId: targetThread.id, cwd: targetThread.cwd });
                navigate({ name: "thread", id: targetThread.id });
              }}
            />
          ))}
        </div>
      )}
    </>
  );
}

function PatchFileCard({
  file,
  targetThread,
  onOpenInChanges,
}: {
  file: FlowDiffPatchFile;
  targetThread: Thread | null;
  onOpenInChanges(path: string): void;
}) {
  const lines = file.binary || !file.patch ? [] : parsePatch(file.patch);
  const rows = numberRows(lines);
  return (
    <section className="fv-box fv-diff-file">
      <div className="fv-diff-file-head">
        <code className="fv-path">{file.path}</code>
        <span className="fv-badge">{file.status}</span>
        <span className="fv-muted">+{file.added} −{file.removed}</span>
        <span className="fv-spacer" />
        <button
          type="button"
          className="fv-off"
          disabled={!targetThread}
          title={targetThread ? `Open ${file.path} in Changes` : NO_LOCAL_THREAD}
          onClick={() => onOpenInChanges(file.path)}
        >
          Open in Changes
        </button>
      </div>
      {file.binary ? (
        <p className="fv-muted">Binary file — patch not shown.</p>
      ) : rows.length > 0 ? (
        <div className="fv-patch" role="region" aria-label="Unified patch">
          <div className="fv-patch-scroll">
            {rows.map((row) => (
              <div key={row.at} className={`fv-patch-line fv-patch-${row.line.kind}`}>
                <span className="fv-patch-ln">{gutterNumber(row) ?? ""}</span>
                <code className="fv-patch-txt">{row.line.text}</code>
              </div>
            ))}
          </div>
        </div>
      ) : file.patch ? (
        <div className="fv-patch" role="region" aria-label="Unified patch">
          <div className="fv-patch-scroll">
            <div className="fv-patch-line fv-patch-meta">
              <span className="fv-patch-ln" />
              <code className="fv-patch-txt">{file.patch}</code>
            </div>
          </div>
        </div>
      ) : (
        <p className="fv-muted">Patch omitted at read cap.</p>
      )}
    </section>
  );
}
