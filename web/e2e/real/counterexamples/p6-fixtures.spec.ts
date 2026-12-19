/**
 * P6 domain fixtures: the Inbox -> Chat draft preservation and Chief model/effort inheritance
 * hand-authored pages. Positive controls run through the browser runner in
 * `counterexamples-p6.spec.ts`; these are the negative controls (broken and empty modes).
 */
import { expect, test } from "@playwright/test";
import { installFrameObserver, resetFrameObserver, stopFrameObserver } from "./observer";
import { readHandAuthoredFixtureState, releaseHandAuthoredFixture, serveP6Fixture } from "./fixtures";

test.setTimeout(60_000);

const INBOX_KEY_MAP = {
  "41": "old",
  "42": "new",
  "First draft": "old",
  "Second draft": "new",
  "DRAFT-41": "old",
  "DRAFT-42": "new",
};
const CHIEF_KEY_MAP = {
  "41": "default",
  "42": "override",
  "Sonnet 4.6": "default",
  "Medium": "default",
  "Opus 4.6": "override",
  "High": "override",
};

test.describe("hand-authored P6 fixtures", () => {
  test("Inbox draft fixture: the draft survives the round trip in the positive mode", async ({ page }) => {
    await page.addInitScript(installFrameObserver, { keyMap: INBOX_KEY_MAP, scenario: "inbox.draft-preservation.v1 / positive", surface: "inbox" as const });
    await page.goto(await serveP6Fixture(page, "inbox", { mode: "labeled", transientMs: 150 }));
    await resetFrameObserver(page);
    await page.locator("#inbox [data-ce-option='42']").click();
    await page.waitForFunction(() => window.__fixture?.state().finalised === true, undefined, { timeout: 10_000 });
    const observed = await stopFrameObserver(page);
    const final = observed.samples[observed.samples.length - 1];
    expect(final?.selected).toBe("new");
    expect(final?.detail).toBe("new");
    expect(final?.body).toBe("new");
    expect(final?.completed).toBe(true);
    expect(observed.samples.some((sample) => sample.completed && sample.selected === "new")).toBe(true);
  });

  test("Inbox draft fixture negative control: returning without the draft loses it and fails preservation", async ({ page }) => {
    await page.addInitScript(installFrameObserver, { keyMap: INBOX_KEY_MAP, scenario: "inbox.draft-preservation.v1 / broken", surface: "inbox" as const });
    await page.goto(await serveP6Fixture(page, "inbox", { mode: "broken", transientMs: 150 }));
    await resetFrameObserver(page);
    await page.locator("#inbox [data-ce-option='42']").click();
    await page.waitForFunction(() => window.__fixture?.state().finalised === true, undefined, { timeout: 10_000 });
    const observed = await stopFrameObserver(page);
    const final = observed.samples[observed.samples.length - 1];
    // A non-loading frame shows the chat detail with no draft body: the strict preservation
    // rule reports bodyMismatch (a finding), not merely notCompleted.
    expect(final?.selected).toBe("new");
    expect(final?.detail).toBe("new");
    expect(final?.body).toBeUndefined();
    expect(final?.loading).toBe(false);
    expect(final?.completed).toBe(false);
    expect(observed.samples.some((sample) => !sample.loading && sample.detail === "new" && sample.body === undefined)).toBe(true);
  });

  test("Inbox draft fixture: a held broken round trip records the lost draft until release", async ({ page }) => {
    await page.addInitScript(installFrameObserver, { keyMap: INBOX_KEY_MAP, scenario: "inbox.draft-preservation.v1 / held", surface: "inbox" as const });
    await page.goto(await serveP6Fixture(page, "inbox", { mode: "broken", hold: true }));
    await resetFrameObserver(page);
    await page.locator("#inbox [data-ce-option='41']").click();
    await page.waitForFunction(() => window.__fixture?.state().transient === true && window.__fixture?.state().phase === "inbox", undefined, { timeout: 10_000 });
    expect(await readHandAuthoredFixtureState(page)).toMatchObject({ transient: true, mode: "broken", hold: true });
    await releaseHandAuthoredFixture(page);
    await page.waitForFunction(() => window.__fixture?.state().finalised === true, undefined, { timeout: 10_000 });
    const observed = await stopFrameObserver(page);
    const final = observed.samples[observed.samples.length - 1];
    expect(final?.detail).toBe("old");
    expect(final?.body).toBeUndefined();
    expect(final?.loading).toBe(false);
  });

  test("Chief inheritance fixture positive mode keeps model and effort on the selected item", async ({ page }) => {
    await page.addInitScript(installFrameObserver, { keyMap: CHIEF_KEY_MAP, scenario: "chief.model-inheritance.v1 / positive", surface: "chief" as const });
    await page.goto(await serveP6Fixture(page, "chief", { mode: "labeled", transientMs: 150 }));
    await resetFrameObserver(page);
    await page.locator(".choices [data-ce-option='42']").click();
    await page.waitForFunction(() => window.__fixture?.state().finalised === true, undefined, { timeout: 10_000 });
    const observed = await stopFrameObserver(page);
    const final = observed.samples[observed.samples.length - 1];
    expect(final?.selected).toBe("override");
    expect(final?.detail).toBe("override");
    expect(final?.body).toBe("override");
    expect(final?.completed).toBe(true);
  });

  test("Chief inheritance fixture negative control: a mixed effort belongs to another item and fails", async ({ page }) => {
    await page.addInitScript(installFrameObserver, { keyMap: CHIEF_KEY_MAP, scenario: "chief.model-inheritance.v1 / broken", surface: "chief" as const });
    await page.goto(await serveP6Fixture(page, "chief", { mode: "broken", transientMs: 150 }));
    await resetFrameObserver(page);
    await page.locator(".choices [data-ce-option='42']").click();
    await page.waitForFunction(() => window.__fixture?.state().finalised === true, undefined, { timeout: 10_000 });
    const observed = await stopFrameObserver(page);
    const final = observed.samples[observed.samples.length - 1];
    expect(final?.selected).toBe("override");
    expect(final?.detail).toBe("override");
    expect(final?.body).toBe("default");
    expect(final?.loading).toBe(false);
    expect(final?.completed).toBe(false);
  });

  test("an empty P6 page cannot complete", async ({ page }) => {
    await page.addInitScript(installFrameObserver, { keyMap: INBOX_KEY_MAP, scenario: "inbox.draft-preservation.v1 / empty", surface: "inbox" as const });
    await page.goto(await serveP6Fixture(page, "inbox", { mode: "empty" }));
    const observed = await stopFrameObserver(page);
    expect(observed.samples.some((sample) => sample.completed)).toBe(false);
  });
});
