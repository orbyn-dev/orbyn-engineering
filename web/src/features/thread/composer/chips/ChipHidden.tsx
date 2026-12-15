import type { ComposerChip } from "../../../../product/composer/composerContext";
import { hiddenChipTitle, hiddenValues, hiddenValuesWords, hiddenWords } from "../../../../product/composer/hiddenValues";

/**
 * The terminal chip's display-only hidden count: "2 hidden" with the full words as its accessible name and the hover sentence on
 * its title. It is a plain span, never a button, and the chip's label and prompt text are unchanged.
 */
export function ChipHidden({ chip }: { chip: ComposerChip }) {
  if (chip.kind !== "terminal") return null;
  const count = hiddenValues(chip.hidden);
  if (count === null) return null;
  return (
    <span className="context-chip-hidden" aria-label={hiddenValuesWords(count)} title={hiddenChipTitle(count)}>
      {hiddenWords(count)}
    </span>
  );
}
