import type { CleanupPreview } from "../../../api/types";
import { useWorktreeEdits } from "../../panels";

export function useCleanupSafety(preview: CleanupPreview | null) {
  const roots = preview?.entries.filter((entry) => entry.kind === "worktree" && entry.eligible).map((entry) => entry.path) ?? [];
  const count = Number(preview?.groups.find((group) => group.kind === "worktree")?.count ?? 0);
  const incomplete = count !== roots.length || roots.some((path) => !path.trim());
  const { files, blockedNow } = useWorktreeEdits(roots);
  return {
    blocked: incomplete || files.length > 0,
    blockedNow: () => incomplete || blockedNow(),
    warning: incomplete ? <p role="alert">Some worktree paths are missing. Refresh the preview before deleting.</p>
      : files.length ? <div role="alert">
          <p>Save or discard these edits in the editor before deleting worktrees.</p>
          <ul>{files.map((file) => <li key={file}><code style={{ overflowWrap: "anywhere" }}>{file}</code></li>)}</ul>
        </div> : null,
  };
}
