import { fileTabId, useUi, type FileTarget } from "../../../product/state/ui";
import { noteFileTabMove } from "../../../product/state/fileTabMoves";

/**
 * A file renamed on disk takes its open tabs with it: each tab that named the old path now names the new one, in the
 * same place in the row, and stays the shown tab when it was. A tab that already showed the new path stands in for it.
 */
export function retargetFileTabs(pairs: readonly { from: FileTarget; to: FileTarget }[]): void {
  const state = useUi.getState();
  let order = state.panelTabOrder;
  let selected = state.panelTab;
  let changed = false;
  for (const { from, to } of pairs) {
    const oldId = fileTabId(from);
    const newId = fileTabId(to);
    if (oldId === newId || !order.includes(oldId)) continue;
    if (order.includes(newId)) {
      order = order.filter((id) => id !== oldId);
    } else {
      order = order.map((id) => (id === oldId ? newId : id));
      // The new tab opens with the old one's editor session and scroll, not a fresh read.
      noteFileTabMove(oldId, newId);
    }
    if (selected === oldId) selected = newId;
    changed = true;
  }
  if (changed) useUi.getState().setPrefs({ panelTabOrder: order, panelTab: selected });
}

/** The first of a file's tab targets that is open. */
export function openFileTarget(targets: readonly FileTarget[]): FileTarget | null {
  const order = useUi.getState().panelTabOrder;
  return targets.find((target) => order.includes(fileTabId(target))) ?? null;
}
