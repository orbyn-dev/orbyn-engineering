import { expect, type Locator } from "@playwright/test";
import type { NeedsYouItem } from "../../src/generated/NeedsYouItem";

/** The most characters of a title the service sends (one scrubbed line of the brief's outcome). */
const TITLE_MAX = 160;

/**
 * M23, needs-you-titles: an item of the field carries the human title of its task (the brief's outcome line), never an id.
 * Merges are titled by the task too: the merge record keeps no pull request title (the forge intent keeps only its number).
 */
export function expectTitled(item: NeedsYouItem, outcome: string): void {
  const line = outcome.split(/\s+/).filter(Boolean).join(" ");
  expect(item.name, `${item.kind} carries a title`).toBeTruthy();
  const name = item.name ?? "";
  expect(name.length).toBeLessThanOrEqual(TITLE_MAX);
  expect(line.startsWith(name) || name === line).toBe(true);
  expect(name.length).toBeGreaterThan(0);
  expect(name).not.toBe(item.id);
  expect(name).not.toContain(item.id);
  expect(name).not.toMatch(/sha256:|^Task /);
}

/** The Inbox rows never show the item's raw id, as a title, a line or a button's name. */
export async function expectNoRawId(
  rows: Locator,
  item: NeedsYouItem,
): Promise<void> {
  await expect(rows).not.toContainText(item.id);
  await expect(rows).not.toContainText(/sha256:/);
}
