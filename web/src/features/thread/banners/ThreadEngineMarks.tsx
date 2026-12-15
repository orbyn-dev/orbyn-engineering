import type { Thread } from "../../../api/types";
import { NotVerifiedLabel, useNotVerified } from "../../../product/engines/notVerified";
import { UnmanagedLabel } from "../../../product/engines/UnmanagedLabel";
import { askBeforeText, isUnmanaged } from "../../../product/engines/unmanaged";
import { useWorkspace } from "../../../product/state/workspace";

/** True when the thread is in its history: archived (no composer) or settled (done). */
export const inHistory = (thread: Thread): boolean => Boolean(thread.lifecycle?.archived_at ?? thread.lifecycle?.settled_at);

/**
 * What the header says about the engine a thread runs on (frames engine-picker-thread-header and engine-picker-thread-history), only when
 * the engine acts without Orbyn asking: its name and the Unmanaged and Not verified pills while the thread is live, and one plain
 * sentence ("Ran on Kiro. Orbyn cannot ask before Kiro acts.") once it is archived or settled. A managed engine, an engine list that
 * has not loaded and an unknown engine id draw nothing.
 */
export function ThreadEngineMarks({ thread }: { thread: Thread }) {
  const engines = useWorkspace((state) => state.engines.data);
  const engine = engines?.find((entry) => entry.id === thread.engine) ?? null;
  const notVerified = useNotVerified(engine ? [engine] : []);
  if (!engine || !isUnmanaged(engine)) return null;
  if (inHistory(thread)) {
    return <span className="page-sub-item thread-ran-on">{`Ran on ${engine.name}. ${askBeforeText(engine.id, engine.name)}`}</span>;
  }
  return (
    <span className="page-sub-item thread-engine">
      {engine.name}
      <UnmanagedLabel engine={engine} />
      <NotVerifiedLabel show={engine.tier === "acp" && notVerified.has(engine.id)} />
    </span>
  );
}
