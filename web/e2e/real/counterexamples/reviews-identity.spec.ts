/**
 * Counterexamples Phase 1 mechanism proof: frame-aware identity on Reviews.
 *
 * Real page: starts a real `orbynd` with a stand-in `gh` holding two synthetic pull requests
 * (`old` = #41, `new` = #42) and drives the real Reviews page through Playwright. The frame
 * observer is injected before the app's scripts and samples at animation-frame and DOM-mutation
 * boundaries. Requests for the two detail reads are held and released out of order; the release
 * order is asserted. A legitimate slow-loading reply is also exercised.
 *
 * Hand-authored fixture: a small Reviews-style page (`fixtures/reviews.html`) with a deliberate
 * transient mismatch (header switches to the new item while the old body and enabled actions
 * remain; the final state is correct), two legitimate slow-loading modes (blank panel; previous
 * item clearly labelled), and an empty page control.
 *
 * Every test compares a conventional, auto-retrying final-state check with the frame-aware
 * judgement over the full sample array. Evidence JSON + screenshots are written to
 * `web/test-results/phase1/` (copied to `output/crew-counterexamples/evidence/phase1/`).
 */
import { expect, test, type Page, type Route, type TestInfo } from "@playwright/test";
import { mkdirSync, writeFileSync } from "node:fs";
import { join, resolve } from "node:path";
import {
  installFrameObserver,
  markFrameObserver,
  resetFrameObserver,
  snapshotFrameObserver,
  stopFrameObserver,
  type CounterexampleSample,
  type FrameObserverResult,
} from "./observer";
import { judgeIdentity, type IdentityVerdict } from "./identityRule";
import {
  ISSUES_FIXTURE_DIGEST,
  ISSUES_FIXTURE_ID,
  KEY_MAP,
  NEW_ITEM,
  OLD_ITEM,
  REVIEWS_FIXTURE_DIGEST,
  REVIEWS_FIXTURE_ID,
  REVIEWS_FIXTURE_NAME,
  REVIEWS_FIXTURE_VERSION,
  SCENARIO_ITEMS,
  ISSUES_FIXTURE_NAME,
  fixtureDigest,
  realReviewsFixtures,
  readHandAuthoredFixtureState,
  releaseHandAuthoredFixture,
  serveReviewsFixture,
  type ReviewItem,
} from "./fixtures";
import { startProject, type Service } from "../service";

test.setTimeout(180_000);

const VIEWPORT = { width: 1500, height: 1000 };
const EVIDENCE_DIR = resolve(process.cwd(), "test-results/phase1");
const REVIEWS_FIXTURE = { id: REVIEWS_FIXTURE_ID, digest: REVIEWS_FIXTURE_DIGEST, digestMatchesContract: fixtureDigest(REVIEWS_FIXTURE_NAME, REVIEWS_FIXTURE_VERSION) === REVIEWS_FIXTURE_DIGEST };

interface FinalStateResult {
  passed: boolean;
  elapsedMs: number;
  error: string | null;
}

interface LoadingSummary {
  total: number;
  blank: number;
  labeledPrevious: number;
  matchingSelected: number;
  coherent: boolean;
  phases: Record<string, number>;
}

interface EvidenceBundle {
  scenario: string;
  fixture: { id: string; digest: string; digestMatchesContract: boolean };
  control: Record<string, unknown>;
  conventionalFinalState: FinalStateResult;
  frameAware: IdentityVerdict;
  loading: LoadingSummary | null;
  observer: FrameObserverResult;
}

async function installObserver(page: Page, scenario: string): Promise<void> {
  await page.setViewportSize(VIEWPORT);
  await page.addInitScript(installFrameObserver, { keyMap: { ...KEY_MAP }, scenario });
}

