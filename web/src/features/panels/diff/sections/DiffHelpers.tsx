import type { FileDiff } from "../../../../api/types";
import { useWaited } from "../../../../lib/motion";
import { useAsync } from "../../../../lib/useAsync";
import { api } from "../../api";
import type { DiffSource } from "../ChangesHeader";
import { parsePatch, withoutWhitespaceChanges, type DiffLine } from "../../../../product/diff";

export const TEST_FILE = /(^|\/)(__tests__|tests?|e2e|spec)\/|\.(test|spec)\.[a-z]+$/i;
/** The list draws this many rows; Show more files adds the rest. */
export const FILE_CAP = 50;
/** Where an empty scope sends the person: the scope nearest to it that is likelier to have something. */
export const NEAREST: Record<DiffSource, DiffSource> = {
  worktree: "branch",
  staged: "worktree",
  turn: "worktree",
  thread: "worktree",
  branch: "worktree",
  commit: "branch",
};
/** The picker menus' widths in the design. */
export const PICKER_WIDTH = { turn: 330, commit: 380 } as const;
export const pickerWidth = (kind: keyof typeof PICKER_WIDTH) =>
  Math.min(PICKER_WIDTH[kind], Math.max(240, window.innerWidth - 16));
const SKELETON = [60, 90, 75, 85, 50, 80, 70];

/** A Jujutsu checkout's working-copy change, as the installed `jj` describes it. */
export function JjChange({ threadId, version }: { threadId: string; version: number }) {
  const status = useAsync(`jj:${threadId}:${version}`, (signal) => api.jjStatus(threadId, signal));
  if (status.status === "error") {
    return <p className="jj-change" role="note">Jujutsu: {status.error.message}</p>;
  }
  const change = status.data;
  if (!change) return null;
  return (
    <p className="jj-change" role="note" aria-label="Jujutsu change">
      <span>jj change <code>{change.change_id}</code></span>
      <span> commit <code>{change.commit_id}</code></span>
      {change.bookmarks.length > 0 ? <span> on {change.bookmarks.join(", ")}</span> : null}
      <span> · {change.description || "(no description)"}</span>
      {change.conflict ? <span className="r"> · conflicted</span> : null}
    </p>
  );
}

/** Placeholder rows, drawn only if the read outlasts 400 ms. */
export function Placeholders() {
  const slow = useWaited(true);
  return (
    <div role="status">
      <span className="sr-only">Loading changes</span>
      {slow ? SKELETON.map((width, at) => <div key={at} className="diff-placeholder" aria-hidden style={{ width: `${width}%` }} />) : null}
    </div>
  );
}

export const linesOf = (file: FileDiff, ignoreSpace: boolean): DiffLine[] => {
  const lines = parsePatch(file.patch);
  return ignoreSpace ? withoutWhitespaceChanges(lines) : lines;
};
