import type { Thread } from "../../../api/types";
import { NotVerifiedLabel, useNotVerified } from "../../../product/engines/notVerified";
import { UnmanagedLabel } from "../../../product/engines/UnmanagedLabel";
import { isUnmanaged } from "../../../product/engines/unmanaged";
import { useWorkspace } from "../../../product/state/workspace";

/** True when the thread is in its history: archived (no composer) or settled (done). */
export const inHistory = (thread: Thread): boolean => Boolean(thread.lifecycle?.archived_at ?? thread.lifecycle?.settled_at);

/**
 * Compact header mark for unmanaged engines: engine name + Unmanaged pill (and Not verified while live).
 * A managed engine, an unloaded engine list, or an unknown engine id draws nothing.
 */
export function ThreadEngineMarks({ thread }: { thread: Thread }) {
  const engines = useWorkspace((state) => state.engines.data);
  const engine = engines?.find((entry) => entry.id === thread.engine) ?? null;
  const notVerified = useNotVerified(engine ? [engine] : []);
  if (!engine || !isUnmanaged(engine)) return null;
  if (inHistory(thread)) {
    return (
      <span className="page-sub-item thread-ran-on">
        {engine.name}
        <span className="unmanaged-label unmanaged-label-pill pill pill-warn" title="Runs without Orbyn approvals">
          Unmanaged
        </span>
      </span>
    );
  }
  return (
    <span className="page-sub-item thread-engine">
      {engine.name}
      <UnmanagedLabel engine={engine} />
      <NotVerifiedLabel show={engine.tier === "acp" && notVerified.has(engine.id)} />
    </span>
  );
}