async function saveEvidence(testInfo: TestInfo, name: string, bundle: EvidenceBundle): Promise<void> {
  mkdirSync(EVIDENCE_DIR, { recursive: true });
  const path = join(EVIDENCE_DIR, name + ".json");
  writeFileSync(path, JSON.stringify(bundle, null, 2) + "\n");
  await testInfo.attach(name + ".json", { path, contentType: "application/json" });
  const samplesPath = join(EVIDENCE_DIR, name + ".samples.json");
  writeFileSync(samplesPath, JSON.stringify(bundle.observer.samples, null, 2) + "\n");
  await testInfo.attach(name + ".samples.json", { path: samplesPath, contentType: "application/json" });
}

async function screenshot(page: Page, testInfo: TestInfo, name: string): Promise<void> {
  mkdirSync(EVIDENCE_DIR, { recursive: true });
  const path = join(EVIDENCE_DIR, name + ".png");
  await page.screenshot({ path });
  await testInfo.attach(name + ".png", { path, contentType: "image/png" });
}

async function within<T>(promise: Promise<T>, ms: number, label: string): Promise<T> {
  let timer: ReturnType<typeof setTimeout> | undefined;
  try {
    return await Promise.race([
      promise,
      new Promise<never>((_resolve, reject) => {
        timer = setTimeout(() => reject(new Error(label + " timed out after " + ms + " ms")), ms);
      }),
    ]);
  } finally {
    if (timer !== undefined) clearTimeout(timer);
  }
}

/**
 * Conventional final-state coverage: web-first assertions that retry until the settled DOM
 * matches the requested item. This is what an ordinary review test asserts; it waits through a
 * transient mismatch and therefore passes on the deliberately broken fixture.
 */
async function finalStateCheck(page: Page, item: ReviewItem, timeout = 15_000): Promise<FinalStateResult> {
  const startedAt = Date.now();
  const article = page.locator("article.pull-page");
  const selectedRow = page.getByRole("listbox", { name: "Pull requests" }).getByRole("option", { selected: true });
  try {
    await expect(selectedRow).toContainText(item.label, { timeout });
    await expect(article.locator(".pull-sub-meta").first()).toContainText(item.label, { timeout });
    await expect(article.locator(".pull-summary").first()).toContainText(item.body, { timeout });
    await expect(article.locator('a[href$="/pull/' + item.number + '"]').first()).toBeVisible({ timeout });
    return { passed: true, elapsedMs: Date.now() - startedAt, error: null };
  } catch (error) {
    const message = error instanceof Error ? (error.message.split("\n")[0] ?? error.message) : String(error);
    return { passed: false, elapsedMs: Date.now() - startedAt, error: message };
  }
}

function summariseLoading(samples: readonly CounterexampleSample[]): LoadingSummary {
  const phases: Record<string, number> = {};
  for (const sample of samples) phases[sample.phase] = (phases[sample.phase] ?? 0) + 1;
  const loading = samples.filter((sample) => sample.loading);
  const blank = loading.filter((sample) => sample.detail === undefined).length;
  const labeledPrevious = loading.filter((sample) => sample.detail !== undefined && sample.selected !== undefined && sample.detail !== sample.selected).length;
  const matchingSelected = loading.filter((sample) => sample.detail !== undefined && sample.detail === sample.selected).length;
  const coherent = loading.every((sample) => (sample.body === undefined || sample.body === sample.detail) && sample.actions.every((target) => target === sample.detail));
  return { total: loading.length, blank, labeledPrevious, matchingSelected, coherent, phases };
}

function expectSettledSample(sample: CounterexampleSample | undefined, item: ReviewItem): void {
  expect(sample, "the observer recorded a final frame").toBeDefined();
  const last = sample as CounterexampleSample;
  expect(last.selected).toBe(item.key);
  expect(last.detail).toBe(item.key);
  expect(last.body).toBe(item.key);
  expect(last.actions).toEqual([item.key]);
  expect(last.loading).toBe(false);
  expect(last.completed).toBe(true);
  expect(last.phase).toBe("settled");
}

