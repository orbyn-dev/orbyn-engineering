/**
 * How the web words the service's `hidden_count` (docs/command-blocks.md): a finished expanded block says it under its output, a
 * collapsed or running block and a terminal chip say it as "2 hidden". The count is the service's; this module only words it and
 * never counts dots or hides anything itself.
 */

/** The count to draw: a positive integer, else null. Absent and 0 draw nothing. */
export function hiddenValues(count: number | undefined | null): number | null {
  return typeof count === "number" && Number.isInteger(count) && count >= 1 ? count : null;
}

/** The compact words of the mark: "2 hidden", "1 hidden". */
export const hiddenWords = (count: number): string => `${count} hidden`;

/** The full words of the mark: "2 values hidden", "1 value hidden". */
export const hiddenValuesWords = (count: number): string => `${count} ${count === 1 ? "value" : "values"} hidden`;

/** The mark's hover sentence on a terminal chip; the count's full words stay its accessible name. */
export const hiddenChipTitle = (count: number): string =>
  count === 1
    ? "It was hidden as dots in the block, so the agent reads the same dots."
    : "They were hidden as dots in the block, so the agent reads the same dots.";
