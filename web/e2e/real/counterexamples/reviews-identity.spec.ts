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
 * Identity tests compare a conventional, auto-retrying final-state check with the frame-aware
 * judgement over the full sample array. Evidence JSON + screenshots are written to
 * `web/test-results/phase1/` (copied to `output/crew-counterexamples/evidence/phase1/`).
 */
import { expect, test, type Page, type Request } from "@playwright/test";
import { mkdirSync } from "node:fs";
import { markFrameObserver, resetFrameObserver, snapshotFrameObserver, stopFrameObserver } from "./observer";
import { judgeIdentity } from "./identityRule";
import {
  ISSUES_FIXTURE_DIGEST,
  ISSUES_FIXTURE_ID,
  ISSUES_FIXTURE_NAME,
  NEW_ITEM,
  OLD_ITEM,
  REVIEWS_FIXTURE_DIGEST,
  REVIEWS_FIXTURE_ID,
  REVIEWS_FIXTURE_NAME,
  REVIEWS_FIXTURE_VERSION,
  SCENARIO_ITEMS,
  fixtureDigest,
  realReviewsFixtures,
} from "./fixtures";
import { startProject, type Service } from "../service";
import {
  EVIDENCE_DIR,
  VIEWPORT,
  REVIEWS_FIXTURE,
  expectFramesMatch,
  expectWarmSwitch,
  painted,
  expectSettledSample,
  finalStateCheck,
  holdDetailReplies,
  installObserver,
  saveEvidence,
  screenshot,
  summariseLoading,
} from "./phase1Helpers";