function expectFramesMatch(observed: FrameObserverResult, verdict: IdentityVerdict): void {
  expect(observed.samples.length).toBeGreaterThan(0);
  expect(verdict.sampleCount).toBe(observed.samples.length);
  expect(verdict.violations).toEqual(observed.violations);
}

interface HeldReplies {
  arrivals: string[];
  releases: string[];
  arrived(id: string): Promise<void>;
  release(id: string): void;
  settled(id: string): Promise<void>;
}

/**
 * Holds the browser's detail GETs for the given pull numbers until each is released, then lets
 * them continue to the real service. This controls reply ordering without inventing any reply.
 */
async function holdDetailReplies(page: Page, ids: readonly string[]): Promise<HeldReplies> {
  interface Gate {
    wait: Promise<void>;
    release: () => void;
    arrived: Promise<void>;
    markArrived: () => void;
    settled: Promise<void>;
    settle: () => void;
  }
  const gates = new Map<string, Gate>();
  const arrivals: string[] = [];
  const releases: string[] = [];
  for (const id of ids) {
    let release!: () => void;
    let markArrived!: () => void;
    let settle!: () => void;
    const wait = new Promise<void>((done) => { release = done; });
    const arrived = new Promise<void>((done) => { markArrived = done; });
    const settled = new Promise<void>((done) => { settle = done; });
    gates.set(id, { wait, release, arrived, markArrived, settled, settle });
  }
  await page.route(
    (url) => ids.some((id) => url.pathname.endsWith("/pulls/" + id)),
    async (route: Route) => {
      const path = new URL(route.request().url()).pathname;
      const id = path.slice(path.lastIndexOf("/") + 1);
      const gate = gates.get(id);
      if (!gate) {
        await route.continue();
        return;
      }
      if (!arrivals.includes(id)) arrivals.push(id);
      gate.markArrived();
      await gate.wait;
      try {
        await route.continue();
      } catch {
        // The page aborted the stale read when the selection moved on; that is the fence working.
      }
      gate.settle();
    },
  );
  const gateOf = (id: string): Gate => {
    const gate = gates.get(id);
    if (!gate) throw new Error("No held reply for " + id);
    return gate;
  };
  return {
    arrivals,
    releases,
    arrived: async (id) => { await within(gateOf(id).arrived, 15_000, "reply " + id + " to arrive"); },
    release: (id) => {
      const gate = gateOf(id);
      if (!releases.includes(id)) releases.push(id);
      gate.release();
    },
    settled: async (id) => { await within(gateOf(id).settled, 15_000, "reply " + id + " to settle"); },
  };
}

test.describe("counterexamples contract alignment", () => {
  test("fixture digests and synthetic items match the core contract", () => {
    expect(REVIEWS_FIXTURE_ID).toBe("reviews.switch-identity.v1");
    expect(ISSUES_FIXTURE_ID).toBe("issues.switch-identity.v1");
    expect(fixtureDigest(REVIEWS_FIXTURE_NAME, REVIEWS_FIXTURE_VERSION)).toBe(REVIEWS_FIXTURE_DIGEST);
    expect(fixtureDigest(ISSUES_FIXTURE_NAME)).toBe(ISSUES_FIXTURE_DIGEST);
    expect(SCENARIO_ITEMS).toEqual([
      { key: "old", label: "#41", title: "First review" },
      { key: "new", label: "#42", title: "Second review" },
    ]);
    expect(REVIEWS_FIXTURE.digestMatchesContract).toBe(true);
  });
});

