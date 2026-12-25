/**
 * Open file tabs that a rename or move retargeted. A tab's id names its target, so a file moved
 * on disk becomes another tab with another id. Client-only state, never a saved preference or a service field.
 */
const movedFrom = new Map<string, string>();

/** Records that the new tab id now names what the old one named. */
export function noteFileTabMove(from: string, to: string): void {
  movedFrom.set(to, from);
}

/** The tab id a retargeted tab had before the move, or undefined for an ordinary tab. */
export function movedFromTab(tabId: string): string | undefined {
  return movedFrom.get(tabId);
}
