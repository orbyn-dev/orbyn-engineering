import { sizeWords } from "../../../lib/format";
import type { CleanupPreview } from "../../../api/types";
import { ConfirmDialog } from "../../../ui/Dialog";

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
  return `Removes ${noun(entries.length)} that ${entries.length === 1 ? "matches" : "match"} a cleanup rule${size ? ` (${size})` : ""} from disk.`
    + (kept > 0 ? ` ${kept} more ${kept === 1 ? "has" : "have"} uncommitted changes and ${kept === 1 ? "is" : "are"} kept.` : "");
}

/** The confirmation for Delete settled worktrees: each worktree with the rule that matched, in muted text (s-x-worktrees-delete-reasons). */
export function DeleteWorktreesDialog({ preview, onConfirm, onClose }: { preview: CleanupPreview; onConfirm(): Promise<void>; onClose(): void }) {
  const entries = removable(preview);
  const kept = held(preview);
  return <ConfirmDialog title={`Delete ${noun(entries.length)}?`} confirmLabel={`Delete ${noun(entries.length)}`} tone="danger" cancelFocus
    onClose={onClose} onConfirm={onConfirm}>
    <p>They are removed from disk. This can’t be undone.</p>
    <div className="set-dlg-card">
      {entries.map((entry) => <div key={entry.path} className="set-dlg-kv">
        <span>{leaf(entry.path)}</span>
        <b className="t3">{entry.reason}</b>
      </div>)}
      {kept > 0 ? <div className="set-dlg-kv"><span>Kept</span><b>{kept} with uncommitted changes</b></div> : null}
    </div>
  </ConfirmDialog>;
}
