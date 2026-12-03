import { Fragment, useEffect, useRef, useState } from "react";
import { api, runCleanup } from "../api";
import { sizeWords } from "../../../lib/format";
import type { CleanupPreview } from "../../../api/types";
import { toFailure, useAsync } from "../../../lib/useAsync";
import { Button } from "../../../ui/controls";
import { ConfirmDialog } from "../../../ui/Dialog";
import { SettingGroup, SettingRow } from "../rows/SettingRow";

/** The row and its dialog act on worktrees only: the preview and the run both name this kind. */
const KINDS = ["worktree"];

const noun = (count: number) => `${count} ${count === 1 ? "worktree" : "worktrees"}`;
const leaf = (path: string) => path.split(/[\\/]/).filter(Boolean).at(-1) ?? path;

/** What a run would remove: the worktrees the service says it would touch, never one it names but keeps. */
const removable = (preview: CleanupPreview) => preview.entries.filter((entry) => entry.kind === "worktree" && entry.eligible === true);
const held = (preview: CleanupPreview) => Number(preview.groups.find((group) => group.kind === "worktree")?.held ?? 0);

/** The row's line under "Delete settled worktrees" (s-x-worktrees-delete-reasons); null when nothing matches a rule. */
export function deleteWorktreesLine(preview: CleanupPreview): string | null {
  const entries = removable(preview);
  if (entries.length === 0) return null;
  const group = preview.groups.find((one) => one.kind === "worktree");
  const bytes = Number(group?.bytes ?? 0);
  // A worktree too large to measure in full makes the size a floor.
  const size = group === undefined || (preview.partial && bytes === 0) ? null : preview.partial ? `at least ${sizeWords(bytes)}` : sizeWords(bytes);
  const kept = held(preview);
  // The service's own suffix for a size it could only measure in part, as it writes it after a reason.
  return `Removes ${noun(entries.length)} that ${entries.length === 1 ? "matches" : "match"} a cleanup rule${size ? ` (${size})` : ""} from disk${preview.partial ? "; measured only in part" : ""}.`
    + (kept > 0 ? ` ${kept} more ${kept === 1 ? "has" : "have"} uncommitted changes and ${kept === 1 ? "is" : "are"} kept.` : "");
}

/** The confirmation for Delete settled worktrees: each worktree with the rule that matched, in muted text (s-x-worktrees-delete-reasons). */
export function DeleteWorktreesDialog({ preview, onConfirm, onClose }: { preview: CleanupPreview; onConfirm(): Promise<void>; onClose(): void }) {
  const entries = removable(preview);
  const kept = held(preview);
  // Projects in the order the service names them; a worktree with no project comes last, under no heading.
  const projects = [...new Set(entries.flatMap((entry) => entry.project ? [entry.project.name] : []))];
  const sections = [...projects.map((name) => ({ name, entries: entries.filter((entry) => entry.project?.name === name) })),
    { name: null, entries: entries.filter((entry) => !entry.project) }].filter((section) => section.entries.length > 0);
  return <ConfirmDialog title={`Delete ${noun(entries.length)}?`} confirmLabel={`Delete ${noun(entries.length)}`} tone="danger" cancelFocus
    onClose={onClose} onConfirm={onConfirm}>
    <p>They are removed from disk. This can’t be undone.</p>
    <div className="set-dlg-card">
      {sections.map((section) => <Fragment key={section.name ?? ""}>
        {section.name !== null ? <div className="set-dlg-kv"><span>{section.name}</span></div> : null}
        {section.entries.map((entry) => <div key={entry.path} className="set-dlg-kv">
          <span>{leaf(entry.path)}</span>
          <b className="t3">{entry.reason}</b>
        </div>)}
      </Fragment>)}
      {kept > 0 ? <div className="set-dlg-kv"><span>Kept</span><b>{kept} with uncommitted changes</b></div> : null}
    </div>
  </ConfirmDialog>;
}

/**
 * Delete settled worktrees, after the cleanup rules on the Worktrees page (s-x-worktrees-delete-reasons). It reads and runs a
 * worktree-only cleanup, so it never touches artifacts or logs, and it is absent while no worktree matches a rule: the frame
 * draws no such state.
 */
export function DeleteWorktreesRow() {
  const preview = useAsync("worktree-delete-preview", (signal) => api.storageCleanupPreview(signal, KINDS), { keep: true });
  const [confirming, setConfirming] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const pending = useRef(false);
  const mounted = useRef(true);
  useEffect(() => { mounted.current = true; return () => { mounted.current = false; }; }, []);
  const data = preview.data;
  const line = data ? deleteWorktreesLine(data) : null;
  if (!data || line === null) return null;
  // As Delete old files now? does: the dialog closes, a failure shows in the group, and the preview is read again.
  const run = async () => {
    if (pending.current) return;
    pending.current = true;
    setError(null);
    try {
      await runCleanup(KINDS);
    } catch (failure) {
      if (mounted.current) setError(toFailure(failure).message);
    } finally {
      pending.current = false;
      preview.reload();
    }
  };
  return <SettingGroup>
    <SettingRow title="Delete settled worktrees" description={line}>
      <Button small tone="danger" onClick={() => setConfirming(true)}>Delete…</Button>
    </SettingRow>
    {confirming ? <DeleteWorktreesDialog preview={data} onClose={() => setConfirming(false)} onConfirm={run} /> : null}
    {error ? <p className="field-error" role="alert">{error}</p> : null}
  </SettingGroup>;
}
