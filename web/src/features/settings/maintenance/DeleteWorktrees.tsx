import { Fragment, useEffect, useRef, useState } from "react";
import { useCleanupSafety } from "./CleanupSafety";
import { api, runCleanup } from "../api";
import { sizeWords } from "../../../lib/format";
import type { CleanupPreview, CleanupReport } from "../../../api/types";
import { toFailure, useAsync } from "../../../lib/useAsync";
import { useUi } from "../../../product/state/ui";
import { Button } from "../../../ui/controls";
import { ConfirmDialog } from "../../../ui/Dialog";
import { SettingGroup, SettingRow } from "../rows/SettingRow";
import { settingsLabel } from "../settingsSearch";

/** The row and its dialog act on worktrees only: the preview and the run both name this kind. */
const KINDS = ["worktree"];

const noun = (count: number) => `${count} ${count === 1 ? "worktree" : "worktrees"}`;
const leaf = (path: string) => path.split(/[\\/]/).filter(Boolean).at(-1) ?? path;

/** What a run would remove: the worktrees the service says it would touch, never one it names but keeps. */
const removable = (preview: CleanupPreview) => preview.entries.filter((entry) => entry.kind === "worktree" && entry.eligible === true);
/** Kept worktrees split by why: uncommitted changes, or another live thread using the folder. The in-use count is clamped to 0..held. */
const kept = (preview: CleanupPreview) => {
  const group = preview.groups.find((one) => one.kind === "worktree");
  const total = Math.max(0, Number(group?.held ?? 0));
  const inUse = Math.min(total, Math.max(0, Number(group?.held_in_use ?? 0)));
  return { changes: total - inUse, inUse };
};
const changesHalf = (count: number) => `${count} more ${count === 1 ? "has" : "have"} uncommitted changes`;
const inUseHalf = (count: number) => `${count} more ${count === 1 ? "is" : "are"} in use by another thread`;

/** What a run reports for worktrees it tried and could not remove: the service records the error as the entry's reason. */
export function removalFailures(report: CleanupReport): string | null {
  const failed = report.entries.filter((entry) => entry.kind === "worktree" && entry.eligible === true && !entry.removed);
  if (failed.length === 0) return null;
  const shown = failed.slice(0, 3).map((entry) => `${leaf(entry.path)} (${entry.reason})`).join(", ");
  const more = failed.length > 3 ? ` and ${failed.length - 3} more` : "";
  return `${noun(failed.length)} could not be removed: ${shown}${more}`;
}

/** The row's line under "Delete settled worktrees" (s-x-worktrees-delete-reasons); null when nothing matches a rule. */
export function deleteWorktreesLine(preview: CleanupPreview): string | null {
  const entries = removable(preview);
  if (entries.length === 0) return null;
  const group = preview.groups.find((one) => one.kind === "worktree");
  const bytes = Number(group?.bytes ?? 0);
  // A worktree too large to measure in full makes the size a floor.
  const size = group === undefined || (preview.partial && bytes === 0) ? null : preview.partial ? `at least ${sizeWords(bytes)}` : sizeWords(bytes);
  const { changes, inUse } = kept(preview);
  // The service's own suffix for a size it could only measure in part, as it writes it after a reason.
  return `Removes ${noun(entries.length)} that ${entries.length === 1 ? "matches" : "match"} a cleanup rule${size ? ` (${size})` : ""} from disk${preview.partial ? "; measured only in part" : ""}.`
    + (changes > 0 && inUse > 0 ? ` ${changesHalf(changes)} and ${inUseHalf(inUse)}; all are kept.`
      : changes > 0 ? ` ${changesHalf(changes)} and ${changes === 1 ? "is" : "are"} kept.`
      : inUse > 0 ? ` ${inUseHalf(inUse)} and ${inUse === 1 ? "is" : "are"} kept.` : "");
}