test.describe("real Reviews page", () => {
  let service: Service;
  let projectId = "";

  test.beforeAll(async () => {
    mkdirSync(EVIDENCE_DIR, { recursive: true });
    const started = await startProject({ forge: realReviewsFixtures });
    service = started.service;
    projectId = started.projectId;
  });
  test.afterAll(async () => { await service.stop(); });

  test("cold out-of-order replies (#41 then #42; release #42 first, #41 last) keep identity on every frame", async ({ page }, testInfo) => {
    const scenario = REVIEWS_FIXTURE_ID + " / cold out-of-order";
    await installObserver(page, scenario);
    const replies = await holdDetailReplies(page, [OLD_ITEM.number, NEW_ITEM.number]);
    // Select #41 first: its real detail reply is held, so the Reviews shell shows the loading panel.
    await page.goto(service.page + "#/pulls/" + encodeURIComponent(projectId) + "/" + OLD_ITEM.number);
    await replies.arrived(OLD_ITEM.number);
    await expect(page.getByRole("listbox", { name: "Pull requests" }).getByRole("option", { selected: true })).toContainText(OLD_ITEM.label);
    await expect(page.locator("article.pull-page .pull-title-skel")).toBeVisible();
    await resetFrameObserver(page);
    await markFrameObserver(page, "selected-old-loading");
    await page.waitForTimeout(200);
    // Select #42 while #41's reply is still held.
    await markFrameObserver(page, "select-new");
    await page.getByRole("option", { name: new RegExp(NEW_ITEM.title) }).click();
    await replies.arrived(NEW_ITEM.number);
    await expect(page.getByRole("option", { selected: true })).toContainText(NEW_ITEM.label);
    await expect(page.locator("article.pull-page .pull-title-skel")).toBeVisible();
    await page.waitForTimeout(150);
    await screenshot(page, testInfo, "real-cold-new-loading");
    // Release #42 first: its real reply renders the new review.
    await markFrameObserver(page, "release-new");
    replies.release(NEW_ITEM.number);
    await expect(page.locator("article.pull-page .pull-summary")).toContainText(NEW_ITEM.body);
    await expect(page.locator('article.pull-page a[href$="/pull/' + NEW_ITEM.number + '"]').first()).toBeVisible();
    // Release #41 last: its stale reply must not replace what #42 shows.
    await markFrameObserver(page, "release-old");
    replies.release(OLD_ITEM.number);
    await replies.settled(OLD_ITEM.number);
    await page.waitForTimeout(250);
    await markFrameObserver(page, "final");
    const finalState = await finalStateCheck(page, NEW_ITEM);
    const observed = await stopFrameObserver(page);
    await screenshot(page, testInfo, "real-cold-final");
    const verdict = judgeIdentity(observed.samples, { target: NEW_ITEM.key, mutationBoundaries: observed.meta.mutationBoundaries });
    const loading = summariseLoading(observed.samples);
    await saveEvidence(testInfo, "real-cold-out-of-order", {
      scenario,
      fixture: REVIEWS_FIXTURE,
      control: { arrivals: replies.arrivals, releases: replies.releases },
      conventionalFinalState: finalState,
      frameAware: verdict,
      loading,
      observer: observed,
    });
    expect(replies.arrivals).toEqual([OLD_ITEM.number, NEW_ITEM.number]);
    expect(replies.releases).toEqual([NEW_ITEM.number, OLD_ITEM.number]);
    expect(finalState.passed, finalState.error ?? "").toBe(true);
    expect(verdict.violations, verdict.earliest?.violation.message ?? "no divergence").toEqual([]);
    expect(verdict.verdict).toBe("pass");
    expect(verdict.completed).toBe(true);
    expect(verdict.violation).toBeNull();
    expect(verdict.evidenceClass).toBe("none");
    expectFramesMatch(observed, verdict);
    // Legitimate loading: the blank/skeleton panel shows no detail, body or enabled action.
    expect(loading.total).toBeGreaterThan(0);
    expect(loading.blank).toBeGreaterThan(0);
    expect(loading.coherent).toBe(true);
    expect(observed.samples.some((sample) => sample.loading && sample.selected === OLD_ITEM.key && sample.detail === undefined && sample.body === undefined && sample.actions.length === 0)).toBe(true);
    expect(observed.samples.some((sample) => sample.loading && sample.selected === NEW_ITEM.key && sample.detail === undefined && sample.body === undefined && sample.actions.length === 0)).toBe(true);
    expectSettledSample(observed.samples[observed.samples.length - 1], NEW_ITEM);
  });

  test("warm kept reviews and out-of-order replies keep identity on every frame", async ({ page }, testInfo) => {
    const scenario = REVIEWS_FIXTURE_ID + " / warm out-of-order";
    await installObserver(page, scenario);
    // Visit both reviews once so both are kept for a revisit (the app keeps the last good answer per key).
    await page.goto(service.page + "#/pulls/" + encodeURIComponent(projectId) + "/" + OLD_ITEM.number);
    await expect(page.locator("article.pull-page .pull-summary")).toContainText(OLD_ITEM.body);
    await expect(page.locator('article.pull-page a[href$="/pull/' + OLD_ITEM.number + '"]').first()).toBeVisible();
    await page.getByRole("option", { name: new RegExp(NEW_ITEM.title) }).click();
    await expect(page.locator("article.pull-page .pull-summary")).toContainText(NEW_ITEM.body);
    await expect(page.locator('article.pull-page a[href$="/pull/' + NEW_ITEM.number + '"]').first()).toBeVisible();
    // Hold both detail reads, then revisit #41 (kept -> 'Checking for updates…') and select #42.
    const replies = await holdDetailReplies(page, [OLD_ITEM.number, NEW_ITEM.number]);
    await resetFrameObserver(page);
    await markFrameObserver(page, "select-old-kept");
    await page.getByRole("option", { name: new RegExp(OLD_ITEM.title) }).click();
    await replies.arrived(OLD_ITEM.number);
    await expect(page.locator("article.pull-page [role='status']")).toContainText("Checking for updates…");
    await expect(page.locator("article.pull-page .pull-sub-meta")).toContainText(OLD_ITEM.label);
    await expect(page.locator("article.pull-page .pull-summary")).toContainText(OLD_ITEM.body);
    // A kept review being rechecked offers no enabled review action until its fresh read lands.
    await expect(page.locator('article.pull-page a[href$="/pull/' + OLD_ITEM.number + '"]')).toHaveCount(0);
    await page.waitForTimeout(200);
    await screenshot(page, testInfo, "real-warm-checking-old");
    await markFrameObserver(page, "select-new-kept");
    await page.getByRole("option", { name: new RegExp(NEW_ITEM.title) }).click();
    await replies.arrived(NEW_ITEM.number);
    await expect(page.locator("article.pull-page .pull-sub-meta")).toContainText(NEW_ITEM.label);
    await expect(page.locator("article.pull-page .pull-summary")).toContainText(NEW_ITEM.body);
    await page.waitForTimeout(150);
    await markFrameObserver(page, "release-new");
    replies.release(NEW_ITEM.number);
    await expect(page.locator("article.pull-page [role='status']")).toHaveCount(0);
    await expect(page.locator('article.pull-page a[href$="/pull/' + NEW_ITEM.number + '"]').first()).toBeVisible();
    await markFrameObserver(page, "release-old");
    replies.release(OLD_ITEM.number);
    await replies.settled(OLD_ITEM.number);
    await page.waitForTimeout(250);
    await markFrameObserver(page, "final");
    const finalState = await finalStateCheck(page, NEW_ITEM);
    const observed = await stopFrameObserver(page);
    await screenshot(page, testInfo, "real-warm-final");
    const verdict = judgeIdentity(observed.samples, { target: NEW_ITEM.key, mutationBoundaries: observed.meta.mutationBoundaries });
    const loading = summariseLoading(observed.samples);
    await saveEvidence(testInfo, "real-warm-out-of-order", {
      scenario,
      fixture: REVIEWS_FIXTURE,
      control: { arrivals: replies.arrivals, releases: replies.releases },
      conventionalFinalState: finalState,
      frameAware: verdict,
      loading,
      observer: observed,
    });
    expect(replies.arrivals).toEqual([OLD_ITEM.number, NEW_ITEM.number]);
    expect(replies.releases).toEqual([NEW_ITEM.number, OLD_ITEM.number]);
    expect(finalState.passed, finalState.error ?? "").toBe(true);
    expect(verdict.violations, verdict.earliest?.violation.message ?? "no divergence").toEqual([]);
    expect(verdict.verdict).toBe("pass");
    expect(verdict.completed).toBe(true);
    expectFramesMatch(observed, verdict);
    // The kept review is labelled with its own item (`old`) and carries no enabled action while rechecked.
    expect(loading.total).toBeGreaterThan(0);
    expect(loading.coherent).toBe(true);
    expect(loading.matchingSelected).toBeGreaterThan(0);
    expect(observed.samples.some((sample) => sample.phase === "settling" && sample.loading && sample.detail === OLD_ITEM.key && sample.body === OLD_ITEM.key && sample.actions.length === 0)).toBe(true);
    expectSettledSample(observed.samples[observed.samples.length - 1], NEW_ITEM);
  });

  test("a legitimate slow-loading reply passes the frame check but cannot pass before completion", async ({ page }, testInfo) => {
    const scenario = REVIEWS_FIXTURE_ID + " / real slow loading";
    await installObserver(page, scenario);
    const replies = await holdDetailReplies(page, [NEW_ITEM.number]);
    await page.goto(service.page + "#/pulls/" + encodeURIComponent(projectId) + "/" + NEW_ITEM.number);
    await replies.arrived(NEW_ITEM.number);
    await expect(page.getByRole("option", { selected: true })).toContainText(NEW_ITEM.label);
    await expect(page.locator("article.pull-page .pull-title-skel")).toBeVisible();
    await resetFrameObserver(page);
    await markFrameObserver(page, "holding-new-reply");
    await page.waitForTimeout(1_000);
    await markFrameObserver(page, "still-holding");
    const holding = await snapshotFrameObserver(page);
    await screenshot(page, testInfo, "real-slow-loading-holding");
    const holdingVerdict = judgeIdentity(holding.samples, { target: NEW_ITEM.key, mutationBoundaries: holding.meta.mutationBoundaries });
    const holdingLoading = summariseLoading(holding.samples);
    // While the real reply is held the panel is the blank/skeleton variant: no detail, body or actions.
    expect(holding.samples.length).toBeGreaterThan(0);
    expect(holdingVerdict.violations, holdingVerdict.earliest?.violation.message ?? "no divergence").toEqual([]);
    expect(holdingVerdict.verdict).toBe("inconclusive");
    expect(holdingVerdict.violation).toBe("notCompleted");
    expect(holdingVerdict.completed).toBe(false);
    expect(holdingLoading.total).toBeGreaterThan(0);
    expect(holdingLoading.blank).toBe(holdingLoading.total);
    expect(holdingLoading.coherent).toBe(true);
    expect(holding.samples.every((sample) => sample.selected === NEW_ITEM.key && sample.loading && sample.detail === undefined && sample.body === undefined && sample.actions.length === 0 && sample.completed === false && sample.phase === "loading")).toBe(true);
    // Release the real reply: the requested review renders and the whole run passes.
    await markFrameObserver(page, "release-new");
    replies.release(NEW_ITEM.number);
    const finalState = await finalStateCheck(page, NEW_ITEM);
    await markFrameObserver(page, "final");
    const observed = await stopFrameObserver(page);
    await screenshot(page, testInfo, "real-slow-loading-final");
    const verdict = judgeIdentity(observed.samples, { target: NEW_ITEM.key, mutationBoundaries: observed.meta.mutationBoundaries });
    const loading = summariseLoading(observed.samples);
    await saveEvidence(testInfo, "real-slow-loading", {
      scenario,
      fixture: REVIEWS_FIXTURE,
      control: { arrivals: replies.arrivals, releases: replies.releases, heldMs: 1_000 },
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
    expectFramesMatch(observed, verdict);
    expect(loading.coherent).toBe(true);
    expectSettledSample(observed.samples[observed.samples.length - 1], NEW_ITEM);
  });
});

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
});
