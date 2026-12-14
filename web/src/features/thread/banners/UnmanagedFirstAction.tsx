import type { EngineStatus } from "../../../api/types";
import { askBeforeText, isUnmanaged } from "../../../product/engines/unmanaged";

/**
 * Neutral once-per-thread note drawn directly beneath the first tool action of an unmanaged engine
 * (frame unmanaged-thread-first-action): never a warning and never repeated on later rows.
 */
export function UnmanagedFirstAction({ engine }: { engine: EngineStatus | null | undefined }) {
  if (!engine || !isUnmanaged(engine)) return null;
  return (
    <div className="unmanaged-first-action" role="note" aria-label="Unmanaged first action">
      <span className="pill unmanaged-first-action-pill">
        <span className="status-dot" aria-hidden="true" />
        Unmanaged
      </span>
      <span>{askBeforeText(engine.id, engine.name)}</span>
    </div>
  );
}
