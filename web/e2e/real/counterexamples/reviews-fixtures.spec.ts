/**
 * Counterexamples Phase 1 hand-authored fixture proof: transient defects, legitimate loading and
 * the empty-page control. See `reviews-identity.spec.ts` for the real Reviews page proof.
 */
import { expect, test } from "@playwright/test";
import { markFrameObserver, resetFrameObserver, snapshotFrameObserver, stopFrameObserver, type CounterexampleSample } from "./observer";
import { judgeIdentity } from "./identityRule";
import {
  NEW_ITEM,
  OLD_ITEM,
  readHandAuthoredFixtureState,
  releaseHandAuthoredFixture,
  serveReviewsFixture,
} from "./fixtures";
import {
  REVIEWS_FIXTURE,
  expectFramesMatch,
  expectSettledSample,
  finalStateCheck,
  installObserver,
  saveEvidence,
  screenshot,
  summariseLoading,
} from "./phase1Helpers";

test.setTimeout(180_000);

test.describe("hand-authored Reviews fixture", () => {
  test("broken fixture: final-state coverage passes but the transient body/action mismatch fails the frame check", async ({ page }, testInfo) => {
    const scenario = "hand-authored reviews.switch-identity.v1 / broken auto-retry";
    await installObserver(page, scenario);
    await page.goto(await serveReviewsFixture(page, { mode: "broken", transientMs: 500 }));
    await expect(page.locator("[data-fx-option='41']")).toHaveAttribute("aria-selected", "true");
    await resetFrameObserver(page);
    await markFrameObserver(page, "click-new");
    const clickedAt = Date.now();
    await page.locator("[data-fx-option='42']").click();
    // The conventional check starts on the click and retries through the flash; it passes.
    const finalState = await finalStateCheck(page, NEW_ITEM, 10_000);
    const finalElapsedMs = Date.now() - clickedAt;
    await markFrameObserver(page, "final");
    const observed = await stopFrameObserver(page);
    await screenshot(page, testInfo, "broken-fixture-final");
    const verdict = judgeIdentity(observed.samples, { target: NEW_ITEM.key, mutationBoundaries: observed.meta.mutationBoundaries });
    await saveEvidence(testInfo, "fixture-broken-auto-retry", {
      scenario,
      fixture: REVIEWS_FIXTURE,
      control: { transientMs: 500, conventionalCheckElapsedMs: finalElapsedMs },
      conventionalFinalState: finalState,
      frameAware: verdict,
      loading: null,
      observer: observed,
    });
    // Conventional coverage: the final state is correct.
    expect(finalState.passed, finalState.error ?? "").toBe(true);
    expect(verdict.completed).toBe(true);
    expect(observed.samples.some((sample) => sample.completed && sample.selected === NEW_ITEM.key)).toBe(true);
    expectSettledSample(observed.samples[observed.samples.length - 1], NEW_ITEM);
    // Frame-aware coverage: the transient frame is caught, even though the final state is right.
    expect(verdict.verdict).toBe("fail");
    expect(verdict.violation).toBe("bodyMismatch");
    expect(verdict.evidenceClass).toBe("frame-boundary");
    expect(verdict.violations.length).toBeGreaterThan(0);
    expectFramesMatch(observed, verdict);
    const earliest = verdict.earliest;
    expect(earliest, "an earliest divergence was recorded").not.toBeNull();
    if (earliest === null) throw new Error("expected an earliest divergence");
    expect(earliest.violation.kind).toBe("bodyMismatch");
    expect(earliest.violation.kinds).toEqual(["bodyMismatch", "actionMismatch"]);
    expect(earliest.sample.selected).toBe(NEW_ITEM.key);
    expect(earliest.sample.detail).toBe(NEW_ITEM.key);
    expect(earliest.sample.body).toBe(OLD_ITEM.key);
    expect(earliest.sample.actions).toEqual([OLD_ITEM.key]);
    expect(earliest.sample.loading).toBe(false);
    expect(earliest.sample.completed).toBe(false);
    expect(earliest.sample.phase).toBe("switching");
    // The flash lasted for more than one frame: rAF-boundary frames saw it, not only mutation batches.
    expect(verdict.frameBoundaryViolations).toBeGreaterThan(0);
  });

  test("broken fixture: a held transient is captured as a frame and as a screenshot", async ({ page }, testInfo) => {
    const scenario = "hand-authored reviews.switch-identity.v1 / broken held";
    await installObserver(page, scenario);
    await page.goto(await serveReviewsFixture(page, { mode: "broken", hold: true }));
    await page.locator("[data-fx-option='42']").click();
    await expect(page.locator(".pull-sub-meta")).toContainText(NEW_ITEM.label);
    await expect(page.locator(".pull-summary")).toContainText(OLD_ITEM.body);
    await resetFrameObserver(page);
    await markFrameObserver(page, "transient-shown");
    await page.waitForTimeout(250);
    const held = await snapshotFrameObserver(page);
    await screenshot(page, testInfo, "broken-fixture-transient");
    const heldVerdict = judgeIdentity(held.samples, { target: NEW_ITEM.key, mutationBoundaries: held.meta.mutationBoundaries });
    expect(await readHandAuthoredFixtureState(page)).toMatchObject({ transient: true, finalised: false, selected: "42", hold: true });
    expect(held.samples.length).toBeGreaterThan(0);
    expect(heldVerdict.verdict).toBe("fail");
    expect(heldVerdict.violation).toBe("bodyMismatch");
    const heldLatest = held.samples[held.samples.length - 1] as CounterexampleSample;
    expect(heldLatest.selected).toBe(NEW_ITEM.key);
    expect(heldLatest.detail).toBe(NEW_ITEM.key);
    expect(heldLatest.body).toBe(OLD_ITEM.key);
    expect(heldLatest.actions).toEqual([OLD_ITEM.key]);
    expect(heldLatest.loading).toBe(false);
    expect(heldLatest.phase).toBe("switching");
    // End the held transient; the fixture's final state is then correct.
    await markFrameObserver(page, "release");
    await releaseHandAuthoredFixture(page);
    await expect(page.locator(".pull-summary")).toContainText(NEW_ITEM.body);
    const finalState = await finalStateCheck(page, NEW_ITEM, 10_000);
    await markFrameObserver(page, "final");
    const observed = await stopFrameObserver(page);
    await screenshot(page, testInfo, "broken-fixture-final");
    const verdict = judgeIdentity(observed.samples, { target: NEW_ITEM.key, mutationBoundaries: observed.meta.mutationBoundaries });
    await saveEvidence(testInfo, "fixture-broken-held", {
      scenario,
      fixture: REVIEWS_FIXTURE,
      control: { hold: true, heldMs: 250 },
      conventionalFinalState: finalState,
      frameAware: verdict,
      loading: null,
      observer: observed,
    });
    expect(finalState.passed, finalState.error ?? "").toBe(true);
    expect(verdict.verdict).toBe("fail");
    expect(verdict.violation).toBe("bodyMismatch");
    expect(verdict.completed).toBe(true);
    expect(verdict.evidenceClass).toBe("frame-boundary");
    expectFramesMatch(observed, verdict);
    expectSettledSample(observed.samples[observed.samples.length - 1], NEW_ITEM);
  });

  for (const mode of ["blank", "labeled"] as const) {
    const label = mode === "blank" ? "blank/skeleton panel" : "previous item clearly labelled";
    test("valid slow-loading fixture (" + label + ") passes the frame check", async ({ page }, testInfo) => {
      const scenario = "hand-authored reviews.switch-identity.v1 / " + mode;
      await installObserver(page, scenario);
      await page.goto(await serveReviewsFixture(page, { mode, hold: true }));
      await page.locator("[data-fx-option='42']").click();
      await expect(page.locator("[data-fx-status]")).toContainText("Checking for updates…");
      await resetFrameObserver(page);
      await markFrameObserver(page, "loading-shown");
      await page.waitForTimeout(300);
      const held = await snapshotFrameObserver(page);
      await screenshot(page, testInfo, "valid-slow-" + mode + "-loading");
      const heldVerdict = judgeIdentity(held.samples, { target: NEW_ITEM.key, mutationBoundaries: held.meta.mutationBoundaries });
      const heldLoading = summariseLoading(held.samples);
      expect(held.samples.length).toBeGreaterThan(0);
      expect(heldVerdict.violations, heldVerdict.earliest?.violation.message ?? "no divergence").toEqual([]);
      expect(heldVerdict.verdict).toBe("inconclusive");
      expect(heldVerdict.violation).toBe("notCompleted");
      expect(heldLoading.coherent).toBe(true);
      if (mode === "blank") {
        // Blank panel: the new row is selected, the panel names no item and shows no body or action.
        expect(held.samples.every((sample) => sample.selected === NEW_ITEM.key && sample.detail === undefined && sample.body === undefined && sample.actions.length === 0 && sample.loading && !sample.completed && sample.phase === "loading")).toBe(true);
      } else {
        // Previous item clearly labelled: selected row is new, but detail and body still name old and actions are hidden.
        expect(held.samples.every((sample) => sample.selected === NEW_ITEM.key && sample.detail === OLD_ITEM.key && sample.body === OLD_ITEM.key && sample.actions.length === 0 && sample.loading && !sample.completed && sample.phase === "settling")).toBe(true);
      }
      await markFrameObserver(page, "release");
      await releaseHandAuthoredFixture(page);
      await expect(page.locator(".pull-summary")).toContainText(NEW_ITEM.body);
      const finalState = await finalStateCheck(page, NEW_ITEM, 10_000);
      await markFrameObserver(page, "final");
      const observed = await stopFrameObserver(page);
      await screenshot(page, testInfo, "valid-slow-" + mode + "-final");
      const verdict = judgeIdentity(observed.samples, { target: NEW_ITEM.key, mutationBoundaries: observed.meta.mutationBoundaries });
      const loading = summariseLoading(observed.samples);
      await saveEvidence(testInfo, "fixture-valid-slow-" + mode, {
        scenario,
        fixture: REVIEWS_FIXTURE,
        control: { mode, hold: true, heldMs: 300 },
        conventionalFinalState: finalState,
        frameAware: verdict,
        loading,
        observer: observed,
      });
      expect(finalState.passed, finalState.error ?? "").toBe(true);
      expect(verdict.violations, verdict.earliest?.violation.message ?? "no divergence").toEqual([]);
      expect(verdict.verdict).toBe("pass");
      expect(verdict.completed).toBe(true);
      expect(verdict.loadingFrames).toBeGreaterThan(0);
      expect(verdict.evidenceClass).toBe("none");
      expect(loading.coherent).toBe(true);
      expectFramesMatch(observed, verdict);
      expectSettledSample(observed.samples[observed.samples.length - 1], NEW_ITEM);
    });
  }

  test("empty page negative control: nothing can pass", async ({ page }, testInfo) => {
    const scenario = "hand-authored reviews.switch-identity.v1 / empty";
    await installObserver(page, scenario);
    await page.goto(await serveReviewsFixture(page, { mode: "empty" }));
    await resetFrameObserver(page);
    await page.evaluate(() => { window.__orbynFrameObserver?.sample(); });
    await page.waitForTimeout(250);
    const finalState = await finalStateCheck(page, NEW_ITEM, 1_200);
    const observed = await stopFrameObserver(page);
    await screenshot(page, testInfo, "empty-page");
    const verdict = judgeIdentity(observed.samples, { target: NEW_ITEM.key, mutationBoundaries: observed.meta.mutationBoundaries });
    await saveEvidence(testInfo, "fixture-empty", {
      scenario,
      fixture: REVIEWS_FIXTURE,
      control: { mode: "empty" },
      conventionalFinalState: finalState,
      frameAware: verdict,
      loading: summariseLoading(observed.samples),
      observer: observed,
    });
    // No conventional content appeared, and the frame check is not a pass either.
    expect(finalState.passed).toBe(false);
    expect(observed.samples.length).toBeGreaterThan(0);
    expect(observed.samples.every((sample) => sample.selected === undefined && sample.detail === undefined && sample.body === undefined && sample.actions.length === 0 && sample.loading === false && sample.completed === false && sample.phase === "idle")).toBe(true);
    // A check that only looked for mismatched frames would see none and could be fooled; completion is required.
    expect(observed.violations).toEqual([]);
    expect(verdict.violations).toEqual([]);
    expect(verdict.verdict).toBe("inconclusive");
    expect(verdict.violation).toBe("notCompleted");
    expect(verdict.completed).toBe(false);
    expect(verdict.reason).toContain("not observed");
  });

  test("labelled loading with enabled actions fails with actionMismatch", async ({ page }, testInfo) => {
    const scenario = "hand-authored reviews.switch-identity.v1 / labeled-actions";
    await installObserver(page, scenario);
    await page.goto(await serveReviewsFixture(page, { mode: "labeled-actions", hold: true }));
    await page.locator("[data-fx-option='42']").click();
    await expect(page.locator("[data-fx-status]")).toContainText("Checking for updates…");
    await resetFrameObserver(page);
    await markFrameObserver(page, "loading-shown");
    await page.waitForTimeout(300);
    const held = await snapshotFrameObserver(page);
    const heldVerdict = judgeIdentity(held.samples, { target: NEW_ITEM.key, mutationBoundaries: held.meta.mutationBoundaries });
    await screenshot(page, testInfo, "invalid-labeled-actions-loading");
    expect(held.samples.length).toBeGreaterThan(0);
    // The previous review is still labelled correctly, but its enabled actions target the old
    // owner while the new row is selected: that loading frame is an action mismatch.
    expect(held.samples.every((sample) => sample.selected === NEW_ITEM.key && sample.detail === OLD_ITEM.key && sample.body === OLD_ITEM.key && sample.actions.includes(OLD_ITEM.key) && sample.loading && !sample.completed)).toBe(true);
    expect(heldVerdict.verdict).toBe("fail");
    expect(heldVerdict.violation).toBe("actionMismatch");
    expect(heldVerdict.earliest?.violation.kind).toBe("actionMismatch");
    expect(heldVerdict.completed).toBe(false);
    expectFramesMatch(held, heldVerdict);
    expect(held.violations.some((violation) => violation.kind === "actionMismatch")).toBe(true);
    await markFrameObserver(page, "release");
    await releaseHandAuthoredFixture(page);
    await expect(page.locator(".pull-summary")).toContainText(NEW_ITEM.body);
    const finalState = await finalStateCheck(page, NEW_ITEM, 10_000);
    await markFrameObserver(page, "final");
    const observed = await stopFrameObserver(page);
    await screenshot(page, testInfo, "invalid-labeled-actions-final");
    const verdict = judgeIdentity(observed.samples, { target: NEW_ITEM.key, mutationBoundaries: observed.meta.mutationBoundaries });
    await saveEvidence(testInfo, "fixture-invalid-labeled-actions", {
      scenario,
      fixture: REVIEWS_FIXTURE,
      control: { mode: "labeled-actions", hold: true, heldMs: 300 },
      conventionalFinalState: finalState,
      frameAware: verdict,
      loading: summariseLoading(observed.samples),
      observer: observed,
    });
    // The final state is correct, but the held invalid loading frame keeps the verdict a failure.
    expect(finalState.passed, finalState.error ?? "").toBe(true);
    expect(verdict.verdict).toBe("fail");
    expect(verdict.violation).toBe("actionMismatch");
    expect(verdict.completed).toBe(true);
    expectFramesMatch(observed, verdict);
    expectSettledSample(observed.samples[observed.samples.length - 1], NEW_ITEM);
  });
});