/** The confirmation for Delete settled worktrees: each worktree with the rule that matched, in muted text (s-x-worktrees-delete-reasons). */
export function DeleteWorktreesDialog({ preview, onConfirm, onClose }: { preview: CleanupPreview; onConfirm(): Promise<void>; onClose(): void }) {
  const entries = removable(preview);
  const safety = useCleanupSafety(preview);
  const { changes, inUse } = kept(preview);
  const keptWhy = [changes > 0 ? `${changes} with uncommitted changes` : null, inUse > 0 ? `${inUse} in use by another thread` : null].filter(Boolean).join(", ");
  // Projects (by id, so two with one name stay apart) in the order the service names them; a worktree with no project comes last, under no heading.
  const projects = [...new Map(entries.flatMap((entry) => entry.project ? [[entry.project.id, entry.project] as const] : [])).values()];
  const sections = [...projects.map((project) => ({ id: project.id, name: project.name as string | null, entries: entries.filter((entry) => entry.project?.id === project.id) })),
    { id: "", name: null, entries: entries.filter((entry) => !entry.project) }].filter((section) => section.entries.length > 0);
  return <ConfirmDialog title={`Delete ${noun(entries.length)}?`} confirmLabel={`Delete ${noun(entries.length)}`} tone="danger" cancelFocus
    confirmDisabled={safety.blocked} onClose={onClose} onConfirm={async () => { if (!safety.blockedNow()) await onConfirm(); }}>
    <p>They are removed from disk. This can’t be undone.</p>
    {safety.warning}
    <div className="set-dlg-card">
      {sections.map((section) => <Fragment key={section.id}>
        {section.name !== null ? <div className="set-dlg-kv"><span>{section.name}</span></div> : null}
        {section.entries.map((entry) => <div key={entry.path} className="set-dlg-kv" style={{ flexWrap: "wrap", rowGap: 2, overflowWrap: "anywhere" }}>
          <span>{leaf(entry.path)}</span>
          <b className="t3">{entry.reason}</b>
          <code style={{ overflowWrap: "anywhere", flexBasis: "100%" }}>{entry.path}</code>
        </div>)}
      </Fragment>)}
      {keptWhy ? <div className="set-dlg-kv"><span>Kept: {keptWhy}</span></div> : null}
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
  // A cleanup-rule save changes what a run removes, so the preview is read again when the preferences revision moves.
  const revision = useUi((state) => state.preferencesRevision);
  const seenRevision = useRef(revision);
  const reload = preview.reload;
  useEffect(() => {
    if (seenRevision.current === revision) return;
    seenRevision.current = revision;
    void reload();
  }, [revision, reload]);
  // The dialog lists a read made when it was opened: it is not shown until that read answers, and never over a failed one.
  const [opened, setOpened] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const pending = useRef(false);
  // The preview the dialog was confirmed on, held while the deletion runs: a preview reload must not unmount the dialog or change its list.
  const [running, setRunning] = useState<CleanupPreview | null>(null);
  const mounted = useRef(true);
  useEffect(() => { mounted.current = true; return () => { mounted.current = false; }; }, []);
  const data = preview.data;
  const line = data ? deleteWorktreesLine(data) : null;
  // Only a settled failure closes the dialog: while a retry runs, the old error is still held and must not close it again.
  const failed = preview.status === "error" && !preview.refreshing ? preview.error.message : null;
  useEffect(() => {
    if (opened && running === null && failed !== null) { setOpened(false); setError(failed); }
  }, [opened, running, failed]);
  useEffect(() => { if (line === null && running === null) setOpened(false); }, [line, running]);
  const title = settingsLabel("source-control-delete-settled-worktrees");
  // The first read failed and nothing was kept: keep the row anchor present and offer Retry.
  if (!data && failed !== null) {
    return (
      <SettingGroup>
        <SettingRow title={title} description="Couldn’t check settled worktrees.">
          <Button small tone="danger" disabled>Delete…</Button>
        </SettingRow>
        <p className="field-error" role="alert">{failed} <Button small onClick={reload}>Retry</Button></p>
      </SettingGroup>
    );
  }
  const open = () => { setError(null); setOpened(true); void reload(); };
  const confirming = running === null && opened && preview.status === "ready" && !preview.refreshing;
  // As Delete old files now? does: the dialog closes, a failure shows in the group, and the preview is read again.
  const run = async () => {
    if (pending.current) return;
    pending.current = true;
    setRunning(data ?? null);
    setError(null);
    try {
      const failures = removalFailures(await runCleanup(KINDS));
      if (failures && mounted.current) setError(failures);
    } catch (failure) {
      if (mounted.current) setError(toFailure(failure).message);
    } finally {
      pending.current = false;
      if (mounted.current) { setOpened(false); setRunning(null); }
      preview.reload();
    }
  };
  const emptyDescription = preview.status === "loading" && !data ? "Checking settled worktrees…" : "No settled worktrees to delete.";
  return <SettingGroup>
    <SettingRow title={title} description={line ?? emptyDescription}>
      <Button small tone="danger" disabled={line === null || (opened && !confirming && running === null)} onClick={open}>Delete…</Button>
    </SettingRow>
    {running !== null ? <DeleteWorktreesDialog preview={running} onClose={() => setOpened(false)} onConfirm={run} />
      : confirming && data ? <DeleteWorktreesDialog preview={data} onClose={() => setOpened(false)} onConfirm={run} /> : null}
    {error ? <p className="field-error" role="alert">{error}</p> : null}
  </SettingGroup>;
}
