/**
 * Counterexamples Issues fixture: the hand-authored broken/labeled/empty controls over the
 * Issues DOM adapter. The real Issues page is the positive control in
 * `counterexamples-issues.spec.ts`; these are the negative controls.
 */
import { expect, test } from "@playwright/test";
import { installFrameObserver, resetFrameObserver, stopFrameObserver } from "./observer";
import { judgeIdentity } from "./identityRule";
import { readHandAuthoredFixtureState, releaseHandAuthoredFixture, serveIssuesFixture } from "./fixtures";

test.setTimeout(60_000);

const KEY_MAP = { "41": "old", "#41": "old", "First issue": "old", "42": "new", "#42": "new", "Second issue": "new" };
const SCENARIO = "issues.switch-identity.v1 / hand-authored";

async function observe(page: import("@playwright/test").Page) {
  await page.addInitScript(installFrameObserver, { keyMap: KEY_MAP, scenario: SCENARIO, surface: "issues" as const });
}

test.describe("hand-authored Issues fixture", () => {
  test("broken fixture fails the frame check though its final state is correct", async ({ page }) => {
    await observe(page);
    await page.goto(await serveIssuesFixture(page, { mode: "broken", transientMs: 500 }));
    await expect(page.locator("[data-fx-option='41']")).toHaveAttribute("data-selected", "true");
    await resetFrameObserver(page);
    await page.locator("[data-fx-option='42'] .iss-open").click();
    await expect(page.locator(".iss-body")).toContainText("ISSUE-42", { timeout: 10_000 });
    const observed = await stopFrameObserver(page);
    const verdict = judgeIdentity(observed.samples, { target: "new" });
    expect(verdict.completed).toBe(true);
    expect(verdict.verdict).toBe("fail");
    expect(verdict.violation).toBe("bodyMismatch");
    expect(verdict.earliest?.sample.selected).toBe("new");
    expect(verdict.earliest?.sample.detail).toBe("new");
    expect(verdict.earliest?.sample.body).toBe("old");
  });

  test("a held broken transient shows the new heading over the old body and settles on release", async ({ page }) => {
    await observe(page);
    await page.goto(await serveIssuesFixture(page, { mode: "broken", hold: true }));
    await page.locator("[data-fx-option='42'] .iss-open").click();
    await expect(page.locator(".iss-body")).toContainText("ISSUE-41");
    expect(await readHandAuthoredFixtureState(page)).toMatchObject({ transient: true, finalised: false });
    await resetFrameObserver(page);
    await page.evaluate(() => new Promise<void>((done) => requestAnimationFrame(() => requestAnimationFrame(() => done()))));
    await releaseHandAuthoredFixture(page);
    await expect(page.locator(".iss-body")).toContainText("ISSUE-42");
    const observed = await stopFrameObserver(page);
    const verdict = judgeIdentity(observed.samples, { target: "new" });
    expect(verdict.completed).toBe(true);
    expect(verdict.verdict).toBe("fail");
    expect(verdict.violation).toBe("bodyMismatch");
  });

  test("legitimate labeled loading passes and a clean page completes", async ({ page }) => {
    await observe(page);
    await page.goto(await serveIssuesFixture(page, { mode: "labeled", transientMs: 300 }));
    await resetFrameObserver(page);
    await page.locator("[data-fx-option='42'] .iss-open").click();
    await expect(page.locator(".iss-body")).toContainText("ISSUE-42", { timeout: 10_000 });
    const observed = await stopFrameObserver(page);
    const verdict = judgeIdentity(observed.samples, { target: "new" });
    expect(verdict.verdict).toBe("pass");
    expect(verdict.violations).toEqual([]);
    expect(verdict.loadingFrames).toBeGreaterThan(0);
  });

  test("an empty Issues page cannot pass", async ({ page }) => {
    await observe(page);
    await page.goto(await serveIssuesFixture(page, { mode: "empty" }));
    const observed = await stopFrameObserver(page);
    const verdict = judgeIdentity(observed.samples, { target: "new" });
    expect(verdict.verdict).toBe("inconclusive");
    expect(verdict.violation).toBe("notCompleted");
  });
});
