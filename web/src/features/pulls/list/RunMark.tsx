import { Workflow } from "lucide-react";

/**
 * The Crew run marker: this pull request a crew run made. Engineer Designs `pr-row-actions-hover` draws it first on a
 * row's metadata line and between the title and the sub line of a detail header, with the same words both places, and
 * its tooltip is the promise this button keeps: pressing the marker opens the run page of that run. Only the ledger of
 * the device that ran the crew names the run, so a pull request another device's ledger does not name draws no marker
 * (`runpage-other-device`); the caller draws it from the run link, never from a branch or a title.
 */
export function RunMark({ first, pull, onOpen }: { first?: boolean; pull: number; onOpen(): void }) {
  return (
    <button
      type="button"
      className="pull-crewrun"
      data-first={first || undefined}
      title="Made by a crew. Opens its run page."
      aria-label={`Crew run. Opens the run page for #${pull}.`}
      onClick={onOpen}
    >
      <Workflow size={12} aria-hidden /> Crew run
    </button>
  );
}
