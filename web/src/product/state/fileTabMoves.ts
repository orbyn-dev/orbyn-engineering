/**
 * Open file tabs that a rename or move retargeted, and the scroll each had. A tab's id names its target, so a file moved
 * on disk becomes another tab with another id; the editor finds the tab it came from here, keeping unsaved text, its
 * revision and where it was scrolled. This is client-only state, never a saved preference or a service field.
 */
export interface TabScroll {
  top: number;
  left: number;
}

const movedFrom = new Map<string, string>();
const scrolls = new Map<string, TabScroll>();

/** Records that the new tab id now names what the old one named. */
export function noteFileTabMove(from: string, to: string): void {
  movedFrom.set(to, from);
}

/** The tab id a retargeted tab had before the move, or undefined for an ordinary tab. */
export function movedFromTab(tabId: string): string | undefined {
  return movedFrom.get(tabId);
}

/** Keeps where a tab was scrolled, so the tab that follows a moved file opens in the same place. */
export function rememberTabScroll(tabId: string, scroll: TabScroll): void {
  scrolls.set(tabId, scroll);
}

/** The scroll a retargeted tab should open at: the one its moved predecessor had. */
export function tabScrollOf(tabId: string): TabScroll | undefined {
  const from = movedFromTab(tabId);
  return from === undefined ? undefined : scrolls.get(from);
}