test.setTimeout(180_000);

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

  async function warmPair(page: Page) {
    // Visit both reviews once so both are kept for a revisit (the app keeps the last good answer per key).
    await page.goto(service.page + "#/pulls/" + encodeURIComponent(projectId) + "/" + OLD_ITEM.number);
    await expect(page.locator("article.pull-page .pull-summary")).toContainText(OLD_ITEM.body);
    await expect(page.locator('article.pull-page a[href$="/pull/' + OLD_ITEM.number + '"]').first()).toBeVisible();
    await expect(page.locator("article.pull-page .pulls-banner").getByText("Your review is requested")).toBeVisible();
    await page.getByRole("option", { name: new RegExp(NEW_ITEM.title) }).click();
    await expect(page.locator("article.pull-page .pull-summary")).toContainText(NEW_ITEM.body);
    await expect(page.locator('article.pull-page a[href$="/pull/' + NEW_ITEM.number + '"]').first()).toBeVisible();
    await expect(page.locator("article.pull-page .pulls-banner").getByText("Your review is requested")).toBeVisible();
  }

  const summaryBounds = (page: Page) => page.locator("article.pull-page").evaluate((root) =>
    [".pull-page-tabbar", ".pull-summary .md > p"].map((selector) => {
      const element = root.querySelector(selector);
      if (!element) throw new Error("Missing review element: " + selector);
      const { x, y, width, height } = element.getBoundingClientRect();
      return { x, y, width, height };
    }),
  );

  for (const interrupted of [null, "details", "viewer"] as const) {
    const suffix = interrupted ? ` after an interrupted ${interrupted} read` : "";
    test("warm review keeps its position while reviewer metadata arrives" + suffix, async ({ page }) => {
      await page.setViewportSize(VIEWPORT);
      const article = page.locator("article.pull-page");
      const requested = article.locator(".pulls-banner").getByText("Your review is requested");
      const row = (title: string) => page.getByRole("option", { name: new RegExp(title) });
      const expectSecond = async () => {
        await expect(article.locator(".pull-summary")).toContainText(NEW_ITEM.body);
        await expect(requested).toBeVisible();
        await painted(page);
      };
      if (interrupted) {
        // Settle global reads before opening #41 for the first time.
        await page.goto(service.page + "#/pulls/" + encodeURIComponent(projectId) + "/" + NEW_ITEM.number);
        await expectSecond();
      } else await warmPair(page);

      const details = (req: Request) => {
        if (req.method() !== "POST" || new URL(req.url()).pathname !== "/api/pulls/details") return false;
        const { pulls } = req.postDataJSON() as { pulls: { project_id: string; number: number }[] };
        return pulls.length === 1 && pulls[0]?.project_id === projectId && pulls[0].number === Number(OLD_ITEM.number);
      };
      const viewer = (req: Request) => req.method() === "GET" && new URL(req.url()).pathname === "/api/forges";
      const target = interrupted === "viewer" ? viewer : details;
      const other = interrupted === "viewer" ? details : viewer;
      const hold = () => {
        let release!: () => void;
        const gate = new Promise<void>((resolve) => { release = resolve; });
        return { gate, release, requests: new Set<Request>() };
      };
      const first = hold(), revisit = hold();
      let active: typeof first | null = null;
      await page.route(interrupted === "viewer" ? "**/api/forges*" : "**/api/pulls/details", async (route) => {
        const visit = active;
        if (visit && target(route.request())) {
          visit.requests.add(route.request());
          await visit.gate;
        }
        await route.continue();
      });
      const openHeld = async (visit: typeof first) => {
        active = visit;
        const counterpart = page.waitForResponse((res) => res.ok() && other(res.request()));
        await row(OLD_ITEM.title).click();
        await expect.poll(() => visit.requests.size).toBeGreaterThan(0);
        await counterpart;
        await expect(article.locator('a[href$="/pull/' + OLD_ITEM.number + '"]').first()).toBeVisible();
        await expect(article.locator(".pull-summary")).toContainText(OLD_ITEM.body);
        await painted(page);
        await expect(article.getByRole("button", { name: "Approve", exact: true, disabled: false })).toHaveCount(0);
        await expect(article.getByText("Your review is requested")).toHaveCount(0);
      };
      try {
        if (interrupted) {
          await openHeld(first);
          active = null;
          await row(NEW_ITEM.title).click();
          await expectSecond();
        }
        await openHeld(revisit);
        const before = await summaryBounds(page);
        // Only the returning visit can answer. The abandoned read stays blocked.
        const reply = page.waitForResponse((res) => revisit.requests.has(res.request()));
        revisit.release();
        expect((await reply).status()).toBe(200);
        await expect(requested).toBeVisible();
        await expect(article.getByRole("button", { name: "Approve", exact: true })).toBeEnabled();
        await painted(page);
        const after = await summaryBounds(page);
        for (const [index, box] of before.entries()) {
          expect(Math.abs(box.y - after[index]!.y), index === 0 ? "tab bar shift" : "summary shift").toBeLessThanOrEqual(1);
        }
      } finally {
        first.release();
        revisit.release();
      }
    });
  }

  test("warm kept reviews and out-of-order replies keep identity on every frame", async ({ page }, testInfo) => {
    const scenario = REVIEWS_FIXTURE_ID + " / warm out-of-order";
    await installObserver(page, scenario);
    await warmPair(page);
    // Hold both detail reads, then revisit #41 (kept -> 'Checking for updates…') and select #42.
    const replies = await holdDetailReplies(page, [OLD_ITEM.number, NEW_ITEM.number]);
    await resetFrameObserver(page);
    await painted(page);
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
    await expect(page.locator("article.pull-page .pull-page-tabs button:enabled")).toHaveCount(0);
    await expect(page.locator("article.pull-page .pull-summary :is(a, button, img), article.pull-page .pull-side, article.pull-page .pull-forge")).toHaveCount(0);
    const checkingBounds = await summaryBounds(page);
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
    const verifiedBounds = await summaryBounds(page);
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
    expectWarmSwitch(observed, NEW_ITEM.key, OLD_ITEM.key);
    for (const [index, before] of checkingBounds.entries()) {
      for (const field of ["x", "y", "width", "height"] as const) {
        expect(Math.abs(before[field] - verifiedBounds[index]![field]), `review element ${index} ${field} shift`).toBeLessThanOrEqual(1);
      }
    }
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
